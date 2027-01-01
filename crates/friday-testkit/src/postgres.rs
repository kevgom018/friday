//! A pretend Supabase: the official Postgres in Docker, on this computer only, with Supabase's public
//! roles, behind a server that speaks TLS with a certificate made for the test.
//!
//! All tests share one container, each with a database of its own. It stops and removes itself ten
//! minutes after the last test that used it began.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};

const CONTAINER: &str = "friday-test-postgres";
/// Both only ever exist in that container.
const ADMIN: &str = "friday-test-admin";
/// The password of Friday's role there.
pub const COPY_PASSWORD: &str = "fridaytestcopy1234";

/// As Supabase has them. `owner` is like its `postgres`, which isn't a superuser.
const ROLES: &str = "do $$ declare who text; begin
    foreach who in array array['anon', 'authenticated', 'service_role', 'owner'] loop
        if not exists (select from pg_roles where rolname = who) then
            execute format('create role %I login password %L', who, 'friday-test-admin');
        end if;
    end loop;
    alter role service_role bypassrls;
    alter role owner createrole;
end $$;";

/// What the script and the daemons in other tests may do at the same moment, to the same role.
const TRIES: usize = 40;

pub struct Supabase {
    database: String,
    port: u16,
    /// The certificate of the authority that signed the server's.
    pub certificate: PathBuf,
    line: Arc<Line>,
    _dir: tempfile::TempDir,
}

/// The line between Friday and the server.
#[derive(Default)]
struct Line {
    is_cut: AtomicBool,
    cut: Notify,
    /// How many connections were made.
    calls: AtomicUsize,
}

fn docker(args: &[&str]) -> Output {
    Command::new("docker").args(args).output().expect("docker can't be run")
}

