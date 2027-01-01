//! A scratch `fridayd` (its own data folder, config and socket) talking to a fake
//! OpenAI-compatible server, so tests never touch real data, keys or models.
#![cfg(unix)]

mod agenda;
mod letters;
mod line;
mod mcp;
mod postgres;

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use chrono::Timelike;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream, UnixStream};

pub use agenda::{Agenda, Deleting, FRIDAY};
pub use letters::Letters;
pub use line::Line;
pub use postgres::{COPY_PASSWORD, Supabase};

/// A request's headers, with their names in lower case.
type Headers = BTreeMap<String, String>;

/// Scripted model replies, in order: `text("...")`, `tool("name", {...})` or `stream([...])`.
#[derive(Clone, Default)]
pub struct Script {
    replies: Arc<Mutex<VecDeque<Value>>>,
    /// For requests to name a conversation, which come between the others. Without one here
    /// they fail, and the conversation keeps its first question as the title.
    titles: Arc<Mutex<VecDeque<Value>>>,
    /// Answer requests for a stream with "400 Bad Request", as some servers do.
    refuse_streams: Arc<AtomicBool>,
    offered: Arc<Mutex<Vec<String>>>,
    /// Which model each request was for, in order.
    asked: Arc<Mutex<Vec<String>>>,
    /// What Ollama says about its models, if the pretend model is one of them.
    shown: Arc<Mutex<Option<Value>>>,
    /// What the search service finds, whatever the search.
    results: Arc<Mutex<Value>>,
    searches: Arc<Mutex<Vec<Value>>>,
    moodle: Arc<Mutex<BTreeMap<String, Value>>>,
    moodle_requests: Arc<Mutex<Vec<String>>>,
    /// Google's answers and Microsoft's, by address.
    services: Arc<Mutex<BTreeMap<String, Value>>>,
    service_requests: Arc<Mutex<Vec<String>>>,
    agenda: Arc<Mutex<Agenda>>,
    letters: Arc<Mutex<Letters>>,
    pushed: Arc<Mutex<Vec<Pushed>>>,
    /// The status that the push service answers with, if not that it's fine.
    push_status: Arc<Mutex<Option<u16>>>,
}

/// A notification that the push service got, still encrypted.
#[derive(Clone)]
pub struct Pushed {
    pub path: String,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

/// A reply in pieces, a moment apart. The others arrive whole even if a stream was asked for.
pub fn stream(pieces: &[&str]) -> Value {
    json!({ "stream": pieces })
}

/// Not a reply: the server is too busy, and asks to come back in so many seconds.
pub fn busy(seconds: u32) -> Value {
    json!({ "busy": seconds })
}

/// Not a reply: this model's free requests for today are used up. As Google says it, with a delay
/// that means nothing.
pub fn used_up() -> Value {
    json!({ "used_up": "GenerateRequestsPerDayPerProjectPerModel-FreeTier" })
}

pub fn text(text: &str) -> Value {
    json!({"choices": [{"message": {"content": text}, "finish_reason": "stop"}]})
}

pub fn tool(name: &str, input: Value) -> Value {
    json!({"choices": [{"message": {"content": null, "tool_calls": [
        {"id": "call_1", "type": "function", "function": {"name": name, "arguments": input.to_string()}}
    ]}, "finish_reason": "tool_calls"}]})
}

impl Script {
    pub fn push(&self, replies: impl IntoIterator<Item = Value>) {
        self.replies.lock().unwrap().extend(replies);
    }

    pub fn push_title(&self, title: &str) {
        self.titles.lock().unwrap().push_back(text(title));
    }

    pub fn refuse_streams(&self) {
        self.refuse_streams.store(true, Ordering::Relaxed);
    }

    /// The names of the tools the model could use the last time it was asked.
    pub fn offered(&self) -> Vec<String> {
        self.offered.lock().unwrap().clone()
    }

    /// Be Ollama, which says this about each model.
    pub fn show(&self, about: Value) {
        *self.shown.lock().unwrap() = Some(about);
    }

