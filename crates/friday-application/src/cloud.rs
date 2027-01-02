//! Use cases for the cloud copy: turning it on and off, and sending what changed in the background. What
//! the server's numbers mean is up to the domain (`friday_domain::cloud`), and how this computer notes
//! what changed, and how that's encrypted, to the adapters.
//!
//! Nobody ever waits for the server here, except somebody who asks about the copy itself.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use friday_domain::Timestamp;
use friday_domain::cloud::{
    CloudRecord, CloudSettings, CloudState, CopyId, Counts, DataKey, Head, Identity, Problem, ProblemKind, Record,
    Remote, RemoteCopy, Room, Seen, Standing, Summary, Token, Why, WriterId,
};
use friday_domain::events::DomainEvent;
use friday_domain::settings::SettingsRepository;
use tokio::sync::{Mutex, Notify};
use tokio::time::sleep;

use crate::ports::{Clock, EventPublisher};
use crate::time::LOOK_AT_THE_CLOCK;

/// Right after starting there's enough to do.
const START: Duration = Duration::from_secs(5);
/// Several changes in a row become one visit.
const PAUSE: Duration = Duration::from_secs(3);
/// After a failure, doubling up to `LONGEST_RETRY`.
const RETRY: TimeDelta = TimeDelta::minutes(1);
const LONGEST_RETRY: TimeDelta = TimeDelta::minutes(30);
/// How often to look at the copy when nothing changes. It also keeps a free project from being paused.
const LOOK: TimeDelta = TimeDelta::hours(4);
/// What an empty database takes up at Supabase, about.
const EMPTY: u64 = 50_000_000;
/// How often to try to become the writer while the one before sends something.
const CLAIMS: usize = 10;
/// How much to ask for at a time when everything is read.
const PAGE: u64 = 1_000_000;

/// Changes that arrive together or not at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Batch {
    /// The one before it.
    pub last: Token,
    pub token: Token,
    pub number: u64,
    pub head: Vec<u8>,
    /// By name. Without contents, it's deleted there.
    pub records: Vec<(Vec<u8>, Option<Vec<u8>>)>,
}

/// A record as it's on the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sealed {
    pub name: Vec<u8>,
    pub number: u64,
    pub contents: Vec<u8>,
}

/// The server refused a write, because the copy isn't as this computer left it. Looking says why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moved;

impl std::fmt::Display for Moved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the cloud copy has changed since Friday looked at it; try again")
    }
}

impl std::error::Error for Moved {}

/// How the records of one kind compare.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Compared {
    pub same: u64,
    pub different: u64,
    /// The copy lacks it.
    pub only_here: u64,
    /// The copy has one that this computer doesn't.
    pub only_there: u64,
    /// It changed here, and is still to be sent. Not a difference.
    pub waiting: u64,
}

impl Compared {
    pub fn differs(&self) -> bool {
        self.different + self.only_here + self.only_there > 0
    }
}

/// By the name of the table.
pub type Comparison = std::collections::BTreeMap<String, Compared>;

/// A record, by its kind and key, with a hash of what's in it.
pub type Contents = HashMap<(String, String), [u8; 32]>;

/// A record of the copy's, once it was opened, and how it's stored there.
#[derive(Debug, Clone, PartialEq)]
pub struct Opened {
    pub record: Record,
    pub name: Vec<u8>,
    /// Of the batch that it came in.
    pub number: u64,
    /// A hash of it as it's there, and how long that is.
    pub sealed: [u8; 32],
    pub bytes: u64,
}

/// Changes of one sort that another computer's takeover left behind here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsent {
    /// The name of the table.
    pub kind: String,
    /// What the user calls it, such as a task's title.
    pub label: Option<String>,
    pub is_deleted: bool,
    pub count: u64,
}

