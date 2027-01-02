//! The connection to Supabase's Postgres. Always over TLS, only to a server that Supabase's own
//! authority vouches for, and only as the role that can do nothing else. It calls the functions of
//! `setup.sql` and never touches a table.
//!
//! No message from here has the connection string in it, or a part of it.

use std::error::Error;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use async_trait::async_trait;
use friday_application::cloud::{Batch, CloudLink, CloudServer, Moved, Sealed};
use friday_application::ports::SecretStore;
use friday_domain::Timestamp;
use friday_domain::cloud::{
    CloudSettings, CopyId, Identity, Problem, ProblemKind, Remote, RemoteCopy, Seen, Token, WriterId,
};
use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject;
use rustls::{ClientConfig, RootCertStore};
use tokio::time::timeout;
use tokio_postgres::config::{Host, SslMode};
use tokio_postgres::types::ToSql;
use tokio_postgres::{Client, Config, Row};
use tokio_postgres_rustls::MakeRustlsConnect;

use super::CONNECTION;
use crate::secrets::find_key;

/// "Supabase Root 2021 CA", which signs the certificates of all its databases. docs/operations.md says
/// how to compare it with the one in the dashboard.
const AUTHORITY: &[u8] = include_bytes!("supabase-root-2021.crt");

const ROLE: &str = "friday_copy";
/// Which version of `setup.sql` this Friday needs.
const SCRIPT: u32 = 1;
/// The transaction pooler hands out another connection for each transaction.
const WRONG_PORT: u16 = 6543;

const CONNECT: Duration = Duration::from_secs(15);
/// A batch is about 1 MB, which takes a while on a slow line.
const CALL: Duration = Duration::from_secs(90);

fn problem(kind: ProblemKind, message: impl Into<String>) -> anyhow::Error {
    anyhow!(Problem::new(kind, message))
}

/// Checks a connection string, without connecting. Says what's wrong without repeating it.
pub fn parse(text: &str) -> Result<Config> {
    let wrong = |message: &str| problem(ProblemKind::Refused, message);
    let text = text.trim();
    if text.contains("[YOUR-PASSWORD]") || text.contains("[PASSWORD]") {
        return Err(wrong("put the password of `friday_copy` in the connection string"));
    }
    let config: Config = text.parse().map_err(|_| {
        wrong("that isn't a connection string; copy it again from Connect → Session pooler in Supabase")
    })?;
    let user = config.get_user().unwrap_or_default();
    // Through the pooler, it's followed by the name of the project.
    if user.split('.').next() != Some(ROLE) {
        return Err(wrong(
            "the connection has to sign in as `friday_copy`, which can only reach the copy; put that in the place \
             of `postgres` before the dot",
        ));
    }
    if config.get_password().is_none_or(<[u8]>::is_empty) {
        return Err(wrong("the connection string has no password"));
    }
    if config.get_ports().contains(&WRONG_PORT) {
        return Err(wrong(
            "that's the transaction pooler; choose the session pooler, which has port 5432",
        ));
    }
    match config.get_hosts() {
        [Host::Tcp(_)] => Ok(config),
        _ => Err(wrong("the connection string has to name one server")),
    }
}

fn tls(settings: &CloudSettings) -> Result<MakeRustlsConnect> {
    let bytes = match &settings.certificate {
        Some(path) => std::fs::read(path).with_context(|| format!("could not read the certificate {path}"))?,
        None => AUTHORITY.to_vec(),
    };
    let mut roots = RootCertStore::empty();
    for certificate in CertificateDer::pem_slice_iter(&bytes) {
        roots.add(certificate.context("the server's certificate authority can't be read")?)?;
    }
    if roots.is_empty() {
        return Err(problem(
            ProblemKind::Certificate,
            "the file in `cloud.certificate` has no certificate in it",
        ));
    }
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(MakeRustlsConnect::new(config))
}

