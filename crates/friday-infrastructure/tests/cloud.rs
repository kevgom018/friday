//! The cloud copy against a real Postgres in Docker, with two pretend computers. Without Docker these
//! tests end at once, except where `FRIDAY_NEEDS_DOCKER` is set, as in CI.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Result, bail};
use async_trait::async_trait;
use friday_application::cloud::{
    Batch, CloudLink, CloudLog, CloudParts, CloudProgress, CloudServer, CloudService, Comparison, Moved, Sealed,
};
use friday_application::ports::{EventPublisher, SecretStore, SystemClock};
use friday_domain::cloud::{
    CloudSettings, CloudState, CopyId, Identity, Problem, ProblemKind, Remote, Room, Seen, Why, WriterId,
};
use friday_domain::events::DomainEvent;
use friday_infrastructure::backups::{Files, PASSPHRASE};
use friday_infrastructure::cloud::server::Server;
use friday_infrastructure::cloud::vault::Keys;
use friday_infrastructure::cloud::{CONNECTION, script};
use friday_infrastructure::secrets::MemorySecrets;
use friday_infrastructure::settings::TomlSettings;
use friday_infrastructure::sqlite::Database;
use friday_infrastructure::sqlite::cloud::Journal;
use friday_testkit::{COPY_PASSWORD, Supabase};
use tokio::sync::Notify;

const PHRASE: &str = "seven lazy otters sing";

struct Quiet;

impl EventPublisher for Quiet {
    fn publish(&self, _: DomainEvent) {}
}

/// Loses the line at one of the steps, counted from 1. Odd: before the call gets there. Even: after it
/// did, and only the answer is lost.
struct Flaky {
    server: Server,
    steps: Arc<AtomicUsize>,
    breaks_at: usize,
}

struct FlakyLink {
    link: Box<dyn CloudLink>,
    steps: Arc<AtomicUsize>,
    breaks_at: usize,
}

impl FlakyLink {
    fn step(&self) -> Result<()> {
        if self.steps.fetch_add(1, Ordering::SeqCst) + 1 == self.breaks_at {
            bail!(Problem::new(ProblemKind::Offline, "the line broke"));
        }
        Ok(())
    }

    async fn around<T>(&self, call: impl Future<Output = Result<T>>) -> Result<T> {
        self.step()?;
        let result = call.await?;
        self.step()?;
        Ok(result)
    }
}

#[async_trait]
impl CloudServer for Flaky {
    async fn has_connection(&self, settings: &CloudSettings) -> bool {
        self.server.has_connection(settings).await
    }

    async fn connect(&self, settings: &CloudSettings) -> Result<Box<dyn CloudLink>> {
        Ok(Box::new(FlakyLink {
            link: self.server.connect(settings).await?,
            steps: self.steps.clone(),
            breaks_at: self.breaks_at,
        }))
    }
}

#[async_trait]
impl CloudLink for FlakyLink {
    async fn look(&self) -> Result<Remote> {
        self.link.look().await
    }
    async fn hold_still(&self) -> Result<()> {
        self.link.hold_still().await
    }
    async fn take_over(&self, seen: Seen, writer: WriterId) -> Result<u64> {
        self.around(self.link.take_over(seen, writer)).await
    }
    async fn begin(&self, identity: &Identity, without_old: bool) -> Result<()> {
        self.around(self.link.begin(identity, without_old)).await
    }
    async fn send(&self, identity: &Identity, batch: &Batch) -> Result<u64> {
        self.around(self.link.send(identity, batch)).await
    }
    async fn finish(&self, identity: &Identity) -> Result<()> {
        self.around(self.link.finish(identity)).await
    }
    async fn rewrap(&self, identity: &Identity, wrapped_key: &[u8]) -> Result<()> {
        self.around(self.link.rewrap(identity, wrapped_key)).await
    }
    async fn erase(&self, identity: &Identity) -> Result<()> {
        self.around(self.link.erase(identity)).await
    }
    async fn page(&self, copy: CopyId, after: &[u8], bytes: u64) -> Result<Vec<Sealed>> {
        self.link.page(copy, after, bytes).await
    }
}

