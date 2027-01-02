//! The **cloud copy**: an encrypted copy of Friday's records on a server, which another computer can
//! take over from (docs/decisions/0047-an-encrypted-copy-in-supabase.md). This computer stays the main
//! copy. The rules here say when it may send, and what it means when the server has something else than
//! this computer expects.

use std::collections::BTreeMap;
use std::fmt;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::shared::{Timestamp, named_enum, typed_id};

typed_id!(
    /// One copy. A new key or another version of the database makes another.
    CopyId
);
typed_id!(
    /// What a computer is called there. At random, so it says nothing about the computer.
    WriterId
);
typed_id!(
    /// A batch of changes. Each has a new one, so two computers can't mistake each other's.
    Token
);

named_enum!(CloudState {
    Off = "off",
    On = "on",
    /// Nothing is sent until the user decides.
    Asks = "asks",
    /// Another computer has taken over. The records here can only be read.
    Taken = "taken",
});

named_enum!(
    /// Why it asks, or is taken.
    Why {
        /// A backup was restored here, and the copy may be newer.
        Restored = "restored",
        /// There was a copy already when this computer wanted to begin one.
        Found = "found",
        /// The server has an older copy than it had, or none.
        SetBack = "set_back",
        /// Another computer took over, and says so itself.
        Claimed = "claimed",
        /// This folder is a clone of another one, which may still be used.
        Cloned = "cloned",
    }
);

named_enum!(ProblemKind {
    /// No connection. It usually goes away by itself.
    Offline = "offline",
    /// The project is paused or gone, or the name in the connection string is wrong.
    Paused = "paused",
    /// The password or the role.
    Refused = "refused",
    /// The server couldn't prove that it's Supabase's.
    Certificate = "certificate",
    /// The script wasn't run there, or an older one was.
    NotSetUp = "not_set_up",
    Full = "full",
    /// Something is missing on this computer: the connection, the passphrase or the key.
    Missing = "missing",
    Other = "other",
});

/// Why the copy can't be written or read now, in words for the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    #[serde(with = "problem_kind")]
    pub kind: ProblemKind,
    pub message: String,
}

mod problem_kind {
    use serde::{Deserialize, Deserializer, Serializer};

    use super::ProblemKind;

    pub fn serialize<S: Serializer>(kind: &ProblemKind, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(kind.as_str())
    }

    /// One that a newer Friday wrote is just a problem.
    pub fn deserialize<'a, D: Deserializer<'a>>(from: D) -> Result<ProblemKind, D::Error> {
        Ok(ProblemKind::parse(&String::deserialize(from)?).unwrap_or(ProblemKind::Other))
    }
}

impl Problem {
    pub fn new(kind: ProblemKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Problem {}

/// Where the copy is, and how much room there is. Whether it's on isn't a setting: it belongs to the
/// records.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CloudSettings {
    /// An environment variable with the connection string, for computers without a keychain.
    pub connection_env: Option<String>,
    /// The certificate of the server's authority, if it isn't the one that Friday has for Supabase.
    pub certificate: Option<String>,
    /// How big the database there may get.
    pub space_mb: u32,
}

impl Default for CloudSettings {
    fn default() -> Self {
        Self {
            connection_env: Some("FRIDAY_SUPABASE".into()),
            certificate: None,
            // Supabase's Free plan.
            space_mb: 500,
        }
    }
}

impl CloudSettings {
    pub fn check(&self) -> Result<()> {
        if self.space_mb < 100 {
            bail!("the cloud copy needs at least 100 MB: an empty database at Supabase takes about half of that");
        }
        Ok(())
    }

    pub fn space(&self) -> u64 {
        u64::from(self.space_mb) * 1_000_000
    }
}

/// How full the database there is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Room {
    Plenty,
    /// From 60 %: 300 of 500 MB.
    Filling,
    /// From 80 %: 400 of 500 MB.
    NearlyFull,
    /// From 95 %: 475 of 500 MB. Nothing more is sent, so that Supabase never has to stop it.
    Full,
}

impl Room {
    pub fn of(bytes: u64, space: u64) -> Self {
        match bytes * 100 / space.max(1) {
            95.. => Self::Full,
            80.. => Self::NearlyFull,
            60.. => Self::Filling,
            _ => Self::Plenty,
        }
    }
}