/// Whether the server couldn't prove who it is.
fn is_certificate(err: &(dyn Error + 'static)) -> bool {
    let inside = |err: &(dyn Error + 'static)| {
        matches!(
            err.downcast_ref::<rustls::Error>(),
            Some(rustls::Error::InvalidCertificate(_) | rustls::Error::NoCertificatesPresented)
        )
    };
    let mut next = Some(err);
    while let Some(err) = next {
        let wrapped = err.downcast_ref::<std::io::Error>().and_then(|err| err.get_ref());
        if inside(err) || wrapped.is_some_and(|err| inside(err)) {
            return true;
        }
        next = err.source();
    }
    false
}

/// What happened, and what the user can do about it.
fn explain(err: tokio_postgres::Error) -> anyhow::Error {
    let Some(answer) = err.as_db_error() else {
        if is_certificate(&err) {
            return problem(
                ProblemKind::Certificate,
                "the server couldn't prove that it's Supabase's, so nothing was sent. Somebody may be in between, such \
                 as a network that reads along",
            );
        }
        tracing::debug!("the cloud copy's server: {err}");
        return problem(ProblemKind::Offline, "Supabase can't be reached");
    };
    let message = answer.message();
    match answer.code().code() {
        "ZF001" | "ZF002" => anyhow!(Moved),
        "28P01" | "28000" => problem(
            ProblemKind::Refused,
            "Supabase refused the sign-in of `friday_copy`; run the script of `friday cloud script` again and save the \
             connection with its password",
        ),
        "3F000" | "42883" | "42501" | "42P01" => problem(
            ProblemKind::NotSetUp,
            "the project isn't set up for Friday; run the script of `friday cloud script` in its SQL Editor",
        ),
        "25006" | "53100" => problem(
            ProblemKind::Full,
            "Supabase only lets Friday read, because the project is full",
        ),
        // The pooler's own, for a project that it doesn't know now.
        _ if message.to_lowercase().contains("not found") => problem(
            ProblemKind::Paused,
            "Supabase doesn't know this project now. It may be paused: open it in the dashboard and restore it. \
             Otherwise, look at the name after `friday_copy.` in the connection",
        ),
        "57P03" | "53300" | "57P01" | "57014" => problem(
            ProblemKind::Offline,
            "Supabase can't answer now; Friday tries again later",
        ),
        code => problem(ProblemKind::Other, format!("Supabase says: {message} ({code})")),
    }
}

async fn within<T>(time: Duration, call: impl Future<Output = Result<T, tokio_postgres::Error>>) -> Result<T> {
    match timeout(time, call).await {
        Ok(result) => result.map_err(explain),
        Err(_) => Err(problem(ProblemKind::Offline, "Supabase didn't answer in time")),
    }
}

pub struct Server {
    secrets: Arc<dyn SecretStore>,
}

impl Server {
    pub fn new(secrets: Arc<dyn SecretStore>) -> Self {
        Self { secrets }
    }

    async fn connection(&self, settings: &CloudSettings) -> Option<String> {
        let (secrets, variable) = (self.secrets.clone(), settings.connection_env.clone());
        // Reading it can block while macOS asks the user.
        let read = move || find_key(CONNECTION, variable.as_deref(), secrets.as_ref()).0;
        tokio::task::spawn_blocking(read).await.ok().flatten()
    }
}

#[async_trait]
impl CloudServer for Server {
    async fn has_connection(&self, settings: &CloudSettings) -> bool {
        self.connection(settings).await.is_some()
    }

    async fn connect(&self, settings: &CloudSettings) -> Result<Box<dyn CloudLink>> {
        let text = self.connection(settings).await.ok_or_else(|| {
            problem(
                ProblemKind::Missing,
                "the connection to Supabase isn't saved on this computer; run `friday auth set supabase`",
            )
        })?;
        let mut config = parse(&text)?;
        config.ssl_mode(SslMode::Require);
        config.application_name("friday");
        config.keepalives_idle(Duration::from_secs(30));
        let (client, line) = within(CONNECT, config.connect(tls(settings)?)).await?;
        // It ends when the client is dropped.
        tokio::spawn(async move {
            if let Err(err) = line.await {
                tracing::debug!("the line to the cloud copy broke: {err}");
            }
        });
        Ok(Box::new(Link(client)))
    }
}

struct Link(Client);

type Values<'a> = &'a [&'a (dyn ToSql + Sync)];

impl Link {
    async fn rows(&self, sql: &str, values: Values<'_>) -> Result<Vec<Row>> {
        within(CALL, self.0.query(sql, values)).await
    }

    async fn run(&self, sql: &str, values: Values<'_>) -> Result<()> {
        self.rows(sql, values).await.map(drop)
    }

    async fn number(&self, sql: &str, values: Values<'_>) -> Result<u64> {
        let rows = self.rows(sql, values).await?;
        let row = rows.first().context("Supabase gave no answer")?;
        Ok(row.try_get::<_, i64>(0)? as u64)
    }
}

/// Uuids travel as text, and so do times.
const LOOK: &str = "SELECT script, epoch, writer::text, current::text, before::text, bytes,
        to_char(since AT TIME ZONE 'utc', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"'),
        copy::text, number, token::text, wrapped_key, head,
        to_char(sent_at AT TIME ZONE 'utc', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')
    FROM friday.look()";

fn optional<T>(row: &Row, column: usize, parse: impl FnOnce(&str) -> Result<T>) -> Result<Option<T>> {
    let text: Option<&str> = row.try_get(column)?;
    text.map(parse).transpose()
}

#[async_trait]
impl CloudLink for Link {
    async fn look(&self) -> Result<Remote> {
        let rows = self.rows(LOOK, &[]).await?;
        let first = rows.first().context("Supabase gave no answer")?;
        let script = first.try_get::<_, i32>(0)? as u32;
        if script < SCRIPT {
            return Err(problem(
                ProblemKind::NotSetUp,
                "the project was set up for an older Friday; run the script of `friday cloud script` there again",
            ));
        }
        let mut copies = Vec::new();
        for row in &rows {
            let Some(id) = optional(row, 7, CopyId::parse)? else {
                continue;
            };
            copies.push(RemoteCopy {
                id,
                number: row.try_get::<_, i64>(8)? as u64,
                token: Token::parse(row.try_get(9)?)?,
                wrapped_key: row.try_get(10)?,
                head: row.try_get(11)?,
                sent_at: optional(row, 12, Timestamp::parse)?,
            });
        }
        Ok(Remote {
            script,
            epoch: first.try_get::<_, i64>(1)? as u64,
            writer: optional(first, 2, WriterId::parse)?,
            current: optional(first, 3, CopyId::parse)?,
            before: optional(first, 4, Token::parse)?,
            bytes: first.try_get::<_, i64>(5)? as u64,
            since: optional(first, 6, Timestamp::parse)?,
            copies,
        })
    }

    async fn hold_still(&self) -> Result<()> {
        let sql = "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY";
        within(CALL, self.0.batch_execute(sql)).await
    }

    async fn take_over(&self, seen: Seen, writer: WriterId) -> Result<u64> {
        let token = seen.token.map(|token| token.to_string());
        self.number(
            "SELECT friday.take_over($1, $2::text::uuid, $3::text::uuid)",
            &[&(seen.epoch as i64), &token, &writer.to_string()],
        )
        .await
    }

    async fn begin(&self, identity: &Identity, without_old: bool) -> Result<()> {
        self.run(
            "SELECT friday.begin_copy($1, $2::text::uuid, $3::text::uuid, $4::text::uuid, $5, $6)",
            &[
                &(identity.epoch as i64),
                &identity.writer.to_string(),
                &identity.copy.to_string(),
                &identity.token.to_string(),
                &identity.wrapped_key,
                &without_old,
            ],
        )
        .await
    }

    async fn send(&self, identity: &Identity, batch: &Batch) -> Result<u64> {
        let (names, contents): (Vec<&[u8]>, Vec<Option<&[u8]>>) = batch
            .records
            .iter()
            .map(|(name, sealed)| (name.as_slice(), sealed.as_deref()))
            .unzip();
        self.number(
            "SELECT friday.send($1, $2::text::uuid, $3::text::uuid, $4::text::uuid, $5::text::uuid, $6, $7, $8, $9)",
            &[
                &(identity.epoch as i64),
                &identity.writer.to_string(),
                &identity.copy.to_string(),
                &batch.last.to_string(),
                &batch.token.to_string(),
                &(batch.number as i64),
                &batch.head,
                &names,
                &contents,
            ],
        )
        .await
    }

    async fn finish(&self, identity: &Identity) -> Result<()> {
        self.run(
            "SELECT friday.finish($1, $2::text::uuid, $3::text::uuid)",
            &[
                &(identity.epoch as i64),
                &identity.writer.to_string(),
                &identity.copy.to_string(),
            ],
        )
        .await
    }

    async fn rewrap(&self, identity: &Identity, wrapped_key: &[u8]) -> Result<()> {
        self.run(
            "SELECT friday.rewrap($1, $2::text::uuid, $3::text::uuid, $4)",
            &[
                &(identity.epoch as i64),
                &identity.writer.to_string(),
                &identity.copy.to_string(),
                &wrapped_key,
            ],
        )
        .await
    }

    async fn erase(&self, identity: &Identity) -> Result<()> {
        self.run(
            "SELECT friday.erase($1, $2::text::uuid)",
            &[&(identity.epoch as i64), &identity.writer.to_string()],
        )
        .await
    }

    async fn page(&self, copy: CopyId, after: &[u8], bytes: u64) -> Result<Vec<Sealed>> {
        let sql = "SELECT name, number, sealed FROM friday.page($1::text::uuid, $2, $3)";
        let rows = self.rows(sql, &[&copy.to_string(), &after, &(bytes as i64)]).await?;
        let sealed = rows.iter().map(|row| {
            Ok(Sealed {
                name: row.try_get(0)?,
                number: row.try_get::<_, i64>(1)? as u64,
                contents: row.try_get(2)?,
            })
        });
        sealed.collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_right_kind_of_connection_is_used() {
        let good = "postgresql://friday_copy.abcdefgh:secret123@aws-0-us-east-1.pooler.supabase.com:5432/postgres";
        assert!(parse(good).is_ok());
        assert!(parse("postgresql://friday_copy:secret123@db.abcdefgh.supabase.co:5432/postgres").is_ok());
        for (bad, says) in [
            (good.replace("friday_copy.", "postgres."), "friday_copy"),
            (good.replace("friday_copy.", "friday_copy2."), "friday_copy"),
            (good.replace("5432", "6543"), "session pooler"),
            (good.replace("secret123", "[YOUR-PASSWORD]"), "password"),
            (good.replace(":secret123", ""), "no password"),
            ("secret123".into(), "connection string"),
            (
                good.replace("@aws-0-us-east-1.pooler.supabase.com:5432", "@"),
                "one server",
            ),
        ] {
            let err = parse(&bad).unwrap_err().to_string();
            assert!(err.contains(says), "{err}");
            assert!(!err.contains("secret123") && !err.contains("abcdefgh"), "{err}");
        }
    }

    #[test]
    fn the_certificate_of_supabase_can_be_used() {
        assert!(tls(&CloudSettings::default()).is_ok());
    }
}
