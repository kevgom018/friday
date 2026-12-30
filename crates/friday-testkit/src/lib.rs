//! A scratch `fridayd` (its own data folder, config and socket) talking to a fake
//! OpenAI-compatible server, so tests never touch real data, keys or models.
#![cfg(unix)]

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream, UnixStream};

/// Scripted model replies, in order: `text("...")`, `tool("name", {...})` or `stream([...])`.
#[derive(Clone, Default)]
pub struct Script {
    replies: Arc<Mutex<VecDeque<Value>>>,
    /// For requests to name a conversation, which come between the others. Without one here
    /// they fail, and the conversation keeps its first question as the title.
    titles: Arc<Mutex<VecDeque<Value>>>,
    /// Answer requests for a stream with "400 Bad Request", as some servers do.
    refuse_streams: Arc<AtomicBool>,
}

/// A reply in pieces, a moment apart. The others arrive whole even if a stream was asked for.
pub fn stream(pieces: &[&str]) -> Value {
    json!({ "stream": pieces })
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

    /// How many replies are left.
    pub fn left(&self) -> usize {
        self.replies.lock().unwrap().len()
    }
}

async fn fake_model(script: Script) -> u16 {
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
                    loop {
                        let mut line = String::new();
                        if stream.read_line(&mut line).await.unwrap_or(0) == 0 {
                            return;
                        }
                        if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                            length = value.trim().parse().unwrap();
                        }
                        if line.trim().is_empty() {
                            break;
                        }
                    }
                    let mut body = vec![0; length];
                    stream.read_exact(&mut body).await.unwrap();
                    let request: Value = serde_json::from_slice(&body).unwrap();
                    let (status, reply) = if request["stream"] == true && script.refuse_streams.load(Ordering::Relaxed)
                    {
                        ("400 Bad Request", "streaming is not supported".to_string())
                    } else {
                        // Friday's own turns always offer tools; naming a conversation never does.
                        let replies = match request.get("tools") {
                            Some(_) => &script.replies,
                            None => &script.titles,
                        };
                        match replies.lock().unwrap().pop_front() {
                            Some(reply) if reply.get("stream").is_some() => ("stream", reply["stream"].to_string()),
                            Some(reply) => ("200 OK", reply.to_string()),
                            None => ("500 Error", "the script ran out".to_string()),
                        }
                    };
                    if status == "stream" {
                        let pieces: Vec<String> = serde_json::from_str(&reply).unwrap();
                        return send_stream(stream, &pieces).await;
                    }
                    let response = format!(
                        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{reply}",
                        reply.len()
                    );
                    stream.write_all(response.as_bytes()).await.unwrap();
                }
            });
        }
    });
    port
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
pub fn program(name: &str) -> PathBuf {
    // This test runs from somewhere under <target>/debug.
    let test = std::env::current_exe().unwrap();
    let debug = test
        .ancestors()
        .find(|dir| dir.file_name().is_some_and(|name| name == "debug"))
        .expect("tests run from a debug build");
    let mut build = Command::new(env!("CARGO"));
    // `cargo test` describes this crate in CARGO_* variables. Some build scripts run again when
    // those change, which would recompile the TLS stack on every test run.
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("CARGO_") && name != "CARGO_HOME" {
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

/// A data folder and config of its own, pointed at a fake model.
pub struct Scratch {
    pub dir: tempfile::TempDir,
    pub script: Script,
}

impl Scratch {
    pub async fn new() -> Self {
        let script = Script::default();
        let port = fake_model(script.clone()).await;
        let config = format!(
            "# my notes\ndefault_provider = \"fake\"\n\n[providers.fake]\nkind = \"openai_compatible\"\nbase_url = \"http://127.0.0.1:{port}/v1\"\nmodel = \"fake-1\" # the model\napi_key_env = \"FRIDAY_TEST_KEY\"\n"
        );
        Self::with_config(script, &config)
    }

    pub fn with_config(script: Script, config: &str) -> Self {
        // Unix socket paths are limited to about 100 characters; macOS's default temp dir is long.
        let dir = tempfile::Builder::new().prefix("friday").tempdir_in("/tmp").unwrap();
        std::fs::write(dir.path().join("friday.toml"), config).unwrap();
        Self { dir, script }
    }

    /// A program that sees only this scratch folder.
    pub fn command(&self, program: &Path) -> Command {
        let mut command = Command::new(program);
        command
            .env("FRIDAY_DATA_DIR", self.dir.path())
            .env("FRIDAY_CONFIG", self.dir.path().join("friday.toml"))
            // Set, so the keychain is never consulted.
            .env("FRIDAY_TEST_KEY", "not-a-real-key");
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
        let process = scratch
            .command(&program("fridayd"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let daemon = Self { process, scratch };
        for _ in 0..200 {
            if UnixStream::connect(daemon.socket()).await.is_ok() {
                return daemon;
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