/// A data folder, and what's in the keychain beside it.
struct Computer {
    dir: tempfile::TempDir,
    secrets: Arc<MemorySecrets>,
}

impl Computer {
    fn new(supabase: &Supabase) -> Self {
        let computer = Self {
            dir: tempfile::tempdir().unwrap(),
            secrets: Arc::default(),
        };
        computer.secrets.set(PASSPHRASE, PHRASE).unwrap();
        computer.secrets.set(CONNECTION, &supabase.connection()).unwrap();
        let toml = format!(
            "[backup]\npassphrase_env = \"\"\n[cloud]\nconnection_env = \"\"\ncertificate = {:?}\n",
            supabase.certificate
        );
        std::fs::write(computer.file("friday.toml"), toml).unwrap();
        Database::open(&computer.file("friday.db")).unwrap();
        computer
    }

    /// As Migration Assistant does it: the folder and the keychain.
    fn clone_whole(&self) -> Self {
        let clone = Self {
            dir: tempfile::tempdir().unwrap(),
            secrets: self.secrets.clone(),
        };
        for entry in std::fs::read_dir(self.dir.path()).unwrap() {
            let entry = entry.unwrap();
            std::fs::copy(entry.path(), clone.file(entry.file_name())).unwrap();
        }
        clone
    }

    fn file(&self, name: impl AsRef<Path>) -> PathBuf {
        self.dir.path().join(name)
    }

    fn sql(&self, sql: &str) {
        let db = rusqlite::Connection::open(self.file("friday.db")).unwrap();
        db.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
        db.pragma_update(None, "foreign_keys", "ON").unwrap();
        db.execute_batch(sql).unwrap();
    }

    fn journal(&self) -> Journal {
        let files = Files {
            data: self.dir.path().into(),
            settings: self.file("friday.toml"),
        };
        Journal::new(Arc::new(Database::open(&self.file("friday.db")).unwrap()), files)
    }

    fn service_with(&self, server: Arc<dyn CloudServer>) -> CloudService {
        let settings = Arc::new(TomlSettings::locate(Some(&self.file("friday.toml"))).unwrap());
        let parts = CloudParts {
            log: Arc::new(self.journal()),
            vault: Arc::new(Keys::new(self.secrets.clone(), settings.clone())),
            server,
            settings,
            events: Arc::new(Quiet),
            clock: Arc::new(SystemClock),
        };
        CloudService::new(parts, Arc::new(Notify::new()))
    }

    /// As after starting Friday.
    fn service(&self) -> CloudService {
        self.service_with(Arc::new(Server::new(self.secrets.clone())))
    }

    async fn sync(&self) -> CloudProgress {
        let service = self.service();
        service.sync().await.unwrap();
        service.progress().await.unwrap()
    }
}

/// Without Docker there's nothing to test.
async fn supabase() -> Option<Supabase> {
    Supabase::start(&script(COPY_PASSWORD).unwrap()).await
}

fn title(id: usize, title: &str) -> String {
    format!(
        "INSERT INTO conversations (id, title, source, created_at, updated_at) VALUES ('c{id}', '{title}', 'cli', '', '');"
    )
}

fn message(id: usize, seq: usize, text: &str) -> String {
    format!(
        "INSERT INTO messages (conversation_id, seq, role, content, created_at) VALUES ('c{id}', {seq}, 'user', '{text}', '');"
    )
}

fn all_same(comparison: &Comparison) -> u64 {
    for (kind, compared) in comparison {
        assert!(!compared.differs() && compared.waiting == 0, "{kind}: {compared:?}");
    }
    comparison.values().map(|compared| compared.same).sum()
}