/// What this computer knows about the copy, and what it still has to send.
#[async_trait]
pub trait CloudLog: Send + Sync {
    async fn load(&self) -> Result<CloudRecord>;
    /// Everything except what belongs to a batch.
    async fn save(&self, record: &CloudRecord) -> Result<()>;
    /// A hash that's different for each computer and each database file.
    async fn place(&self) -> Result<String>;
    /// The version of the database.
    fn schema(&self) -> u32;
    /// How many records are there now, by kind.
    async fn counts(&self) -> Result<Counts>;
    /// Turns the copy on and begins another one: everything has to be sent.
    async fn begin(&self, identity: &Identity, now: Timestamp) -> Result<()>;
    /// Turns it on again where it was. Anything may have changed since, so everything is looked at.
    async fn resume(&self, now: Timestamp) -> Result<()>;
    /// How many records are still to be sent.
    async fn waiting(&self) -> Result<u64>;
    /// The batch on its way, or a new one if something changed. It's saved before it's returned, and
    /// stays the same until it has arrived. `shrink` leaves out what would take up more room.
    async fn next_batch(&self, key: &DataKey, shrink: bool, now: Timestamp) -> Result<Option<Batch>>;
    /// The batch on its way did.
    async fn arrived(&self, token: Token, now: Timestamp) -> Result<()>;
    /// Another computer writes now. What was still to be sent, the batch on its way included, stays noted,
    /// and nothing copied can change here any more.
    async fn retire(&self, why: Why, now: Timestamp) -> Result<()>;
    /// Compares what the copy has with what's here.
    async fn compare(&self, there: Contents) -> Result<Comparison>;
    /// What's still to be sent, for the user to read.
    async fn unsent(&self) -> Result<Vec<Unsent>>;
    /// Writes all of that to a file that Friday never deletes, and returns where it is.
    async fn set_aside(&self, now: Timestamp) -> Result<String>;
}

/// Where a copy goes when this computer takes over: beside what's here, until all of it is right.
#[async_trait]
pub trait CloudLanding: Send + Sync {
    /// An empty database of the version that the copy's records are in. One that was begun before goes.
    async fn begin(&self, schema: u32) -> Result<Box<dyn Arrival>>;
}

#[async_trait]
pub trait Arrival: Send {
    fn add(&mut self, opened: Opened) -> Result<()>;
    /// Whether everything fits together, and opens in this Friday.
    async fn check(&mut self) -> Result<()>;
    /// Gets it ready for the next start, which moves it in and what's here aside. `identity` lacks its
    /// place. Returns the folder for what's here now.
    async fn finish(self: Box<Self>, record: CloudRecord, now: Timestamp) -> Result<String>;
}

/// The keys, and what they open.
#[async_trait]
pub trait CloudVault: Send + Sync {
    async fn has_passphrase(&self) -> bool;
    /// A new key for a copy, kept where only Friday finds it, and encrypted with the passphrase. Then how
    /// to know that passphrase again. Slow.
    async fn new_key(&self, copy: CopyId) -> Result<(DataKey, Vec<u8>, Vec<u8>)>;
    /// The same key goes on for another copy.
    async fn keep(&self, copy: CopyId, key: &DataKey) -> Result<()>;
    /// The key of the copy that this computer writes.
    async fn key(&self, identity: &Identity) -> Result<DataKey>;
    /// Opens a copy's key with the passphrase: the one that the user typed for it, or the backups'. Slow.
    async fn open(&self, copy: &RemoteCopy) -> Result<DataKey>;
    /// This computer writes the copy from now on. The passphrase that opened it becomes the one of the
    /// backups here too. Returns how to know it again.
    async fn adopt(&self, copy: &RemoteCopy, key: &DataKey) -> Result<Vec<u8>>;
    /// The key encrypted again and the new mark, if the user has chosen another passphrase.
    async fn rewrapped(&self, identity: &Identity, key: &DataKey) -> Result<Option<(Vec<u8>, Vec<u8>)>>;
    /// The passphrase may be another.
    fn forget(&self);
    /// What a copy says about itself, if it's really this moment's. `None` if nothing was sent yet.
    fn head(&self, key: &DataKey, copy: &RemoteCopy) -> Result<Option<Head>>;
    /// By which two records are compared.
    fn hash(&self, record: &Record) -> Result<[u8; 32]>;
    /// Opens a whole copy, page by page.
    fn reader(&self, key: &DataKey, copy: CopyId) -> Box<dyn CloudReader>;
}

/// Opens records, and remembers what it saw of them.
pub trait CloudReader: Send {
    /// In the order of their names.
    fn read(&mut self, page: &[Sealed]) -> Result<Vec<Opened>>;
    /// Whether that was everything, and nothing else, by what the copy says about itself.
    fn finish(self: Box<Self>, head: &Head) -> Result<()>;
}

#[async_trait]
pub trait CloudServer: Send + Sync {
    async fn has_connection(&self, settings: &CloudSettings) -> bool;
    async fn connect(&self, settings: &CloudSettings) -> Result<Box<dyn CloudLink>>;
}