    pub fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }

    /// Each has a `title`, `url` and `content`, as Tavily sends them.
    pub fn find(&self, results: Value) {
        *self.results.lock().unwrap() = results;
    }

    /// The bodies of the searches the service got.
    pub fn searches(&self) -> Vec<Value> {
        self.searches.lock().unwrap().clone()
    }

    /// What the Moodle site answers when this function is called. Any other isn't allowed there.
    pub fn moodle(&self, function: &str, answer: Value) {
        self.moodle.lock().unwrap().insert(function.into(), answer);
    }

    /// The first line and the body of every request Moodle got.
    pub fn moodle_requests(&self) -> Vec<String> {
        self.moodle_requests.lock().unwrap().clone()
    }

    fn answer_as_moodle(&self, head: &str, body: &str) -> Value {
        self.moodle_requests.lock().unwrap().push(format!("{head}\n{body}"));
        let fields: BTreeMap<_, _> = body.split('&').filter_map(|field| field.split_once('=')).collect();
        let function = fields.get("wsfunction").copied().unwrap_or_default();
        let answers = self.moodle.lock().unwrap();
        // One submission's status depends on which.
        let which = fields.get("assignid").map(|id| format!("{function}:{id}"));
        which
            .and_then(|which| answers.get(&which))
            .or_else(|| answers.get(function))
            .cloned()
            .unwrap_or_else(|| json!({"exception": "x", "errorcode": "accessexception", "message": "no"}))
    }

    /// What Google answers for addresses that begin with `path`, such as `/token`. The
    /// longest one given counts. An `error` with a `code` is sent with that status.
    pub fn google(&self, path: &str, answer: Value) {
        self.serve(format!("/google{path}"), answer);
    }

    /// The first line and the body of every request Google got.
    pub fn google_requests(&self) -> Vec<String> {
        self.requests_to(" /google/")
    }

    /// The same for Microsoft, such as `/v1.0/me/messages`. Text is sent as it is, for calendars.
    pub fn outlook(&self, path: &str, answer: Value) {
        self.serve(format!("/outlook{path}"), answer);
    }

    pub fn outlook_requests(&self) -> Vec<String> {
        self.requests_to(" /outlook/")
    }

    fn serve(&self, path: String, answer: Value) {
        self.services.lock().unwrap().insert(path, answer);
    }

    fn requests_to(&self, service: &str) -> Vec<String> {
        let all = self.service_requests.lock().unwrap();
        all.iter()
            .filter(|request| request.contains(service))
            .cloned()
            .collect()
    }

    fn answer_as_service(&self, head: &str, headers: &Headers, body: &str) -> (String, String) {
        self.service_requests.lock().unwrap().push(format!("{head}\n{body}"));
        if head.contains(" /google/calendarmcp/mcp/v1") {
            return self
                .agenda()
                .answer(head, headers, &serde_json::from_str(body).unwrap());
        }
        let path = head.split(' ').nth(1).unwrap();
        let answers = self.services.lock().unwrap();
        let found = answers.iter().rev().find(|(known, _)| path.starts_with(known.as_str()));
        // What a test says it answers comes before the mailbox.
        if found.is_none() && path.starts_with("/google/gmailmcp/") {
            let request = serde_json::from_str(body).unwrap();
            return self.letters.lock().unwrap().answer(head, headers, &request);
        }
        let missing = json!({"error": {"code": 404}});
        let answer = found.map_or(missing, |(_, answer)| answer.clone());
        let status = match &answer["error"] {
            Value::Null => "200 OK".into(),
            error => format!("{} Refused", error["code"].as_u64().unwrap_or(400)),
        };
        let body = answer.as_str().map_or_else(|| answer.to_string(), str::to_string);
        (status, body)
    }