/// How the copy is doing, as this computer knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudRecord {
    pub state: CloudState,
    pub why: Option<Why>,
    /// Since when it's in this state.
    pub since: Option<Timestamp>,
    /// Which copy, and as whom this computer writes it.
    pub identity: Option<Identity>,
    /// Everything arrived once. Until then, the copy before it is the one that counts.
    pub is_whole: bool,
    /// The last batch that arrived.
    pub number: u64,
    /// The last time that nothing was left to send.
    pub arrived_at: Option<Timestamp>,
    pub looked_at: Option<Timestamp>,
    /// What the database there takes up.
    pub bytes: Option<u64>,
    pub problem: Option<Problem>,
    /// The file with what was never sent from here.
    pub set_aside: Option<String>,
}

impl Default for CloudRecord {
    fn default() -> Self {
        Self {
            state: CloudState::Off,
            why: None,
            since: None,
            identity: None,
            is_whole: false,
            number: 0,
            arrived_at: None,
            looked_at: None,
            bytes: None,
            problem: None,
            set_aside: None,
        }
    }
}

/// Everything that lets this computer write, and know its own batches again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub copy: CopyId,
    pub writer: WriterId,
    pub epoch: u64,
    /// A hash that's different for each computer and each database file.
    pub place: String,
    /// The version of the database that the copy's records are in.
    pub schema: u32,
    /// The last batch that arrived.
    pub token: Token,
    /// The one on its way.
    pub next: Option<Token>,
    /// The data key, which only the passphrase opens.
    pub wrapped_key: Vec<u8>,
    /// Tells whether that's still the user's passphrase.
    pub passphrase_mark: Vec<u8>,
}

impl CloudRecord {
    /// Whether copied records may change here.
    pub fn is_read_only(&self) -> bool {
        self.state == CloudState::Taken
    }

    pub fn enter(&mut self, state: CloudState, why: Option<Why>, now: Timestamp) {
        self.state = state;
        self.why = why;
        self.since = Some(now);
        self.problem = None;
    }
}

/// What the server has, in numbers that it can see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    /// Which version of the script was run there.
    pub script: u32,
    pub epoch: u64,
    pub writer: Option<WriterId>,
    /// When the writer took over.
    pub since: Option<Timestamp>,
    /// The last batch before that.
    pub before: Option<Token>,
    /// The copy that counts.
    pub current: Option<CopyId>,
    pub copies: Vec<RemoteCopy>,
    /// What the whole database takes up.
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteCopy {
    pub id: CopyId,
    pub number: u64,
    pub token: Token,
    pub wrapped_key: Vec<u8>,
    /// Encrypted. Missing until the first batch.
    pub head: Option<Vec<u8>>,
    /// By the server's clock.
    pub sent_at: Option<Timestamp>,
}

impl Remote {
    pub fn copy(&self, id: CopyId) -> Option<&RemoteCopy> {
        self.copies.iter().find(|copy| copy.id == id)
    }

    pub fn current(&self) -> Option<&RemoteCopy> {
        self.copy(self.current?)
    }
}

/// What the server's numbers mean for this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// It has all that arrived from here, and nothing else.
    Same,
    /// The batch on its way has arrived, though nobody said so.
    Arrived,
    /// The copy was never begun there.
    NotBegun,
    /// Another computer took over. `arrived` says whether the batch on its way still made it.
    Claimed { arrived: bool },
    /// Somebody else writes as this computer.
    Cloned,
    /// It's from before what this computer sent.
    SetBack,
}

impl Identity {
    /// A batch counts as this computer's only if it has one of the two tokens that were made here.
    /// Numbers prove nothing: a clone has the same.
    pub fn compare(&self, number: u64, remote: &Remote) -> Standing {
        if remote.epoch < self.epoch {
            return Standing::SetBack;
        }
        if remote.epoch > self.epoch || remote.writer != Some(self.writer) {
            let arrived = self.next.is_some() && remote.before == self.next;
            return Standing::Claimed { arrived };
        }
        match remote.copy(self.copy) {
            None if number == 0 => Standing::NotBegun,
            None => Standing::SetBack,
            Some(copy) if copy.token == self.token => Standing::Same,
            Some(copy) if Some(copy.token) == self.next => Standing::Arrived,
            Some(copy) if copy.number < number => Standing::SetBack,
            Some(_) => Standing::Cloned,
        }
    }
}