/// A connection to the server. It ends when it's dropped.
#[async_trait]
pub trait CloudLink: Send + Sync {
    async fn look(&self) -> Result<Remote>;
    /// From here on, what's read is one moment of the copy, whatever is written meanwhile.
    async fn hold_still(&self) -> Result<()>;
    async fn take_over(&self, seen: Seen, writer: WriterId) -> Result<u64>;
    async fn begin(&self, identity: &Identity, without_old: bool) -> Result<()>;
    /// Returns what the database takes up.
    async fn send(&self, identity: &Identity, batch: &Batch) -> Result<u64>;
    async fn finish(&self, identity: &Identity) -> Result<()>;
    async fn rewrap(&self, identity: &Identity, wrapped_key: &[u8]) -> Result<()>;
    async fn erase(&self, identity: &Identity) -> Result<()>;
    /// The records after this name.
    async fn page(&self, copy: CopyId, after: &[u8], bytes: u64) -> Result<Vec<Sealed>>;
}

/// How the copy is going.
#[derive(Debug, Clone, PartialEq)]
pub struct CloudProgress {
    pub record: CloudRecord,
    /// Records that are still to be sent.
    pub waiting: u64,
    pub space: u64,
}

/// And what it needs.
#[derive(Debug, Clone, PartialEq)]
pub struct CloudView {
    pub progress: CloudProgress,
    pub has_connection: bool,
    pub has_passphrase: bool,
}

impl CloudProgress {
    pub fn room(&self) -> Room {
        Room::of(self.record.bytes.unwrap_or_default(), self.space)
    }
}

/// What came of turning a copy around: how the copy and this computer compare before the user decides.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    /// Missing if there's no copy.
    pub there: Option<Summary>,
    pub here: Counts,
    /// What the user saw, for the server to compare.
    pub seen: Seen,
}

/// This computer writes the copy now, once Friday has started again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakenOver {
    /// The folder with what was here before.
    pub aside: String,
    /// The file with what was never sent from here.
    pub unsent: Option<String>,
}

/// A copy that was downloaded and checked.
struct Fetched {
    arrival: Box<dyn Arrival>,
    copy: RemoteCopy,
    key: DataKey,
    head: Head,
}

/// All the adapters that the copy needs.
pub struct CloudParts {
    pub log: Arc<dyn CloudLog>,
    pub landing: Arc<dyn CloudLanding>,
    pub vault: Arc<dyn CloudVault>,
    pub server: Arc<dyn CloudServer>,
    pub settings: Arc<dyn SettingsRepository>,
    pub events: Arc<dyn EventPublisher>,
    pub clock: Arc<dyn Clock>,
}

pub struct CloudService {
    parts: CloudParts,
    /// The database changed, or the user did something about the copy.
    changed: Arc<Notify>,
    /// Don't wait for the next time to look.
    look_now: AtomicBool,
    /// Held for one batch at a time, so that nobody waits for all of them.
    one_at_a_time: Mutex<()>,
}

impl CloudService {
    /// `changed` says when the database did.
    pub fn new(parts: CloudParts, changed: Arc<Notify>) -> Self {
        Self {
            parts,
            changed,
            // After starting too: a clone should find out that it's one.
            look_now: AtomicBool::new(true),
            one_at_a_time: Mutex::default(),
        }
    }

    fn now(&self) -> Timestamp {
        self.parts.clock.now()
    }

    fn announce(&self) {
        self.parts.events.publish(DomainEvent::CloudChanged);
    }

    async fn settings(&self) -> Result<CloudSettings> {
        Ok(self.parts.settings.load().await?.cloud)
    }

    /// Without asking the server, or the keychain.
    pub async fn progress(&self) -> Result<CloudProgress> {
        Ok(CloudProgress {
            record: self.parts.log.load().await?,
            waiting: self.parts.log.waiting().await?,
            space: self.settings().await?.space(),
        })
    }

    pub async fn view(&self) -> Result<CloudView> {
        let settings = self.settings().await?;
        Ok(CloudView {
            progress: self.progress().await?,
            has_connection: self.parts.server.has_connection(&settings).await,
            has_passphrase: self.parts.vault.has_passphrase().await,
        })
    }

    /// Whether records may change on this computer, as far as it can tell without asking the server. A clone
    /// finds out here that it's one, before it does anything.
    pub async fn may_write(&self) -> Result<bool> {
        let record = self.parts.log.load().await?;
        let may_write = !record.is_read_only() && !self.is_clone(&record).await?;
        if !may_write && !record.is_read_only() {
            self.parts.log.retire(Why::Cloned, self.now()).await?;
            self.announce();
        }
        Ok(may_write)
    }