fn hex(text: &str) -> String {
    text.bytes().map(|byte| format!("{byte:02x}")).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn everything_arrives_and_nothing_can_be_read_there() {
    let Some(supabase) = supabase().await else { return };
    let one = Computer::new(&supabase);
    one.sql(&(title(1, "Quantum Calculus") + &message(1, 0, "the zebra exam") + &title(2, "Trip to Ponce")));
    std::fs::write(one.file("notes.md"), "Her dog is called Bruno").unwrap();
    let service = one.service();
    assert_eq!(service.turn_on().await.unwrap().progress.record.state, CloudState::On);
    service.sync().await.unwrap();
    let view = service.progress().await.unwrap();
    assert!(view.record.is_whole && view.waiting == 0 && view.record.problem.is_none());
    let same = all_same(&service.check().await.unwrap());
    // Two conversations, a message, the row of the review, the notes and the settings.
    assert_eq!(same, 6);

    one.sql("UPDATE conversations SET title = 'Zoology' WHERE id = 'c1'");
    let before = supabase.sql("select count(*), max(number) from friday.records");
    assert_eq!(one.sync().await.record.number, view.record.number + 1);
    assert_eq!(
        (
            before.as_str(),
            supabase
                .sql("select count(*), max(number) from friday.records")
                .as_str()
        ),
        ("6|1", "6|2")
    );

    let dump = supabase.dump().to_lowercase();
    for secret in [
        "quantum",
        "calculus",
        "zebra",
        "ponce",
        "bruno",
        "zoology",
        "conversations",
        "plan_review",
        "passphrase_env",
        PHRASE,
    ] {
        assert!(!dump.contains(&secret.to_lowercase()), "{secret} can be read");
        assert!(!dump.contains(&hex(secret)), "{secret} can be read in hex");
    }

    // Deleting a chat deletes all of it there, and nothing older is left.
    one.sql("DELETE FROM conversations WHERE id = 'c1'");
    one.sync().await;
    assert_eq!(supabase.sql("select count(*) from friday.records"), "4");
    assert_eq!(all_same(&one.service().check().await.unwrap()), 4);

    // Sending again what's there already sends nothing.
    supabase.calls();
    one.sql("UPDATE conversations SET title = title");
    let number = one.journal().load().await.unwrap().number;
    assert_eq!(one.sync().await.record.number, number);
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_else_gets_in() {
    let Some(supabase) = supabase().await else { return };
    let one = Computer::new(&supabase);
    one.service().turn_on().await.unwrap();
    one.sync().await;
    let functions =
        supabase.sql("select p.oid::regprocedure from pg_proc p where pronamespace = 'friday'::regnamespace");
    let functions: Vec<_> = functions.lines().collect();
    assert_eq!(functions.len(), 9);
    for function in &functions {
        for who in ["public", "anon", "authenticated", "service_role"] {
            let asks = match who {
                // It isn't a role, so its rights are in the list itself.
                "public" => format!(
                    "select exists (select from aclexplode((select proacl from pg_proc where oid = '{function}'::regprocedure)) where grantee = 0)"
                ),
                _ => format!("select has_function_privilege('{who}', '{function}', 'execute')"),
            };
            assert_eq!(supabase.sql(&asks), "f", "{who} may run {function}");
        }
        let path = supabase.sql(&format!(
            "select proconfig from pg_proc where oid = '{function}'::regprocedure"
        ));
        assert_eq!(path, "{\"search_path=pg_catalog, pg_temp\"}", "{function}");
    }
    for who in ["anon", "authenticated", "service_role", "friday_copy"] {
        for table in ["owner", "copies", "records"] {
            let refused = supabase
                .sql_as(who, &format!("select * from friday.{table}"))
                .unwrap_err();
            assert!(refused.contains("permission denied"), "{who}, {table}: {refused}");
        }
        if who != "friday_copy" {
            assert!(supabase.sql_as(who, "select * from friday.look()").is_err());
        }
    }
    assert!(
        supabase
            .sql_as("friday_copy", "select friday.expect_writer(1, null)")
            .unwrap_err()
            .contains("permission denied")
    );
    // Even with rights that somebody gave by mistake, there are no rows to see.
    supabase.sql("grant usage on schema friday to anon; grant select on all tables in schema friday to anon;");
    for table in ["owner", "copies", "records"] {
        assert_eq!(
            supabase
                .sql_as("anon", &format!("select count(*) from friday.{table}"))
                .unwrap(),
            "0"
        );
    }
    // Running the script again takes those back, and keeps the copy.
    let records = supabase.sql("select count(*) from friday.records");
    supabase.sql(&script(COPY_PASSWORD).unwrap());
    assert!(supabase.sql_as("anon", "select count(*) from friday.records").is_err());
    assert_eq!(supabase.sql("select count(*) from friday.records"), records);
    one.sync().await;
}

/// Loses the line at every single step of a first copy in several batches and of a change after it, and
/// starts Friday again each time.
#[tokio::test(flavor = "multi_thread")]
async fn stopping_at_any_step_loses_and_repeats_nothing() {
    let Some(supabase) = supabase().await else { return };
    let mut steps_taken = 0;
    for breaks_at in 1.. {
        let one = Computer::new(&supabase);
        supabase.sql("truncate friday.copies, friday.records; update friday.owner set writer = null, current = null, before = null");
        let chats: String = (0..700).map(|id| title(id, &format!("Chat {id}"))).collect();
        one.sql(&format!("BEGIN; {chats} COMMIT;"));
        let steps = Arc::new(AtomicUsize::new(0));
        let service = || {
            one.service_with(Arc::new(Flaky {
                server: Server::new(one.secrets.clone()),
                steps: steps.clone(),
                breaks_at,
            }))
        };
        // What the user would do: try again.
        while service().progress().await.unwrap().record.state == CloudState::Off {
            let _ = service().turn_on().await;
        }
        let _ = service().sync().await;
        one.sql("DELETE FROM conversations WHERE id = 'c5'; UPDATE conversations SET title = 'x' WHERE id = 'c6'");
        let _ = service().sync().await;
        service().sync().await.unwrap();

        let view = service().progress().await.unwrap();
        assert_eq!(
            (view.record.state, view.waiting, view.record.is_whole),
            (CloudState::On, 0, true),
            "step {breaks_at}"
        );
        assert_eq!(all_same(&service().check().await.unwrap()), 699 + 2, "step {breaks_at}");
        let counts = supabase
            .sql("select count(*), count(distinct name), (select count(*) from friday.copies) from friday.records");
        assert_eq!(counts, "701|701|1", "step {breaks_at}");
        if steps.load(Ordering::SeqCst) < breaks_at {
            steps_taken = breaks_at;
            break;
        }
    }
    assert!(steps_taken > 10, "it took only {steps_taken} steps");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cloned_folder_never_sends_as_the_other_computer() {
    let Some(supabase) = supabase().await else { return };
    let one = Computer::new(&supabase);
    one.sql(&title(1, "Exam"));
    one.service().turn_on().await.unwrap();
    one.sync().await;
    let clone = one.clone_whole();
    clone.sql(&title(2, "Only on the clone"));
    supabase.calls();
    let view = clone.sync().await;
    assert_eq!(
        (view.record.state, view.record.why),
        (CloudState::Taken, Some(Why::Cloned))
    );
    assert_eq!(supabase.calls(), 0, "it didn't even connect");
    assert_eq!(view.waiting, 1, "its change is still noted");
    assert!(clone.service().turn_off(false).await.is_err());

    // The first one never notices.
    one.sql(&title(3, "On the first"));
    assert_eq!(one.sync().await.record.state, CloudState::On);

    // Even if the two places were the same, the batches have random tokens. Both make batch 3 here.
    let twin = one.clone_whole();
    let place = twin.journal().place().await.unwrap();
    twin.sql(&format!("UPDATE cloud_copy SET place = '{place}'"));
    twin.sql(&title(4, "From the twin"));
    one.sql(&title(5, "From the first"));
    assert_eq!(twin.sync().await.record.state, CloudState::On);
    let view = one.sync().await;
    assert_eq!(
        (view.record.state, view.record.why),
        (CloudState::Taken, Some(Why::Cloned))
    );
    assert_eq!(view.waiting, 1);
    assert_eq!(
        all_same(&twin.service().check().await.unwrap()),
        3 + 2,
        "nothing of the first is in there"
    );
}

/// Another computer, as the server sees it.
async fn claim(computer: &Computer) -> u64 {
    let settings = CloudSettings {
        certificate: std::fs::read_to_string(computer.file("friday.toml"))
            .unwrap()
            .lines()
            .last()
            .map(|line| line.split('"').nth(1).unwrap().to_string()),
        ..CloudSettings::default()
    };
    let link = Server::new(computer.secrets.clone()).connect(&settings).await.unwrap();
    let remote = link.look().await.unwrap();
    link.take_over(Seen::of(&remote), WriterId::new()).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn after_a_takeover_the_old_computer_keeps_what_it_couldnt_send() {
    let Some(supabase) = supabase().await else { return };
    let one = Computer::new(&supabase);
    one.sql(&title(1, "Exam"));
    one.service().turn_on().await.unwrap();
    one.sync().await;
    let before = supabase.sql("select count(*), max(number) from friday.records");

    // A batch is ready, but never left.
    one.sql(&title(2, "Not sent"));
    let view = one.service().progress().await.unwrap();
    let keys = Keys::new(
        one.secrets.clone(),
        Arc::new(TomlSettings::locate(Some(&one.file("friday.toml"))).unwrap()),
    );
    let key = friday_application::cloud::CloudVault::key(&keys, view.record.identity.as_ref().unwrap())
        .await
        .unwrap();
    let now = friday_application::ports::Clock::now(&SystemClock);
    let batch = one.journal().next_batch(&key, false, now).await.unwrap().unwrap();
    assert_eq!(
        one.journal().next_batch(&key, false, now).await.unwrap().unwrap(),
        batch,
        "byte for byte"
    );
    one.sql(&title(3, "Not sent either"));

    let epoch = claim(&one).await;
    assert_eq!(epoch, view.record.identity.as_ref().unwrap().epoch + 1);
    // The server itself refuses it, whatever the old computer thinks.
    let server = Server::new(one.secrets.clone());
    let settings = CloudSettings {
        certificate: Some(supabase.certificate.display().to_string()),
        ..CloudSettings::default()
    };
    let link = server.connect(&settings).await.unwrap();
    let identity = view.record.identity.unwrap();
    assert!(link.send(&identity, &batch).await.unwrap_err().is::<Moved>());
    assert!(link.erase(&identity).await.unwrap_err().is::<Moved>());
    assert!(link.finish(&identity).await.unwrap_err().is::<Moved>());

    let view = one.sync().await;
    assert_eq!(
        (view.record.state, view.record.why),
        (CloudState::Taken, Some(Why::Claimed))
    );
    assert_eq!(view.waiting, 2, "both are still noted");
    assert_eq!(supabase.sql("select count(*), max(number) from friday.records"), before);
    let db = rusqlite::Connection::open(one.file("friday.db")).unwrap();
    let refused = db.execute("DELETE FROM conversations", []).unwrap_err().to_string();
    assert!(refused.contains("another computer has taken over"), "{refused}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_that_was_tampered_with_is_noticed() {
    let Some(supabase) = supabase().await else { return };
    let one = Computer::new(&supabase);
    one.sql(&(title(1, "Exam") + &title(2, "Trip")));
    one.service().turn_on().await.unwrap();
    one.sync().await;
    supabase.sql("create table public.old as select * from friday.records; create table public.head as select * from friday.copies");
    one.sql("UPDATE conversations SET title = 'x'");
    one.sync().await;
    let good = "create table if not exists public.good as select * from friday.records;";
    supabase.sql(good);
    let mend = "truncate friday.records; insert into friday.records select * from public.good;";
    let tried: BTreeMap<&str, &str> = BTreeMap::from([
        (
            "a changed record",
            "update friday.records set sealed = set_byte(sealed, 40, get_byte(sealed, 40) # 1)",
        ),
        (
            "a missing one",
            "delete from friday.records where name = (select name from friday.records order by name limit 1)",
        ),
        (
            "two that were swapped",
            "update friday.records r set sealed = (select sealed from public.good g where g.name <> r.name and g.number = r.number limit 1) where number = 2",
        ),
        (
            "an older one",
            "update friday.records r set sealed = o.sealed, number = o.number from public.old o where o.name = r.name",
        ),
        (
            "an older one that says it's new",
            "update friday.records r set sealed = o.sealed from public.old o where o.name = r.name",
        ),
    ]);
    for (what, change) in tried {
        supabase.sql(change);
        let err = one.service().check().await.unwrap_err();
        assert!(format!("{err:#}").contains("cloud copy"), "{what}: {err:#}");
        supabase.sql(mend);
        one.service().check().await.unwrap();
    }

    // The whole copy from before, as from a backup of Supabase's.
    supabase.sql(
        "truncate friday.records; update friday.copies c set number = h.number, token = h.token, head = h.head from public.head h;
         insert into friday.records select * from public.old;",
    );
    one.sql(&title(3, "New"));
    let view = one.sync().await;
    assert_eq!(
        (view.record.state, view.record.why),
        (CloudState::Asks, Some(Why::SetBack))
    );
    assert_eq!(
        supabase.sql("select count(*) from friday.records"),
        "4",
        "nothing was overwritten"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_that_was_there_is_never_replaced_without_asking() {
    let Some(supabase) = supabase().await else { return };
    let one = Computer::new(&supabase);
    one.sql(&(title(1, "Exam") + &title(2, "Trip")));
    one.service().turn_on().await.unwrap();
    one.sync().await;

    let two = Computer::new(&supabase);
    let service = two.service();
    let view = service.turn_on().await.unwrap().progress;
    assert_eq!(
        (view.record.state, view.record.why),
        (CloudState::Asks, Some(Why::Found))
    );
    service.sync().await.unwrap();
    let found = service.find().await.unwrap();
    let there = found.there.unwrap();
    let first_seen = found.seen;
    assert_eq!(there.counts.as_ref().unwrap()["conversations"], 2);
    assert_eq!(found.here.get("conversations"), None);

    // With another passphrase, what the server can see is all there is.
    two.secrets.set(PASSPHRASE, "eight lazy otters sing").unwrap();
    assert_eq!(two.service().find().await.unwrap().there.unwrap().counts, None);
    two.secrets.set(PASSPHRASE, PHRASE).unwrap();

    // It went on after the user looked, so their yes doesn't count any more.
    one.sql(&title(3, "New"));
    one.sync().await;
    assert!(
        two.service()
            .replace(first_seen, false)
            .await
            .unwrap_err()
            .is::<Moved>()
    );
    let seen = two.service().find().await.unwrap().seen;
    two.service().replace(seen, false).await.unwrap();
    let view = two.sync().await;
    assert_eq!((view.record.state, view.record.is_whole), (CloudState::On, true));
    assert_eq!(one.sync().await.record.why, Some(Why::Claimed));
    assert!(one.service().replace(seen, false).await.is_err());

    // Off and on again goes on where it was.
    let number = two.journal().load().await.unwrap().number;
    two.service().turn_off(false).await.unwrap();
    two.sql(&title(9, "While it was off"));
    assert_eq!(
        two.service().turn_on().await.unwrap().progress.record.state,
        CloudState::On
    );
    let view = two.sync().await;
    assert_eq!(view.record.number, number + 1);
    assert_eq!(
        supabase.sql("select count(*) from friday.records where number > 1"),
        "1",
        "only what was new"
    );
    all_same(&two.service().check().await.unwrap());

    two.service().turn_off(true).await.unwrap();
    assert_eq!(
        supabase.sql("select (select count(*) from friday.records), (select count(*) from friday.copies)"),
        "0|0"
    );
    assert_eq!(two.service().progress().await.unwrap().record.identity, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn another_passphrase_only_changes_the_key_and_a_new_schema_makes_another_copy() {
    let Some(supabase) = supabase().await else { return };
    let one = Computer::new(&supabase);
    one.sql(&title(1, "Exam"));
    one.service().turn_on().await.unwrap();
    one.sync().await;
    let contents = supabase.sql("select md5(string_agg(sealed, '' order by name)) from friday.records");
    one.secrets.set(PASSPHRASE, "eight lazy otters sing").unwrap();
    one.sync().await;
    assert_eq!(
        supabase.sql("select md5(string_agg(sealed, '' order by name)) from friday.records"),
        contents
    );
    // A computer that knows neither key can open it with the new one, and not with the old one.
    let two = Computer::new(&supabase);
    assert_eq!(two.service().find().await.unwrap().there.unwrap().counts, None);
    two.secrets.set(PASSPHRASE, "eight lazy otters sing").unwrap();
    assert!(two.service().find().await.unwrap().there.unwrap().counts.is_some());

    let copy = supabase.sql("select current from friday.owner");
    one.sql("UPDATE cloud_copy SET schema = schema - 1");
    let view = one.sync().await;
    assert!(view.record.is_whole);
    assert_ne!(supabase.sql("select current from friday.owner"), copy);
    assert_eq!(supabase.sql("select count(*) from friday.copies"), "1");
    all_same(&one.service().check().await.unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_project_only_gets_deletions_until_there_is_room() {
    let Some(supabase) = supabase().await else { return };
    let one = Computer::new(&supabase);
    let toml = std::fs::read_to_string(one.file("friday.toml")).unwrap();
    std::fs::write(
        one.file("friday.toml"),
        toml.replace("[cloud]", "[cloud]\nspace_mb = 100"),
    )
    .unwrap();
    one.sql(&(title(1, "Exam") + &title(2, "Trip")));
    one.service().turn_on().await.unwrap();
    assert_eq!(one.sync().await.room(), Room::Plenty);

    supabase.sql(
        "create table public.filler (bytes text); alter table public.filler alter column bytes set storage external;
         insert into public.filler select repeat(md5(i::text), 32000) from generate_series(1, 90) i;",
    );
    one.sql(&(title(3, "New") + "DELETE FROM conversations WHERE id = 'c1';"));
    let service = one.service();
    let err = service.sync().await.unwrap_err();
    assert_eq!(err.downcast_ref::<Problem>().unwrap().kind, ProblemKind::Full);
    assert_eq!(service.progress().await.unwrap().waiting, 1, "the new one waits");
    assert_eq!(
        supabase.sql("select count(*) from friday.records"),
        "3",
        "a chat and two others"
    );
    // Nor is there room for a second copy beside it.
    let seen = service.find().await.unwrap().seen;
    let err = service.replace(seen, false).await.unwrap_err();
    assert!(err.to_string().contains("--delete-first"), "{err:#}");

    supabase.sql("drop table public.filler");
    let view = one.sync().await;
    assert_eq!(
        (view.waiting, view.room(), view.record.problem),
        (0, Room::Plenty, None)
    );
    all_same(&one.service().check().await.unwrap());
}

/// The user restores a backup, and looks at both sides before anything is sent.
#[tokio::test(flavor = "multi_thread")]
async fn after_a_restore_the_copy_waits_for_the_user() {
    let Some(supabase) = supabase().await else { return };
    let one = Computer::new(&supabase);
    one.sql(&title(1, "Exam"));
    one.service().turn_on().await.unwrap();
    one.sync().await;
    let backup = Database::open(&one.file("friday.db")).unwrap().snapshot().unwrap();
    one.sql(&(title(2, "After the backup") + &title(3, "And this")));
    one.sync().await;
    for name in ["friday.db", "friday.db-wal", "friday.db-shm"] {
        let _ = std::fs::remove_file(one.file(name));
    }
    std::fs::write(one.file("friday.db"), backup).unwrap();

    let view = one.sync().await;
    assert_eq!(
        (view.record.state, view.record.why),
        (CloudState::Asks, Some(Why::Restored))
    );
    assert!(one.service().turn_on().await.is_err());
    let found = one.service().find().await.unwrap();
    assert_eq!(found.there.unwrap().counts.unwrap()["conversations"], 3);
    assert_eq!(found.here["conversations"], 1);
    assert_eq!(
        supabase.sql("select count(*) from friday.records"),
        "5",
        "nothing was touched"
    );

    one.service().replace(found.seen, false).await.unwrap();
    one.sync().await;
    assert_eq!(supabase.sql("select count(*) from friday.records"), "3");
    all_same(&one.service().check().await.unwrap());
}

/// What a check is for: something went wrong here or there that nobody noticed.
#[tokio::test(flavor = "multi_thread")]
async fn a_check_counts_what_differs() {
    let Some(supabase) = supabase().await else { return };
    let one = Computer::new(&supabase);
    one.sql(&(title(1, "Exam") + &title(2, "Trip") + &title(3, "Gym")));
    one.service().turn_on().await.unwrap();
    one.sync().await;
    one.sql(&title(4, "Not sent yet"));
    // As if the triggers hadn't noticed.
    one.sql(
        "UPDATE conversations SET title = 'x' WHERE id = 'c1'; DELETE FROM conversations WHERE id = 'c2';
         DELETE FROM cloud_outbox WHERE key <> '[\"c4\"]';",
    );
    let chats = one.service().check().await.unwrap()["conversations"];
    assert_eq!((chats.same, chats.different, chats.only_here), (1, 1, 0));
    assert_eq!((chats.only_there, chats.waiting), (1, 1));
    // Off and on again looks at everything, and mends it.
    one.service().turn_off(false).await.unwrap();
    one.service().turn_on().await.unwrap();
    one.sync().await;
    all_same(&one.service().check().await.unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn what_goes_wrong_is_said_in_words() {
    let Some(supabase) = supabase().await else { return };
    let one = Computer::new(&supabase);
    let kind = async || {
        let err = one.service().turn_on().await.unwrap_err();
        let problem = err
            .downcast_ref::<Problem>()
            .unwrap_or_else(|| panic!("{err:#}"))
            .clone();
        assert!(
            !problem.message.contains(COPY_PASSWORD) && !problem.message.contains("localhost"),
            "{problem}"
        );
        problem.kind
    };
    one.secrets
        .set(CONNECTION, &supabase.connection_as("friday_copy", "notthepassword12"))
        .unwrap();
    assert_eq!(kind().await, ProblemKind::Refused);
    one.secrets.set(CONNECTION, &supabase.connection()).unwrap();
    let toml = std::fs::read_to_string(one.file("friday.toml")).unwrap();
    std::fs::write(
        one.file("friday.toml"),
        toml.lines()
            .filter(|line| !line.starts_with("certificate"))
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();
    assert_eq!(kind().await, ProblemKind::Certificate);
    std::fs::write(one.file("friday.toml"), toml).unwrap();
    supabase.cut(true);
    assert_eq!(kind().await, ProblemKind::Offline);
    supabase.cut(false);
    supabase.sql("drop schema friday cascade");
    assert_eq!(kind().await, ProblemKind::NotSetUp);
    one.secrets.delete(CONNECTION).unwrap();
    assert_eq!(kind().await, ProblemKind::Missing);
}