    /// The calendars that can be written to.
    pub fn agenda(&self) -> MutexGuard<'_, Agenda> {
        self.agenda.lock().unwrap()
    }

    /// The mailbox of the Google account.
    pub fn letters(&self) -> MutexGuard<'_, Letters> {
        self.letters.lock().unwrap()
    }

    /// What the push service got.
    pub fn pushed(&self) -> Vec<Pushed> {
        self.pushed.lock().unwrap().clone()
    }

    pub fn answer_pushes_with(&self, status: u16) {
        *self.push_status.lock().unwrap() = Some(status);
    }

    /// How many replies are left.
    pub fn left(&self) -> usize {
        self.replies.lock().unwrap().len()
    }
}

/// A model at `/v1`, a search service at `/search`, a Moodle site at `/moodle`, Google at `/google`,
/// Microsoft at `/outlook` and a push service at `/push`. Returns the port they're on.
pub async fn fake_services(script: Script) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let script = script.clone();
            tokio::spawn(async move {
                let mut stream = BufReader::new(stream);
                loop {
                    let mut length = 0;
                    let mut is_search = false;
                    let mut head = String::new();
                    let mut headers = Headers::new();
                    loop {
                        let mut line = String::new();
                        if stream.read_line(&mut line).await.unwrap_or(0) == 0 {
                            return;
                        }
                        if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                            length = value.trim().parse().unwrap();
                        }
                        if let Some((name, value)) = line.split_once(": ") {
                            headers.insert(name.to_lowercase(), value.trim().to_string());
                        }
                        is_search |= line.starts_with("POST /search ");
                        if head.is_empty() {
                            head = line.trim().to_string();
                        }
                        if line.trim().is_empty() {
                            break;
                        }
                    }
                    let mut body = vec![0; length];
                    stream.read_exact(&mut body).await.unwrap();
                    if head.starts_with("POST /push/") {
                        script.pushed.lock().unwrap().push(Pushed {
                            path: head.split(' ').nth(1).unwrap().to_string(),
                            headers,
                            body,
                        });
                        let status = script.push_status.lock().unwrap().unwrap_or(201);
                        send(&mut stream, &format!("{status} Answer"), r#"{"reason": "Pretend"}"#).await;
                        continue;
                    }
                    if head.contains(" /moodle/") {
                        let answer = script.answer_as_moodle(&head, &String::from_utf8(body).unwrap());
                        send(&mut stream, "200 OK", &answer.to_string()).await;
                        continue;
                    }
                    if head.contains(" /google/") || head.contains(" /outlook/") {
                        let (status, answer) =
                            script.answer_as_service(&head, &headers, &String::from_utf8(body).unwrap());
                        send(&mut stream, &status, &answer).await;
                        continue;
                    }
                    if head.starts_with("POST /api/show ") {
                        let shown = script.shown.lock().unwrap().clone();
                        let status = shown.as_ref().map_or("404 Not Found", |_| "200 OK");
                        send(&mut stream, status, &shown.unwrap_or_default().to_string()).await;
                        continue;
                    }
                    let request: Value = serde_json::from_slice(&body).unwrap();
                    if !is_search {
                        let model = request["model"].as_str().unwrap_or_default();
                        script.asked.lock().unwrap().push(model.to_string());
                    }
                    let (status, reply) = if is_search {
                        script.searches.lock().unwrap().push(request);
                        let results = script.results.lock().unwrap().clone();
                        ("200 OK", json!({ "results": results }).to_string())
                    } else if request["stream"] == true && script.refuse_streams.load(Ordering::Relaxed) {
                        ("400 Bad Request", "streaming is not supported".to_string())
                    } else {
                        // Friday's own turns always offer tools; naming a conversation never does.
                        let replies = match request["tools"].as_array() {
                            Some(tools) => {
                                let name = |tool: &Value| tool["function"]["name"].as_str().unwrap().to_string();
                                *script.offered.lock().unwrap() = tools.iter().map(name).collect();
                                &script.replies
                            }
                            None => &script.titles,
                        };
                        match replies.lock().unwrap().pop_front() {
                            Some(reply) if reply.get("stream").is_some() => ("stream", reply["stream"].to_string()),
                            Some(reply) if reply.get("busy").is_some() => {
                                let details = json!([{ "retryDelay": format!("{}s", reply["busy"]) }]);
                                let error = json!({ "error": { "code": 503, "details": details } });
                                ("503 Service Unavailable", error.to_string())
                            }
                            Some(reply) if reply.get("used_up").is_some() => {
                                let details = json!([
                                    { "violations": [{ "quotaId": reply["used_up"], "quotaValue": "20" }] },
                                    { "retryDelay": "2s" },
                                ]);
                                let error = json!([{ "error": { "code": 429, "details": details } }]);
                                ("429 Too Many Requests", error.to_string())
                            }
                            Some(reply) => ("200 OK", reply.to_string()),
                            // Not a status that Friday tries again after.
                            None => ("403 Forbidden", "the script ran out".to_string()),
                        }
                    };
                    if status == "stream" {
                        let pieces: Vec<String> = serde_json::from_str(&reply).unwrap();
                        return send_stream(stream, &pieces).await;
                    }
                    send(&mut stream, status, &reply).await;
                }
            });
        }
    });
    port
}