    /// Whether the copy is being sent from another place than the one that began it.
    async fn is_clone(&self, record: &CloudRecord) -> Result<bool> {
        match record.identity.as_ref().filter(|_| record.state == CloudState::On) {
            Some(identity) => Ok(identity.place != self.parts.log.place().await?),
            None => Ok(false),
        }
    }

    /// What another computer's takeover left behind here.
    pub async fn unsent(&self) -> Result<Vec<Unsent>> {
        match self.parts.log.load().await?.is_read_only() {
            true => self.parts.log.unsent().await,
            false => Ok(Vec::new()),
        }
    }

    /// A key, the passphrase or the connection may be another.
    pub fn credentials_changed(&self) {
        self.parts.vault.forget();
        self.look_soon();
    }

    fn look_soon(&self) {
        self.look_now.store(true, Ordering::SeqCst);
        self.changed.notify_one();
    }

    /// Turns the copy on. If there's one already that this computer didn't write, the user decides first.
    pub async fn turn_on(&self) -> Result<CloudView> {
        {
            let _one = self.one_at_a_time.lock().await;
            let mut record = self.parts.log.load().await?;
            match record.state {
                CloudState::On => {}
                CloudState::Asks => bail!("decide first what to do with the copy that's there; see `friday cloud`"),
                CloudState::Taken => bail!("another computer has taken over; this one can take over again"),
                CloudState::Off => {
                    self.expect_passphrase().await?;
                    let link = self.connect().await?;
                    let remote = link.look().await?;
                    if self.is_mine(&record, &remote).await? {
                        self.parts.log.resume(self.now()).await?;
                    } else if remote.current().is_some() {
                        record.enter(CloudState::Asks, Some(Why::Found), self.now());
                        record.bytes = Some(remote.bytes);
                        self.parts.log.save(&record).await?;
                    } else {
                        self.begin(link.as_ref(), &record, &remote, Seen::of(&remote), false)
                            .await?;
                    }
                }
            }
        }
        self.look_soon();
        self.announce();
        self.view().await
    }

    /// Whether the copy is as this computer left it when it was turned off.
    async fn is_mine(&self, record: &CloudRecord, remote: &Remote) -> Result<bool> {
        let Some(identity) = &record.identity else {
            return Ok(false);
        };
        let is_same = identity.schema == self.parts.log.schema() && identity.place == self.parts.log.place().await?;
        let standing = identity.compare(record.number, remote);
        Ok(is_same && matches!(standing, Standing::Same | Standing::Arrived))
    }

    async fn expect_passphrase(&self) -> Result<()> {
        if !self.parts.vault.has_passphrase().await {
            bail!("choose a passphrase first, with `friday backup passphrase`; the copy and the backups have the same");
        }
        Ok(())
    }

    async fn connect(&self) -> Result<Box<dyn CloudLink>> {
        self.parts.server.connect(&self.settings().await?).await
    }

    /// Both sides in numbers, for the user to decide which one to keep.
    pub async fn find(&self) -> Result<Found> {
        let link = self.connect().await?;
        let remote = link.look().await?;
        let there = match remote.current() {
            Some(copy) => Some(self.summarize(copy, &remote).await),
            None => None,
        };
        Ok(Found {
            there,
            here: self.parts.log.counts().await?,
            seen: Seen::of(&remote),
        })
    }

    async fn summarize(&self, copy: &RemoteCopy, remote: &Remote) -> Summary {
        let head = async {
            let key = self.parts.vault.open(copy).await?;
            self.parts.vault.head(&key, copy)
        };
        // Without the passphrase, there's still what the server can see.
        let head = head.await.ok().flatten();
        Summary {
            changed_at: match &head {
                Some(head) => Timestamp::parse(&head.at).ok(),
                None => copy.sent_at,
            },
            number: copy.number,
            counts: head.map(|head| head.counts),
            bytes: remote.bytes,
        }
    }

    /// Writes a new copy of what's here, with a new key, in the place of the one that the user saw. The
    /// old one stays until the new one is whole, unless they said that it can go first.
    pub async fn replace(&self, seen: Seen, without_old: bool) -> Result<CloudView> {
        {
            let _one = self.one_at_a_time.lock().await;
            let record = self.parts.log.load().await?;
            if record.is_read_only() {
                bail!("another computer has taken over, and what it wrote can't be replaced from here");
            }
            self.expect_passphrase().await?;
            let link = self.connect().await?;
            let remote = link.look().await?;
            // It may be about to find out that it can't write any more.
            if let Some(identity) = record.identity.as_ref().filter(|_| record.state == CloudState::On)
                && let Standing::Claimed { .. } | Standing::Cloned = identity.compare(record.number, &remote)
            {
                self.settle(link.as_ref(), record, &remote).await?;
                bail!("another computer has taken over, and what it wrote can't be replaced from here");
            }
            self.begin(link.as_ref(), &record, &remote, seen, without_old).await?;
        }
        self.look_soon();
        self.announce();
        self.view().await
    }