fn is_there() -> bool {
    let quiet = Command::new("docker")
        .args(["info"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    quiet.is_ok_and(|status| status.success())
}

fn port() -> Option<u16> {
    let found = docker(&["port", CONTAINER, "5432/tcp"]);
    let text = String::from_utf8_lossy(&found.stdout).to_string();
    text.lines().next()?.rsplit(':').next()?.trim().parse().ok()
}

/// Runs SQL and returns what it printed, one line for each row, or what went wrong.
fn psql(user: &str, password: &str, database: &str, sql: &str) -> Result<String, String> {
    let password = format!("PGPASSWORD={password}");
    let mut process = Command::new("docker")
        .args([
            "exec",
            "-i",
            "-e",
            &password,
            CONTAINER,
            "psql",
            "-h",
            "127.0.0.1",
            "-U",
            user,
        ])
        .args(["-d", database, "-v", "ON_ERROR_STOP=1", "-qAt"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("docker can't be run");
    // psql may stop reading at the first error.
    let _ = process.stdin.take().unwrap().write_all(sql.as_bytes());
    let output = process.wait_with_output().unwrap();
    match output.status.success() {
        true => Ok(String::from_utf8_lossy(&output.stdout).trim().to_string()),
        false => Err(String::from_utf8_lossy(&output.stderr).to_string()),
    }
}

fn patiently(user: &str, database: &str, sql: &str) {
    let mut last = String::new();
    for _ in 0..TRIES {
        match psql(user, ADMIN, database, sql) {
            Ok(_) => return,
            Err(err) => last = err,
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    panic!("the test database isn't ready: {last}");
}

/// Starts the container unless it's there. Returns its port.
fn start() -> u16 {
    if docker(&["exec", CONTAINER, "touch", "/tmp/alive"]).status.success()
        && let Some(port) = port()
    {
        return port;
    }
    let script = "touch /tmp/alive; docker-entrypoint.sh postgres -c fsync=off -c max_connections=300 & \
        while [ -n \"$(find /tmp/alive -mmin -10)\" ]; do sleep 5; done";
    let password = format!("POSTGRES_PASSWORD={ADMIN}");
    // Another test may do the same at this moment. Then this one fails, and its container is used.
    docker(&[
        "run",
        "-d",
        "--rm",
        "--name",
        CONTAINER,
        "--label",
        "friday-test",
        "-p",
        "127.0.0.1::5432",
        "-e",
        &password,
        "postgres:17",
        "sh",
        "-c",
        script,
    ]);
    for _ in 0..TRIES * 5 {
        if let Some(port) = port() {
            return port;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    panic!("the container {CONTAINER} didn't start");
}

/// An authority, and a certificate of `localhost` that it signed.
fn certificates() -> (String, ServerConfig) {
    let mut authority = CertificateParams::new(Vec::new()).unwrap();
    authority.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let authority_key = KeyPair::generate().unwrap();
    let root = authority.self_signed(&authority_key).unwrap();
    let issuer = Issuer::new(authority, authority_key);
    let key = KeyPair::generate().unwrap();
    let server = CertificateParams::new(vec!["localhost".to_string()]).unwrap();
    let server = server.signed_by(&key, &issuer).unwrap();
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der()));
    let provider = Arc::new(tokio_rustls::rustls::crypto::aws_lc_rs::default_provider());
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![server.der().clone()], key)
        .unwrap();
    (root.pem(), config)
}

/// Postgres asks for TLS in the clear first, and expects one letter back.
async fn carry(mut client: TcpStream, tls: TlsAcceptor, to: u16) -> std::io::Result<()> {
    let mut request = [0; 8];
    client.read_exact(&mut request).await?;
    if request != [0, 0, 0, 8, 4, 210, 22, 47] {
        // Somebody who talks without TLS.
        return Ok(());
    }
    client.write_all(b"S").await?;
    let mut client = tls.accept(client).await?;
    let mut server = TcpStream::connect(("127.0.0.1", to)).await?;
    tokio::io::copy_bidirectional(&mut client, &mut server).await?;
    Ok(())
}

impl Supabase {
    /// A new project in which this script was run. `None` without Docker: then the test has nothing to
    /// run on and ends, unless `FRIDAY_NEEDS_DOCKER` says that it has to.
    pub async fn start(script: &str) -> Option<Self> {
        let script = script.replace("connection limit 10 ", "connection limit 200 ");
        let ready = tokio::task::spawn_blocking(move || {
            if !is_there() {
                assert!(
                    std::env::var_os("FRIDAY_NEEDS_DOCKER").is_none(),
                    "Docker isn't running, and FRIDAY_NEEDS_DOCKER is set"
                );
                eprintln!("skipped: this test needs Docker");
                return None;
            }
            let port = start();
            patiently("postgres", "postgres", "select 1");
            patiently("postgres", "postgres", ROLES);
            let mut random = [0; 8];
            std::io::Read::read_exact(&mut std::fs::File::open("/dev/urandom").unwrap(), &mut random).unwrap();
            let database = format!("t{:x}", u64::from_ne_bytes(random));
            patiently(
                "postgres",
                "postgres",
                &format!("create database {database} owner owner"),
            );
            patiently("owner", &database, &script);
            Some((port, database))
        });
        let (postgres, database) = ready.await.unwrap()?;

        let dir = tempfile::tempdir().unwrap();
        let (authority, server) = certificates();
        let certificate = dir.path().join("authority.crt");
        std::fs::write(&certificate, authority).unwrap();
        let tls = TlsAcceptor::from(Arc::new(server));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let line = Arc::new(Line::default());
        let shared = line.clone();
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                if shared.is_cut.load(Ordering::SeqCst) {
                    continue;
                }
                shared.calls.fetch_add(1, Ordering::SeqCst);
                let (tls, line) = (tls.clone(), shared.clone());
                tokio::spawn(async move {
                    tokio::select! {
                        _ = carry(client, tls, postgres) => {}
                        _ = line.cut.notified() => {}
                    }
                });
            }
        });
        Some(Self {
            database,
            port,
            certificate,
            line,
            _dir: dir,
        })
    }

    /// As it would be in the keychain.
    pub fn connection(&self) -> String {
        self.connection_as("friday_copy", COPY_PASSWORD)
    }

    pub fn connection_as(&self, user: &str, password: &str) -> String {
        format!(
            "postgresql://{user}:{password}@localhost:{}/{}",
            self.port, self.database
        )
    }

    /// Cuts the line, also for those who are talking, or mends it.
    pub fn cut(&self, is_cut: bool) {
        self.line.is_cut.store(is_cut, Ordering::SeqCst);
        if is_cut {
            self.line.cut.notify_waiters();
        }
    }

    /// How many connections have been made since the last time that somebody asked.
    pub fn calls(&self) -> usize {
        self.line.calls.swap(0, Ordering::SeqCst)
    }

    /// Runs SQL as the superuser, whom Supabase is. One line for each row, with `|` between columns.
    pub fn sql(&self, sql: &str) -> String {
        psql("postgres", ADMIN, &self.database, sql).unwrap_or_else(|err| panic!("{err}"))
    }

    /// Runs SQL as somebody else, such as `anon`. What they're told if they may not.
    pub fn sql_as(&self, user: &str, sql: &str) -> Result<String, String> {
        let password = if user == "friday_copy" { COPY_PASSWORD } else { ADMIN };
        psql(user, password, &self.database, sql)
    }

    /// Everything that's in the database, as text. Bytes are in hex.
    pub fn dump(&self) -> String {
        let password = format!("PGPASSWORD={ADMIN}");
        let dump = docker(&[
            "exec",
            "-e",
            &password,
            CONTAINER,
            "pg_dump",
            "-h",
            "127.0.0.1",
            "-U",
            "postgres",
            "--inserts",
            &self.database,
        ]);
        assert!(dump.status.success());
        String::from_utf8_lossy(&dump.stdout).to_string()
    }
}