async fn send(stream: &mut BufReader<TcpStream>, status: &str, body: &str) {
    let response = format!(
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    );
    // The client may have left.
    let _ = stream.write_all(response.as_bytes()).await;
}

/// Splits a command line the way a shell would, knowing only spaces and single quotes.
pub fn words(line: &str) -> Vec<String> {
    line.split('\'')
        .enumerate()
        .flat_map(|(index, part)| match index % 2 {
            1 => vec![part.to_string()], // between quotes
            _ => part.split_whitespace().map(str::to_string).collect(),
        })
        .collect()
}

/// Server-sent events, ended by closing the connection. The client may leave halfway.
async fn send_stream(mut stream: BufReader<TcpStream>, pieces: &[String]) {
    let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";
    let mut events: Vec<Value> = pieces
        .iter()
        .map(|piece| json!({"choices": [{"delta": {"content": piece}}]}))
        .collect();
    events.push(json!({"choices": [{"delta": {}, "finish_reason": "stop"}]}));
    if stream.write_all(head.as_bytes()).await.is_err() {
        return;
    }
    for event in events {
        if stream.write_all(format!("data: {event}\n\n").as_bytes()).await.is_err() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let _ = stream.write_all(b"data: [DONE]\n\n").await;
}

/// Builds one of Friday's programs if needed, and returns where it is. Cargo only does this
/// by itself for programs in the same crate as the test.
///
/// `--workspace` because `--package` would pick slightly different dependency features than
/// `cargo test --workspace` did, and recompile half the tree.
///
/// Built once per test process: Cargo replaces the file every time, and it would be missing
/// for a moment while another test is starting it.
pub fn program(name: &str) -> PathBuf {
    static BUILT: Mutex<BTreeMap<String, PathBuf>> = Mutex::new(BTreeMap::new());
    // Held while building. A failed build poisons it, and then every test should fail.
    let mut built = BUILT.lock().unwrap();
    built.entry(name.to_string()).or_insert_with(|| build(name)).clone()
}

fn build(name: &str) -> PathBuf {
    // This test runs from somewhere under <target>/debug.
    let test = std::env::current_exe().unwrap();
    let debug = test
        .ancestors()
        .find(|dir| dir.file_name().is_some_and(|name| name == "debug"))
        .expect("tests run from a debug build");
    let mut build = Command::new(env!("CARGO"));
    // `cargo test` describes this crate in CARGO_* variables, and Tauri adds the oldest macOS the
    // app runs on. Some build scripts run again when those change, which would recompile the TLS
    // stack on every test run, for minutes.
    for (name, _) in std::env::vars_os() {
        let from_cargo = name.to_string_lossy().starts_with("CARGO_") && name != "CARGO_HOME";
        if from_cargo || name == "MACOSX_DEPLOYMENT_TARGET" {
            build.env_remove(name);
        }
    }
    let built = build
        .args(["build", "--quiet", "--workspace", "--bin", name, "--target-dir"])
        .arg(debug.parent().unwrap())
        .status()
        .unwrap();
    assert!(built.success(), "could not build {name}");
    debug.join(name)
}

const PRETEND_OSASCRIPT: &str = "pretend-osascript";

/// A pretend Mail app in this folder: the program to run in the place of `osascript`, and the file with what it has.
/// What it was asked is added to a file with the same name and `.log`.
pub fn pretend_mail(dir: &Path, mail: &Value) -> (PathBuf, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let (file, program) = (dir.join("mail.json"), dir.join(PRETEND_OSASCRIPT));
    std::fs::write(&file, mail.to_string()).unwrap();
    let fake = self::program("fake-mail");
    std::fs::write(&program, format!("#!/bin/sh\nexec {fake:?} {file:?} \"$@\"\n")).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    (program, file)
}

/// What the keychain would hold for an account that signs in in the browser.
const SIGN_IN: &str =
    r#"{"client": {"id": "test-client", "secret": "not-a-real-secret"}, "refresh_token": "not-a-real-token"}"#;

/// What signs the notifications of a scratch instance: thirty-two sevens.
const PUSH_KEY: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc";

/// What the backups of a scratch instance are encrypted with.
pub const PASSPHRASE: &str = "seven lazy otters sing";

/// Twelve hours that begin one to two hours after this one. With the usual ones, a plan depends on when the
/// tests run: shortly before the end of the day, what's left of it gets half of a task.
fn study_hours(now: u32) -> String {
    format!("{:02}:00-{:02}:00", (now + 2) % 24, (now + 14) % 24)
}

/// A data folder and config of its own, pointed at a fake model.
pub struct Scratch {
    pub dir: tempfile::TempDir,
    pub script: Script,
    /// How Outlook is signed in to, if not as the others.
    pub outlook: Option<String>,
    /// The connection to the cloud copy, if this instance has one.
    pub supabase: Option<String>,
}

impl Scratch {
    pub async fn new() -> Self {
        let script = Script::default();
        let port = fake_services(script.clone()).await;
        let study_hours = study_hours(chrono::Local::now().hour());
        let config = format!(
            "# my notes\ndefault_provider = \"fake\"\n\n[providers.fake]\nkind = \"openai_compatible\"\nbase_url = \"http://127.0.0.1:{port}/v1\"\nmodel = \"fake-1\" # the model\napi_key_env = \"FRIDAY_TEST_KEY\"\n\n[providers.private]\nkind = \"openai_compatible\"\nbase_url = \"http://127.0.0.1:{port}/v1\"\nmodel = \"private-1\"\napi_key_env = \"FRIDAY_TEST_KEY\"\n\n[search]\nbase_url = \"http://127.0.0.1:{port}\"\napi_key_env = \"FRIDAY_TEST_KEY\"\n\n[moodle]\nurl = \"http://127.0.0.1:{port}/moodle\"\ntoken_env = \"FRIDAY_TEST_KEY\"\n\n[google]\ntest_server = \"http://127.0.0.1:{port}/google\"\nsign_in_env = \"FRIDAY_TEST_SIGN_IN\"\nplan_sign_in_env = \"FRIDAY_TEST_SIGN_IN\"\n\n[outlook]\ntest_server = \"http://127.0.0.1:{port}/outlook\"\nsign_in_env = \"FRIDAY_TEST_OUTLOOK\"\n\n[planner]\nsuggest = false\nstudy_hours = \"{study_hours}\"\n\n[backup]\npassphrase_env = \"FRIDAY_TEST_PASSPHRASE\"\n"
        );
        let scratch = Self::with_config(script, &config);
        // Always, so that no test can reach the Mail app of whoever runs it.
        let program = scratch.dir.path().join(PRETEND_OSASCRIPT);
        scratch.configure(&format!("[mail]\ntest_program = {program:?}\n"));
        scratch
    }

    /// The usual model and the private one are at the other end of a line that can be cut. A third one, on
    /// this computer, stands in for them. They all read from the same script.
    pub async fn with_local_model() -> (Self, Line) {
        let scratch = Self::new().await;
        let services = scratch.services();
        let line = Line::to(services.rsplit_once(':').unwrap().1.parse().unwrap()).await;
        let file = scratch.dir.path().join("friday.toml");
        let config = std::fs::read_to_string(&file).unwrap();
        let config = config
            .replace(&format!("{services}/v1"), &format!("http://127.0.0.1:{}/v1", line.port))
            .replace(
                "default_provider = \"fake\"",
                "default_provider = \"fake\"\nprivate_provider = \"private\"\noffline_provider = \"local\"",
            );
        std::fs::write(&file, config).unwrap();
        scratch.configure(&format!(
            "[providers.local]\nkind = \"openai_compatible\"\nbase_url = \"{services}/v1\"\nmodel = \"local-1\"\n"
        ));
        (scratch, line)
    }

    /// Outlook is read from a published calendar, at `/outlook/calendar.ics`.
    pub async fn with_calendar_link() -> Self {
        let mut scratch = Self::new().await;
        let config = std::fs::read_to_string(scratch.dir.path().join("friday.toml")).unwrap();
        let server = config.split('"').find(|part| part.ends_with("/outlook")).unwrap();
        scratch.outlook = Some(json!({ "calendar_link": format!("{server}/calendar.ics") }).to_string());
        scratch
    }

    pub fn with_config(script: Script, config: &str) -> Self {
        // Unix socket paths are limited to about 100 characters; macOS's default temp dir is long.
        let dir = tempfile::Builder::new().prefix("friday").tempdir_in("/tmp").unwrap();
        std::fs::write(dir.path().join("friday.toml"), config).unwrap();
        Self {
            dir,
            script,
            outlook: None,
            supabase: None,
        }
    }

    /// Gives this computer a pretend Mail app (`fake-mail.rs`), with this in it. Returns the file, to change it.
    pub fn with_mail_app(&self, mail: &Value) -> PathBuf {
        pretend_mail(self.dir.path(), mail).1
    }

    /// Where the pretend services are.
    pub fn services(&self) -> String {
        let config = std::fs::read_to_string(self.dir.path().join("friday.toml")).unwrap();
        let model = config.split('"').find_map(|part| part.strip_suffix("/v1"));
        model.unwrap().to_string()
    }

    /// Lets this instance keep its cloud copy there.
    pub fn use_supabase(&mut self, supabase: &Supabase) {
        self.supabase = Some(supabase.connection());
        self.configure(&format!("[cloud]\ncertificate = {:?}\n", supabase.certificate));
    }

    /// Adds to `friday.toml`.
    pub fn configure(&self, more: &str) {
        let file = self.dir.path().join("friday.toml");
        let config = std::fs::read_to_string(&file).unwrap();
        std::fs::write(file, format!("{config}\n{more}")).unwrap();
    }

    /// Lists the pretend MCP server in `friday.toml`, behaving this way (`fake-mcp.rs`).
    pub fn integrate(&self, name: &str, behavior: &str, trusted: bool) {
        self.integrate_program(name, &program("fake-mcp"), behavior, trusted);
    }

    pub fn integrate_program(&self, name: &str, program: &Path, behavior: &str, trusted: bool) {
        let file = self.dir.path().join("friday.toml");
        let mut config = std::fs::read_to_string(&file).unwrap();
        config.push_str(&format!(
            "\n[integrations.{name}]\ncommand = {program:?}\nargs = [{behavior:?}]\ntrusted = {trusted}\n"
        ));
        std::fs::write(file, config).unwrap();
    }

    /// A program that sees only this scratch folder.
    pub fn command(&self, program: &Path) -> Command {
        let mut command = Command::new(program);
        command
            .env("FRIDAY_DATA_DIR", self.dir.path())
            .env("FRIDAY_CONFIG", self.dir.path().join("friday.toml"))
            // Set, so the keychain is never consulted.
            .env("FRIDAY_TEST_KEY", "not-a-real-key")
            .env("FRIDAY_TEST_PASSPHRASE", PASSPHRASE)
            .env("FRIDAY_SUPABASE", self.supabase.as_deref().unwrap_or("none"))
            .env("FRIDAY_TEST_PUSH_KEY", PUSH_KEY)
            .env("FRIDAY_TEST_SIGN_IN", SIGN_IN)
            .env("FRIDAY_TEST_OUTLOOK", self.outlook.as_deref().unwrap_or(SIGN_IN));
        command
    }
}

pub struct Daemon {
    process: Child,
    pub scratch: Scratch,
}

impl std::ops::Deref for Daemon {
    type Target = Scratch;
    fn deref(&self) -> &Scratch {
        &self.scratch
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Daemon {
    pub async fn start() -> Self {
        Self::start_in(Scratch::new().await).await
    }

    pub async fn start_in(scratch: Scratch) -> Self {
        let process = Self::spawn(&scratch);
        let daemon = Self { process, scratch };
        daemon.until_it_answers().await;
        daemon
    }

    /// Stops it without a goodbye and starts it again, with the same data.
    pub async fn restart(&mut self) {
        self.process.kill().unwrap();
        self.process.wait().unwrap();
        self.process = Self::spawn(&self.scratch);
        self.until_it_answers().await;
    }

    fn spawn(scratch: &Scratch) -> Child {
        scratch
            .command(&program("fridayd"))
            // Everything it could log, so a test can check what never is.
            .env("RUST_LOG", "trace")
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(scratch.dir.path().join("log")).unwrap())
            .spawn()
            .unwrap()
    }

    /// What it logged since it started.
    pub fn log(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("log")).unwrap()
    }

    async fn until_it_answers(&self) {
        for _ in 0..200 {
            if UnixStream::connect(self.socket()).await.is_ok() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("fridayd did not start");
    }

    pub fn socket(&self) -> PathBuf {
        self.dir.path().join("fridayd.sock")
    }

    pub async fn connect(&self) -> Client {
        let (reader, writer) = UnixStream::connect(self.socket()).await.unwrap().into_split();
        Client {
            reader: BufReader::new(reader),
            writer,
        }
    }
}

/// Speaks raw JSON, so the tests pin the wire format and not only the Rust types.
pub struct Client {
    reader: BufReader<OwnedReadHalf>,
    writer: OwnedWriteHalf,
}

impl Client {
    pub async fn send(&mut self, message: Value) {
        self.send_raw(&message.to_string()).await;
    }

    pub async fn send_raw(&mut self, line: &str) {
        self.writer.write_all(format!("{line}\n").as_bytes()).await.unwrap();
    }

    pub async fn next(&mut self) -> Value {
        let mut line = String::new();
        let read = tokio::time::timeout(Duration::from_secs(10), self.reader.read_line(&mut line));
        assert!(
            read.await.expect("no message in time").unwrap() > 0,
            "connection closed"
        );
        serde_json::from_str(&line).unwrap()
    }

    pub async fn request(&mut self, message: Value) -> Value {
        self.send(message).await;
        self.next().await
    }

    /// As [`Client::request`], for a daemon that may be about to start again. `None` if it did.
    pub async fn ask(&mut self, message: Value) -> Option<Value> {
        self.writer.write_all(format!("{message}\n").as_bytes()).await.ok()?;
        let mut line = String::new();
        self.reader.read_line(&mut line).await.ok()?;
        serde_json::from_str(&line).ok()
    }

    /// Reads until a message whose `type` (or an event whose `kind`) is `wanted`.
    pub async fn until(&mut self, wanted: &str) -> Value {
        loop {
            let message = self.next().await;
            if message["type"] == wanted {
                return message;
            }
            if message["event"]["kind"] == wanted {
                return message["event"].clone();
            }
        }
    }
}