    async fn begin(
        &self,
        link: &dyn CloudLink,
        record: &CloudRecord,
        remote: &Remote,
        seen: Seen,
        without_old: bool,
    ) -> Result<()> {
        if !without_old {
            self.expect_room(remote).await?;
        }
        // The one who writes can go on. Anybody else takes over, if nothing happened since they looked.
        let mine = record.identity.as_ref().filter(|mine| {
            record.state == CloudState::On && mine.epoch == remote.epoch && remote.writer == Some(mine.writer)
        });
        let (writer, epoch) = match mine {
            Some(mine) => (mine.writer, mine.epoch),
            None => {
                let writer = WriterId::new();
                (writer, link.take_over(seen, writer).await?)
            }
        };
        let copy = CopyId::new();
        let (_, wrapped_key, passphrase_mark) = self.parts.vault.new_key(copy).await?;
        let identity = Identity {
            copy,
            writer,
            epoch,
            place: self.parts.log.place().await?,
            schema: self.parts.log.schema(),
            token: Token::new(),
            next: None,
            wrapped_key,
            passphrase_mark,
        };
        self.parts.log.begin(&identity, self.now()).await?;
        link.begin(&identity, without_old).await
    }

    /// A second copy takes as much again as the first.
    async fn expect_room(&self, remote: &Remote) -> Result<()> {
        let both = remote.bytes + remote.bytes.saturating_sub(EMPTY);
        if remote.current().is_some() && Room::of(both, self.settings().await?.space()) == Room::Full {
            bail!(Problem::new(
                ProblemKind::Full,
                "there's no room for a new copy beside the old one; `friday cloud replace --delete-first` deletes the \
                 old one first, and until the new one is whole you only have your backups"
            ));
        }
        Ok(())
    }

    /// Stops sending. The copy stays as it is, unless the user wants it deleted.
    pub async fn turn_off(&self, delete: bool) -> Result<CloudView> {
        {
            let _one = self.one_at_a_time.lock().await;
            let mut record = self.parts.log.load().await?;
            if record.is_read_only() {
                bail!(
                    "another computer has taken over, so these records can only be read; take over again, or restore a \
                     backup"
                );
            }
            if delete {
                let Some(identity) = record.identity.as_ref().filter(|_| record.state != CloudState::Asks) else {
                    bail!("only the computer that writes the copy can delete it");
                };
                self.connect().await?.erase(identity).await?;
                record = CloudRecord::default();
            }
            record.enter(CloudState::Off, None, self.now());
            self.parts.log.save(&record).await?;
        }
        self.announce();
        self.view().await
    }

    /// Sends everything that's waiting. Without anything to send, it only looks.
    pub async fn sync(&self) -> Result<()> {
        let mut link: Option<Box<dyn CloudLink>> = None;
        let (mut has_moved, mut has_sent) = (false, false);
        let mut bytes = 0;
        loop {
            // For one batch at a time, so that the user never waits for all of them.
            let _one = self.one_at_a_time.lock().await;
            if self.parts.log.load().await?.state != CloudState::On {
                return Ok(());
            }
            if link.is_none() {
                match self.arrive().await? {
                    Some((new, size)) => (link, bytes) = (Some(new), size),
                    None => return Ok(()),
                }
            }
            let record = self.parts.log.load().await?;
            let (Some(connected), Some(identity)) = (&link, &record.identity) else {
                return Ok(());
            };
            let space = self.settings().await?.space();
            let is_full = Room::of(bytes, space) == Room::Full;
            let key = self.parts.vault.key(identity).await?;
            let Some(batch) = self.parts.log.next_batch(&key, is_full, self.now()).await? else {
                if is_full && self.parts.log.waiting().await? > 0 {
                    bail!(full(bytes, space));
                }
                if !record.is_whole {
                    connected.finish(identity).await?;
                }
                return self.nothing_left(record, bytes, has_sent).await;
            };
            match connected.send(identity, &batch).await {
                Ok(now) => bytes = now,
                // Looking again says what happened. Once is enough.
                Err(err) if err.is::<Moved>() && !has_moved => {
                    (link, has_moved) = (None, true);
                    continue;
                }
                Err(err) => return Err(err),
            }
            self.parts.log.arrived(batch.token, self.now()).await?;
            has_sent = true;
            if !record.is_whole {
                self.announce();
            }
        }
    }