/// How many records of each kind there are, for the user to recognize a copy. The kinds are the names of
/// the tables.
pub type Counts = BTreeMap<String, u64>;

/// What the user calls each kind, in the order to show them. Some kinds are one thing to them.
pub const WORDS: &[(&str, &str)] = &[
    ("conversations", "chats"),
    ("messages", "messages"),
    ("goals", "goals"),
    ("tasks", "tasks"),
    ("events", "events"),
    ("routines", "routines"),
    ("blocks", "planned blocks"),
    ("proposals", "proposed plans"),
    ("plan_review", "planning notes"),
    ("plan_known", "planning notes"),
    ("audit_log", "log entries"),
    ("integrations", "accounts"),
    ("account_calendars", "calendars"),
    (FILE, "notes and settings"),
];

/// What the user calls a kind. A newer Friday may have kinds that this one doesn't know.
pub fn word(kind: &str) -> &'static str {
    let known = WORDS.iter().find(|(known, _)| *known == kind);
    known.map_or("other records", |(_, words)| words)
}

/// Adds up what belongs to the same words, in their order.
pub fn in_words<'a, T: Default>(
    kinds: impl IntoIterator<Item = (&'a String, T)>,
    add: impl Fn(&mut T, T),
) -> Vec<(&'static str, T)> {
    let mut found: BTreeMap<usize, T> = BTreeMap::new();
    for (kind, value) in kinds {
        let words = word(kind);
        let place = WORDS
            .iter()
            .position(|(_, known)| *known == words)
            .unwrap_or(WORDS.len());
        add(found.entry(place).or_default(), value);
    }
    let words = |place: usize| WORDS.get(place).map_or("other records", |(_, words)| *words);
    found.into_iter().map(|(place, value)| (words(place), value)).collect()
}

/// A record of this computer's, before it's encrypted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// The table, or [`FILE`].
    pub kind: String,
    /// Its primary key, as a JSON array.
    pub key: String,
    pub row: Map<String, Value>,
}

/// The kind of `notes.md` and `friday.toml`.
pub const FILE: &str = "file";

/// What a copy says about itself. It's encrypted, and sent again with every batch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Head {
    pub number: u64,
    pub token: String,
    pub writer: String,
    pub at: String,
    /// The version of the database that the records are in.
    pub schema: u32,
    /// The Friday that wrote it.
    pub friday: String,
    pub counts: Counts,
    /// Of all the records, in hex.
    pub fingerprint: String,
}

/// What a copy says about itself, once it's opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub changed_at: Option<Timestamp>,
    pub number: u64,
    /// Missing if this computer has no passphrase that opens it.
    pub counts: Option<Counts>,
    pub bytes: u64,
}

/// A moment of the server's. Whoever replaces the copy or takes over says which one they saw, so that
/// nothing that came after it is lost without a word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen {
    pub epoch: u64,
    pub token: Option<Token>,
}

impl Seen {
    pub fn of(remote: &Remote) -> Self {
        Self {
            epoch: remote.epoch,
            token: remote.current().map(|copy| copy.token),
        }
    }

    pub fn parse(text: &str) -> Result<Self> {
        let (epoch, token) = text.split_once(':').unwrap_or((text, ""));
        let Ok(epoch) = epoch.parse() else {
            bail!("look at the copy again first");
        };
        let token = (!token.is_empty()).then(|| Token::parse(token)).transpose()?;
        Ok(Self { epoch, token })
    }
}

impl fmt::Display for Seen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:", self.epoch)?;
        self.token.map_or(Ok(()), |token| token.fmt(f))
    }
}

/// What encrypts the records: 32 random bytes.
#[derive(Clone, PartialEq, Eq)]
pub struct DataKey([u8; 32]);