    /// Connects, and returns the line if this computer may go on sending, with what the database takes up.
    async fn arrive(&self) -> Result<Option<(Box<dyn CloudLink>, u64)>> {
        let record = self.parts.log.load().await?;
        if record.identity.is_none() {
            bail!("the cloud copy is on, but was never begun; turn it off and on again");
        }
        // Before anything else: a clone mustn't even ask as somebody that it isn't.
        if self.is_clone(&record).await? {
            self.parts.log.retire(Why::Cloned, self.now()).await?;
            self.announce();
            return Ok(None);
        }
        let link = self.connect().await?;
        let remote = link.look().await?;
        let may_send = self.settle(link.as_ref(), record, &remote).await?;
        Ok(may_send.then_some((link, remote.bytes)))
    }

    async fn nothing_left(&self, mut record: CloudRecord, bytes: u64, has_sent: bool) -> Result<()> {
        let is_news = has_sent || !record.is_whole || record.problem.is_some() || record.arrived_at.is_none();
        let now = Some(self.now());
        record.is_whole = true;
        (record.arrived_at, record.looked_at) = (now, now);
        record.bytes = Some(bytes);
        record.problem = None;
        self.parts.log.save(&record).await?;
        if is_news {
            self.announce();
        }
        Ok(())
    }

    /// Makes sense of what the server has. Returns whether to go on sending.
    async fn settle(&self, link: &dyn CloudLink, mut record: CloudRecord, remote: &Remote) -> Result<bool> {
        let log = &self.parts.log;
        let Some(mut identity) = record.identity.clone() else {
            return Ok(false);
        };
        let standing = identity.compare(record.number, remote);
        let has_arrived = matches!(standing, Standing::Arrived | Standing::Claimed { arrived: true });
        if let Some(next) = identity.next.filter(|_| has_arrived) {
            log.arrived(next, self.now()).await?;
            record = log.load().await?;
            (identity.token, identity.next) = (next, None);
        }
        match standing {
            Standing::Same | Standing::Arrived => {}
            Standing::NotBegun => {
                self.expect_room(remote).await?;
                link.begin(&identity, false).await?;
            }
            Standing::Claimed { .. } | Standing::Cloned => {
                let is_clone = standing == Standing::Cloned;
                let why = if is_clone { Why::Cloned } else { Why::Claimed };
                log.retire(why, self.now()).await?;
                self.announce();
                return Ok(false);
            }
            Standing::SetBack => return self.ask(record, Why::SetBack).await,
        }
        let key = self.parts.vault.key(&identity).await?;
        // An old description under the newest number would be somebody's doing.
        if let Some(copy) = remote.copy(identity.copy)
            && let Err(err) = self.parts.vault.head(&key, copy)
        {
            tracing::warn!("{err:#}");
            return self.ask(record, Why::SetBack).await;
        }
        // The records look different after an update of the database, so they need a new copy.
        if identity.schema != log.schema() {
            self.expect_room(remote).await?;
            let next = Identity {
                copy: CopyId::new(),
                token: Token::new(),
                next: None,
                schema: log.schema(),
                ..identity
            };
            self.parts.vault.keep(next.copy, &key).await?;
            log.begin(&next, self.now()).await?;
            link.begin(&next, false).await?;
            self.announce();
        } else if let Some((wrapped_key, passphrase_mark)) = self.parts.vault.rewrapped(&identity, &key).await? {
            link.rewrap(&identity, &wrapped_key).await?;
            record.identity = Some(Identity {
                wrapped_key,
                passphrase_mark,
                ..identity
            });
            log.save(&record).await?;
            tracing::info!("the cloud copy opens with the new passphrase now");
        }
        Ok(true)
    }

    async fn ask(&self, mut record: CloudRecord, why: Why) -> Result<bool> {
        record.enter(CloudState::Asks, Some(why), self.now());
        self.parts.log.save(&record).await?;
        self.announce();
        Ok(false)
    }

    /// Reads the whole copy, and hands its records on page by page. Fails if anything in it was changed.
    async fn read_all(
        &self,
        link: &dyn CloudLink,
        copy: &RemoteCopy,
        key: &DataKey,
        each: &mut (dyn FnMut(Opened) -> Result<()> + Send),
    ) -> Result<Head> {
        let head = self.parts.vault.head(key, copy)?;
        let head = head.context("the cloud copy has nothing in it yet")?;
        let mut reader = self.parts.vault.reader(key, copy.id);
        let mut after = Vec::new();
        loop {
            let page = link.page(copy.id, &after, PAGE).await?;
            let Some(last) = page.last() else { break };
            after.clone_from(&last.name);
            for opened in reader.read(&page)? {
                each(opened)?;
            }
        }
        reader.finish(&head)?;
        Ok(head)
    }

    /// Downloads everything and compares it with what's here.
    pub async fn check(&self) -> Result<Comparison> {
        let _one = self.one_at_a_time.lock().await;
        let record = self.parts.log.load().await?;
        let Some(identity) = record.identity.as_ref().filter(|_| record.state == CloudState::On) else {
            bail!("the cloud copy isn't on, so there's nothing to compare");
        };
        let link = self.connect().await?;
        link.hold_still().await?;
        let remote = link.look().await?;
        if !matches!(
            identity.compare(record.number, &remote),
            Standing::Same | Standing::Arrived
        ) {
            // The next visit finds out why, and says so.
            self.look_soon();
            bail!("the cloud copy isn't as this computer left it; look at `friday cloud` in a moment");
        }
        let copy = remote.copy(identity.copy).context("the copy isn't there")?;
        let key = self.parts.vault.key(identity).await?;
        let mut there = Contents::new();
        let vault = &self.parts.vault;
        self.read_all(link.as_ref(), copy, &key, &mut |Opened { record, .. }| {
            let hash = vault.hash(&record)?;
            there.insert((record.kind, record.key), hash);
            Ok(())
        })
        .await?;
        self.parts.log.compare(there).await
    }

    /// Downloads the copy and continues with it here. Nothing here or there changes until all of it was
    /// opened and checked. Then the server lets only this computer write, and the next start moves it in.
    ///
    /// If it stops in between, nothing here has changed yet, and the user takes over again.
    pub async fn take_over(&self, seen: Seen) -> Result<TakenOver> {
        let _one = self.one_at_a_time.lock().await;
        self.may_write().await?;
        let record = self.parts.log.load().await?;
        let link = self.connect().await?;
        let remote = link.look().await?;
        // It may be about to find out that another computer has taken over.
        if record.state == CloudState::On && self.settle(link.as_ref(), record, &remote).await? {
            bail!("this computer writes the cloud copy already, so there's nothing to take over");
        }
        drop(link);
        let fetched = self.fetch().await?;
        let record = self.parts.log.load().await?;
        let has_unsent = record.is_read_only() && self.parts.log.waiting().await? > 0;
        let unsent = match has_unsent {
            true => Some(self.parts.log.set_aside(self.now()).await?),
            // From the time before, if it's taking over once more.
            false => record.set_aside,
        };

        let (writer, epoch) = self.claim(seen).await?;
        let rest = async {
            // The other computer may have sent something meanwhile. Nobody can any more.
            let remote = self.connect().await?.look().await?;
            let copy = remote.current().context("the cloud copy is gone")?;
            let is_current = copy.token == fetched.copy.token;
            let Fetched {
                arrival,
                copy,
                key,
                head,
            } = match is_current {
                true => fetched,
                false => {
                    // Both use the same folder, and letting go of one empties it.
                    drop(fetched);
                    self.fetch().await?
                }
            };
            let now = self.now();
            let identity = Identity {
                copy: copy.id,
                writer,
                epoch,
                place: String::new(),
                schema: head.schema,
                token: copy.token,
                next: None,
                passphrase_mark: self.parts.vault.adopt(&copy, &key).await?,
                wrapped_key: copy.wrapped_key,
            };
            let record = CloudRecord {
                state: CloudState::On,
                why: None,
                since: Some(now),
                identity: Some(identity),
                is_whole: true,
                number: copy.number,
                arrived_at: Some(now),
                looked_at: None,
                bytes: Some(remote.bytes),
                problem: None,
                set_aside: unsent.clone(),
            };
            arrival.finish(record, now).await
        };
        let aside = rest.await.context(
            "only this computer may write the cloud copy now, but getting its records ready didn't work. Nothing was \
             lost: take over again",
        )?;
        Ok(TakenOver { aside, unsent })
    }