impl DataKey {
    pub fn new(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn reveal(&self) -> &[u8; 32] {
        &self.0
    }
}

/// So that it can't end up in a log by accident.
impl fmt::Debug for DataKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DataKey(hidden)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_are_said_in_the_users_words() {
        let counts = Counts::from([
            ("tasks".into(), 2),
            ("plan_known".into(), 3),
            ("plan_review".into(), 1),
            ("conversations".into(), 1),
            ("from_the_future".into(), 7),
        ]);
        let words = in_words(counts.iter().map(|(kind, count)| (kind, *count)), |sum, count| {
            *sum += count
        });
        let expected = [("chats", 1), ("tasks", 2), ("planning notes", 4), ("other records", 7)];
        assert_eq!(words, expected);
    }

    fn identity() -> Identity {
        Identity {
            copy: CopyId::new(),
            writer: WriterId::new(),
            epoch: 3,
            place: "here".into(),
            schema: 20,
            token: Token::new(),
            next: Some(Token::new()),
            wrapped_key: Vec::new(),
            passphrase_mark: Vec::new(),
        }
    }

    /// The server as this computer left it after its seventh batch.
    fn remote(identity: &Identity) -> Remote {
        Remote {
            script: 1,
            epoch: identity.epoch,
            writer: Some(identity.writer),
            since: None,
            before: None,
            current: Some(identity.copy),
            copies: vec![RemoteCopy {
                id: identity.copy,
                number: 7,
                token: identity.token,
                wrapped_key: Vec::new(),
                head: None,
                sent_at: None,
            }],
            bytes: 0,
        }
    }

    #[test]
    fn only_a_batch_with_this_computers_token_is_its_own() {
        let here = identity();
        let mut there = remote(&here);
        assert_eq!(here.compare(7, &there), Standing::Same);

        there.copies[0].number = 8;
        there.copies[0].token = here.next.unwrap();
        assert_eq!(here.compare(7, &there), Standing::Arrived);

        // The number that's expected, but somebody else's batch.
        there.copies[0].token = Token::new();
        assert_eq!(here.compare(7, &there), Standing::Cloned);
        there.copies[0].number = 7;
        assert_eq!(here.compare(7, &there), Standing::Cloned);

        there.copies[0].number = 6;
        assert_eq!(here.compare(7, &there), Standing::SetBack);
        there.copies.clear();
        assert_eq!(here.compare(7, &there), Standing::SetBack);
        assert_eq!(here.compare(0, &there), Standing::NotBegun);
    }

    #[test]
    fn after_a_takeover_it_knows_whether_its_last_batch_made_it() {
        let here = identity();
        let mut there = remote(&here);
        there.epoch = 4;
        there.writer = Some(WriterId::new());
        there.before = Some(here.token);
        assert_eq!(here.compare(7, &there), Standing::Claimed { arrived: false });
        there.before = here.next;
        assert_eq!(here.compare(7, &there), Standing::Claimed { arrived: true });
        // Nothing was on its way.
        let idle = Identity { next: None, ..here };
        there.before = None;
        assert_eq!(idle.compare(7, &there), Standing::Claimed { arrived: false });

        there.epoch = 2;
        assert_eq!(idle.compare(7, &there), Standing::SetBack);
    }

    #[test]
    fn room_runs_out_in_steps() {
        let space = CloudSettings::default().space();
        let room = |mb: u64| Room::of(mb * 1_000_000, space);
        assert_eq!(room(60), Room::Plenty);
        assert_eq!((room(299), room(300)), (Room::Plenty, Room::Filling));
        assert_eq!((room(399), room(400)), (Room::Filling, Room::NearlyFull));
        assert_eq!((room(474), room(475)), (Room::NearlyFull, Room::Full));
        assert!(
            CloudSettings {
                space_mb: 10,
                ..Default::default()
            }
            .check()
            .is_err()
        );
    }

    #[test]
    fn what_was_seen_comes_back_from_its_text() {
        for seen in [
            Seen { epoch: 0, token: None },
            Seen {
                epoch: 12,
                token: Some(Token::new()),
            },
        ] {
            assert_eq!(Seen::parse(&seen.to_string()).unwrap(), seen);
        }
        assert!(Seen::parse("x").is_err());
    }

    #[test]
    fn keys_stay_out_of_logs() {
        assert_eq!(format!("{:?}", DataKey::new([7; 32])), "DataKey(hidden)");
    }
}