    /// Downloads the copy as it is at one moment, and checks it. Its records are beside this computer's own.
    async fn fetch(&self) -> Result<Fetched> {
        let link = self.connect().await?;
        link.hold_still().await?;
        let remote = link.look().await?;
        let copy = remote
            .current()
            .context("there's no whole copy in the cloud to take over")?
            .clone();
        let key = self.parts.vault.open(&copy).await?;
        let head = self.parts.vault.head(&key, &copy)?;
        let schema = head.context("the cloud copy has nothing in it yet")?.schema;
        if schema > self.parts.log.schema() {
            bail!("the cloud copy is from a newer Friday; update Friday on this computer first");
        }
        let mut arrival = self.parts.landing.begin(schema).await?;
        let head = self
            .read_all(link.as_ref(), &copy, &key, &mut |opened| arrival.add(opened))
            .await?;
        arrival.check().await?;
        Ok(Fetched {
            arrival,
            copy,
            key,
            head,
        })
    }

    /// Becomes the one who writes. The writer before may send something at any moment, which is fine, but
    /// nobody else may have taken over since the user looked.
    async fn claim(&self, seen: Seen) -> Result<(WriterId, u64)> {
        let link = self.connect().await?;
        let writer = WriterId::new();
        for _ in 0..CLAIMS {
            let now = Seen::of(&link.look().await?);
            if now.epoch != seen.epoch {
                break;
            }
            match link.take_over(now, writer).await {
                Ok(epoch) => return Ok((writer, epoch)),
                Err(err) if err.is::<Moved>() => {}
                Err(err) => return Err(err),
            }
        }
        bail!(Moved)
    }

    /// Runs for as long as this computer may write. While the copy is off, it only waits. It returns when
    /// another computer has taken over, and everything that runs by itself has to stop.
    pub async fn keep_up_to_date(&self) {
        let could_write = self.may_write().await.unwrap_or(false);
        sleep(START).await;
        let mut not_before = DateTime::<Utc>::MIN_UTC;
        let mut wait = RETRY;
        loop {
            let has_to_look = self.look_now.swap(false, Ordering::SeqCst);
            if has_to_look {
                (not_before, wait) = (DateTime::<Utc>::MIN_UTC, RETRY);
            }
            if self.now().instant() >= not_before {
                let visited = match self.is_due(has_to_look).await {
                    Ok(true) => self.sync().await,
                    other => other.map(drop),
                };
                match visited {
                    Ok(()) => wait = RETRY,
                    Err(err) => {
                        not_before = self.now().instant() + wait;
                        wait = (wait * 2).min(LONGEST_RETRY);
                        self.failed(err).await;
                    }
                }
                if could_write && !self.may_write().await.unwrap_or(true) {
                    return;
                }
            }
            let until = (not_before - self.now().instant())
                .to_std()
                .unwrap_or(LOOK_AT_THE_CLOCK);
            tokio::select! {
                _ = sleep(until.clamp(PAUSE, LOOK_AT_THE_CLOCK)) => {}
                _ = self.changed.notified() => sleep(PAUSE).await,
            }
        }
    }

    async fn is_due(&self, has_to_look: bool) -> Result<bool> {
        let record = self.parts.log.load().await?;
        if record.state != CloudState::On {
            return Ok(false);
        }
        let now = self.now().instant();
        // A clock that was set back mustn't keep it from looking.
        let is_recent = |at: Timestamp| (at.instant()..at.instant() + LOOK).contains(&now);
        let has_looked = record.looked_at.is_some_and(is_recent);
        Ok(has_to_look
            || !has_looked
            || !record.is_whole
            || record.problem.is_some()
            || self.parts.log.waiting().await? > 0)
    }

    /// Nothing is lost: what's waiting stays noted. So it's said once, and calmly.
    async fn failed(&self, err: anyhow::Error) {
        let problem = match err.downcast_ref::<Problem>() {
            Some(problem) => problem.clone(),
            None => Problem::new(ProblemKind::Other, format!("{err:#}")),
        };
        let _one = self.one_at_a_time.lock().await;
        let Ok(mut record) = self.parts.log.load().await else {
            return;
        };
        if record.problem.as_ref() == Some(&problem) || record.state != CloudState::On {
            return;
        }
        tracing::warn!("the cloud copy has to wait: {problem}");
        record.problem = Some(problem);
        if let Err(err) = self.parts.log.save(&record).await {
            tracing::warn!("{err:#}");
        }
        self.announce();
    }
}

fn full(bytes: u64, space: u64) -> Problem {
    Problem::new(
        ProblemKind::Full,
        format!(
            "{} of {} MB are used, so nothing more is sent. Delete chats that you don't need, or write a new copy \
             with `friday cloud replace`, which leaves out what was deleted",
            bytes / 1_000_000,
            space / 1_000_000
        ),
    )
}
