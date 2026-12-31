//! End-to-end tests of what devices can and can't do, over real HTTP and WebSockets
//! (docs/decisions/0042-paired-devices.md).
#![cfg(unix)]

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use friday_protocol::capabilities::Capability;
use friday_testkit::{Daemon, Scratch, text, tool};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{self, Message, WebSocket};

/// What a browser on the phone would send.
#[derive(Clone)]
struct Browser {
    port: u16,
    headers: BTreeMap<&'static str, String>,
}

struct Answer {
    status: u16,
    head: String,
    body: String,
}

impl Browser {
    fn new(port: u16) -> Self {
        let headers = BTreeMap::from([("Host", HOST.to_string()), ("Origin", format!("https://{HOST}"))]);
        Self { port, headers }
    }

    fn with(&self, header: &'static str, value: &str) -> Self {
        let mut other = self.clone();
        other.headers.insert(header, value.into());
        other
    }

    fn without(&self, header: &'static str) -> Self {
        let mut other = self.clone();
        other.headers.remove(header);
        other
    }

    fn send(&self, request: &str, body: &str) -> Answer {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let headers: String = self
            .headers
            .iter()
            .map(|(name, value)| format!("{name}: {value}\r\n"))
            .collect();
        let length = body.len();
        write!(
            stream,
            "{request} HTTP/1.1\r\n{headers}Content-Type: application/json\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}"
        )
        .unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        let (head, body) = answer.split_once("\r\n\r\n").expect("an HTTP answer");
        Answer {
            status: head.split(' ').nth(1).unwrap().parse().unwrap(),
            head: head.into(),
            body: body.into(),
        }
    }

    fn pair(&self, code: &str) -> Answer {
        self.send("POST /pair", &json!({ "code": code }).to_string())
    }

    fn session(&self) -> u16 {
        self.send("GET /session", "").status
    }

    /// Opens the WebSocket, or fails with the status of the refusal.
    fn open(&self) -> Result<Phone, u16> {
        let mut request = format!("ws://{HOST}/ws").into_client_request().unwrap();
        request.headers_mut().remove("Host");
        for (name, value) in &self.headers {
            request.headers_mut().insert(*name, value.parse().unwrap());
        }
        let stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        match tungstenite::client(request, stream) {
            Ok((socket, _)) => Ok(Phone { socket }),
            Err(tungstenite::HandshakeError::Failure(tungstenite::Error::Http(answer))) => {
                Err(answer.status().as_u16())
            }
            Err(err) => panic!("{err}"),
        }
    }
}

struct Phone {
    socket: WebSocket<TcpStream>,
}

impl Phone {
    fn send(&mut self, lane: u32, message: Value) {
        let frame = json!({ "lane": lane, "message": message }).to_string();
        self.socket.send(Message::text(frame)).unwrap();
    }

    /// The next message in a lane. Others are dropped.
    fn next(&mut self, lane: u32) -> Value {
        loop {
            if let Message::Text(text) = self.socket.read().unwrap() {
                let frame: Value = serde_json::from_str(&text).unwrap();
                if frame["lane"] == lane {
                    return frame["message"].clone();
                }
            }
        }
    }

    fn request(&mut self, lane: u32, message: Value) -> Value {
        self.send(lane, message);
        self.next(lane)
    }

    fn until(&mut self, lane: u32, wanted: &str) -> Value {
        loop {
            let message = self.next(lane);
            if message["type"] == wanted {
                return message;
            }
            if message["event"]["kind"] == wanted {
                return message["event"].clone();
            }
        }
    }

    /// Reads until the server hangs up. Returns the code it gave.
    fn until_closed(&mut self) -> Option<u16> {
        loop {
            match self.socket.read() {
                Ok(Message::Close(frame)) => return frame.map(|frame| frame.code.into()),
                Ok(_) => {}
                Err(tungstenite::Error::Io(err)) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    panic!("the connection stayed open")
                }
                Err(_) => return None,
            }
        }
    }
}

const HOST: &str = "mac.example.ts.net";

/// A daemon with its door open.
async fn open_door() -> (Daemon, Browser) {
    let port = free_port();
    let scratch = Scratch::new().await;
    scratch.configure(&format!(
        "[remote] # my phone\nenabled = true\nport = {port}\naddress = \"https://{HOST}\"\n"
    ));
    let daemon = Daemon::start_in(scratch).await;
    until_listening(port, true).await;
    (daemon, Browser::new(port))
}

fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

async fn until_listening(port: u16, wanted: bool) {
    let since = Instant::now();
    while TcpStream::connect(("127.0.0.1", port)).is_ok() != wanted {
        assert!(since.elapsed() < Duration::from_secs(10), "listening isn't {wanted}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Pairs a device, and returns its browser with the cookie.
async fn paired(daemon: &Daemon, browser: &Browser, name: &str) -> Browser {
    let invited = daemon
        .connect()
        .await
        .request(json!({"type": "pair_device", "name": name}))
        .await;
    let answer = browser.pair(invited["pairing"]["code"].as_str().unwrap());
    assert_eq!(answer.status, 200, "{}", answer.body);
    let cookie = answer
        .head
        .lines()
        .find_map(|line| line.strip_prefix("set-cookie: "))
        .unwrap();
    let (value, rules) = cookie.split_once("; ").unwrap();
    assert_eq!(rules, "Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=34560000");
    browser.with("Cookie", value)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_door_is_closed_until_it_is_opened_and_closes_again() {
    let daemon = Daemon::start().await;
    let mut client = daemon.connect().await;
    let port = free_port();
    let refused = client
        .request(json!({"type": "set_remote", "enabled": true, "port": port}))
        .await;
    assert!(refused["message"].as_str().unwrap().contains("address"), "{refused}");
    let invited = client.request(json!({"type": "pair_device", "name": "iPhone"})).await;
    assert_eq!(invited["type"], "error", "{invited}");

    let on = json!({"type": "set_remote", "enabled": true, "port": port, "address": HOST});
    assert_eq!(client.request(on).await["remote"]["address"], format!("https://{HOST}"));
    until_listening(port, true).await;
    let browser = paired(&daemon, &Browser::new(port), "iPhone").await;
    let mut phone = browser.open().ok().unwrap();
    assert_eq!(phone.request(1, json!({"type": "status"}))["type"], "status");
    let status = client.request(json!({"type": "status"})).await;
    assert_eq!(status["remote"]["is_listening"], true);
    assert_eq!(status["remote"]["devices"][0]["name"], "iPhone");
    assert_eq!(status["remote"]["devices"][0]["is_connected"], true);

    client.request(json!({"type": "set_remote", "enabled": false})).await;
    phone.until_closed();
    until_listening(port, false).await;
    let status = client.request(json!({"type": "status"})).await;
    assert_eq!(status["remote"]["is_listening"], false);
    assert_eq!(
        status["remote"]["devices"].as_array().unwrap().len(),
        1,
        "it's still paired"
    );

    // A port that's taken is said, not hidden.
    let _taken = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    client.request(json!({"type": "set_remote", "enabled": true})).await;
    for _ in 0..100 {
        let status = client.request(json!({"type": "status"})).await;
        if status["remote"]["problem"].is_string() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("no problem was reported");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_paired_device_at_the_right_address_gets_in() {
    let (daemon, browser) = open_door().await;
    assert_eq!(browser.session(), 401);
    assert_eq!(browser.open().err(), Some(401), "no token");
    let wrong = browser.with("Cookie", &format!("__Host-friday={}", "0".repeat(64)));
    assert_eq!(wrong.session(), 401);
    assert_eq!(wrong.open().err(), Some(401), "a wrong token");

    let phone = paired(&daemon, &browser, "iPhone").await;
    assert_eq!(phone.session(), 200);
    assert!(phone.open().is_ok());
    let twin = phone.with("Cookie", &phone.headers["Cookie"].replace("__Host-friday", "friday"));
    assert_eq!(twin.open().err(), Some(401), "another cookie");

    for origin in [
        "https://evil.example",
        "http://mac.example.ts.net",
        "null",
        "https://mac.example.ts.net.evil.example",
    ] {
        let foreign = phone.with("Origin", origin);
        assert_eq!(foreign.open().err(), Some(403), "{origin}");
        assert_eq!(foreign.session(), 403, "{origin}");
        assert_eq!(foreign.pair("ABCDEFGH").status, 403, "{origin}");
    }
    assert_eq!(
        phone.without("Origin").open().err(),
        Some(403),
        "it doesn't say which page it is"
    );
    assert_eq!(phone.without("Origin").pair("ABCDEFGH").status, 403);
    assert_eq!(phone.without("Origin").session(), 200, "browsers leave it out here");
    for host in ["evil.example", "127.0.0.1", "localhost", "mac.example.ts.net:443"] {
        assert_eq!(phone.with("Host", host).open().err(), Some(421), "{host}");
        assert_eq!(phone.with("Host", host).session(), 421, "{host}");
    }
    let public = phone.with("Tailscale-Funnel-Request", "?1");
    assert_eq!(public.open().err(), Some(403), "from the public internet");
    // Who Tailscale says it is doesn't matter.
    assert_eq!(browser.with("Tailscale-User-Login", "owner@example.com").session(), 401);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_page_is_for_everyone_and_may_do_little() {
    let (_daemon, browser) = open_door().await;
    let page = browser.without("Origin").send("GET /", "");
    // Whether the app was built is up to who builds this; the rules are the same.
    assert!(matches!(page.status, 200 | 404), "{}", page.head);
    if page.status == 200 {
        let policy = page
            .head
            .lines()
            .find_map(|line| line.strip_prefix("content-security-policy: "))
            .unwrap();
        assert!(policy.starts_with("default-src 'none'; script-src 'self';"), "{policy}");
        assert!(
            policy.contains(&format!("connect-src 'self' wss://{HOST};")),
            "{policy}"
        );
        assert!(!policy.contains("unsafe"), "{policy}");
    } else {
        assert!(page.body.contains("Node.js"), "{}", page.body);
    }
    for path in ["/../Cargo.toml", "/assets/", "/friday.toml", "/%2e%2e/friday.db"] {
        assert_eq!(browser.send(&format!("GET {path}"), "").status, 404, "{path}");
    }
    assert_eq!(browser.send("POST /", "").status, 405);
    assert_eq!(browser.with("Host", "evil.example").send("GET /", "").status, 421);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_code_works_once_and_stands_five_mistakes() {
    let (daemon, browser) = open_door().await;
    let mut client = daemon.connect().await;
    assert_eq!(
        browser.pair("ABCDEFGH").body,
        r#"{"problem":"over"}"#,
        "nobody was invited"
    );
    let invite = json!({"type": "pair_device", "name": "iPhone"});
    let invited = client.request(invite.clone()).await["pairing"].clone();
    let code = invited["code"].as_str().unwrap().to_string();
    assert_eq!(invited["address"], format!("https://{HOST}"));
    assert_eq!(
        invited["qr"].as_array().unwrap().len(),
        invited["qr"][0].as_str().unwrap().len()
    );
    for _ in 0..4 {
        assert_eq!(browser.pair("22222222").body, r#"{"problem":"wrong"}"#);
    }
    assert_eq!(browser.pair("22222222").body, r#"{"problem":"over"}"#);
    assert_eq!(browser.pair(&code).status, 403, "it's too late for the right one");

    let invited = client.request(invite.clone()).await["pairing"].clone();
    client.request(json!({"type": "cancel_pairing"})).await;
    assert_eq!(
        browser.pair(invited["code"].as_str().unwrap()).status,
        403,
        "taken back"
    );

    let phone = paired(&daemon, &browser, "iPhone").await;
    assert_eq!(browser.pair(&code).status, 403);
    let again = client.request(invite).await;
    assert!(
        again["message"].as_str().unwrap().contains("already a device"),
        "{again}"
    );
    assert_eq!(browser.send("POST /pair", &"x".repeat(5000)).status, 400);

    // Neither the codes nor the token are anywhere on the disk.
    let token = phone.headers["Cookie"].split_once('=').unwrap().1.to_string();
    phone.open().ok().unwrap().request(1, json!({"type": "status"}));
    let log = daemon.log();
    for secret in [&token, &code, &code.replace('-', "")] {
        assert!(!log.contains(secret.as_str()), "it's in the log");
        for file in ["friday.db", "friday.db-wal", "friday.toml"] {
            let bytes = std::fs::read(daemon.scratch.dir.path().join(file)).unwrap();
            assert!(
                !bytes.windows(secret.len()).any(|part| part == secret.as_bytes()),
                "it's in {file}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_device_is_out_at_once_and_another_stays() {
    let (mut daemon, browser) = open_door().await;
    let (lost, kept) = (
        paired(&daemon, &browser, "Lost iPhone").await,
        paired(&daemon, &browser, "iPad").await,
    );
    let (mut lost_phone, mut kept_phone) = (lost.open().ok().unwrap(), kept.open().ok().unwrap());
    for phone in [&mut lost_phone, &mut kept_phone] {
        assert_eq!(phone.request(1, json!({"type": "subscribe"}))["type"], "ok");
    }
    let mut client = daemon.connect().await;
    let left = client
        .request(json!({"type": "revoke_device", "device": "lost iphone"}))
        .await;
    assert_eq!(left["remote"]["devices"].as_array().unwrap().len(), 1);
    assert_eq!(lost_phone.until_closed(), Some(4001));
    assert_eq!(lost.session(), 401);
    assert_eq!(lost.open().err(), Some(401));

    client.request(json!({"type": "save_task", "title": "Read"})).await;
    assert_eq!(kept_phone.until(1, "work_updated")["title"], "Read");
    // Also after a restart.
    daemon.restart().await;
    until_listening(browser.port, true).await;
    assert_eq!(lost.session(), 401);
    assert_eq!(kept.session(), 200);
}

/// A message with whatever any of them needs.
fn example(kind: &str) -> Value {
    if ["update_settings", "set_backups", "set_remote"].contains(&kind) {
        return json!({ "type": kind });
    }
    json!({
        "type": kind, "name": "google", "calendars": [], "on": true, "device": "iPhone",
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn what_belongs_on_the_computer_is_refused() {
    let refused = BTreeSet::from([
        "update_settings",
        "init_config",
        "reload_credentials",
        "connect_integration",
        "preview_disconnect",
        "disconnect_integration",
        "choose_calendars",
        "set_plan_calendar",
        "get_backups",
        "set_backups",
        "make_backup",
        "apply_restore",
        "list_devices",
        "pair_device",
        "cancel_pairing",
        "revoke_device",
        "set_remote",
    ]);
    let allowed = BTreeSet::from([
        "chat",
        "cancel_turn",
        "list_conversations",
        "get_conversation",
        "rename_conversation",
        "archive_conversation",
        "delete_conversation",
        "list_approvals",
        "answer_approval",
        "list_work",
        "save_goal",
        "save_task",
        "place_task",
        "sort_tasks",
        "suggest_milestones",
        "suggest_searches",
        "find_material",
        "drop_material",
        "list_schedule",
        "set_event_busy",
        "get_plan",
        "make_plan",
        "prepare",
        "edit_suggestion",
        "edit_plan",
        "approve_plan",
        "decline_plan",
        "undo_plan",
        "set_block",
        "move_block",
        "list_leftovers",
        "delete_leftover",
        "answer_leftover",
        "list_audit",
        "get_settings",
        "list_integrations",
        "refresh_integration",
        "subscribe",
        "status",
    ]);
    let all: BTreeSet<_> = Capability::ALL
        .iter()
        .flat_map(|capability| capability.messages())
        .copied()
        .collect();
    let decided: BTreeSet<_> = refused.union(&allowed).copied().collect();
    assert_eq!(all, decided, "say here whether a device may send it");

    let (daemon, browser) = open_door().await;
    let config = std::fs::read_to_string(daemon.scratch.dir.path().join("friday.toml")).unwrap();
    let mut phone = paired(&daemon, &browser, "iPhone").await.open().ok().unwrap();
    for kind in refused {
        let reply = phone.request(1, example(kind));
        assert_eq!(reply["type"], "error", "{kind}");
        assert!(
            reply["message"]
                .as_str()
                .unwrap()
                .contains("only be done on the computer"),
            "{kind}: {reply}"
        );
    }
    assert_eq!(
        std::fs::read_to_string(daemon.scratch.dir.path().join("friday.toml")).unwrap(),
        config
    );

    // What it may ask doesn't tell it about the rest either.
    let status = phone.request(1, json!({"type": "status"}));
    assert_eq!(status["type"], "status");
    assert!(
        status.get("remote").is_none() && status.get("backup").is_none(),
        "{status}"
    );
    phone.request(2, json!({"type": "subscribe"}));
    let mut client = daemon.connect().await;
    client.request(json!({"type": "pair_device", "name": "iPad"})).await;
    client.request(json!({"type": "make_backup"})).await;
    client.request(json!({"type": "set_backups", "keep": 3})).await;
    client.request(json!({"type": "save_task", "title": "Read"})).await;
    loop {
        let event = phone.next(2)["event"].clone();
        assert!(event["kind"] != "devices_updated" && event["kind"] != "backups_updated");
        if event["kind"] == "work_updated" {
            break;
        }
    }
    // During a turn too.
    daemon
        .script
        .push([tool("save_note", json!({"text": "Buy milk"})), text("Done.")]);
    phone.send(3, json!({"type": "chat", "text": "Note: buy milk"}));
    phone.until(3, "confirm_request");
    let reply = phone.request(3, json!({"type": "revoke_device", "device": "iPad"}));
    assert_eq!(reply["type"], "rejected");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_signs_with_its_own_name_whatever_it_says() {
    let (daemon, browser) = open_door().await;
    let mut phone = paired(&daemon, &browser, "iPhone").await.open().ok().unwrap();
    daemon
        .script
        .push([tool("save_note", json!({"text": "Buy milk"})), text("Done.")]);
    phone.send(1, json!({"type": "chat", "text": "Note: buy milk", "source": "cli"}));
    let approval = phone.until(1, "confirm_request")["approval"].clone();
    // From another lane, as when a notification was tapped.
    let answer = json!({"type": "answer_approval", "approval": approval, "approve": true, "source": "app"});
    assert_eq!(phone.request(2, answer)["type"], "ok");
    let conversation = {
        assert_eq!(phone.until(1, "done")["text"], "Done.");
        phone.request(2, json!({"type": "list_conversations"}))["items"][0].clone()
    };
    assert_eq!(conversation["source"], "iPhone");
    let mut client = daemon.connect().await;
    let audit = client.request(json!({"type": "list_audit"})).await["items"][0].clone();
    assert_eq!((&audit["tool"], &audit["outcome"]), (&json!("save_note"), &json!("ok")));
    assert_eq!(
        (&audit["source"], &audit["answered_by"]),
        (&json!("iPhone"), &json!("iPhone"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_survives_a_lost_connection_and_isnt_started_twice() {
    let (daemon, browser) = open_door().await;
    let browser = paired(&daemon, &browser, "iPhone").await;
    let mut phone = browser.open().ok().unwrap();
    daemon
        .script
        .push([tool("save_note", json!({"text": "Buy milk"})), text("Done.")]);
    let chat = json!({"type": "chat", "text": "Note: buy milk", "key": "k1"});
    phone.send(1, chat.clone());
    let conversation = phone.until(1, "turn_started")["conversation"].clone();
    phone.until(1, "confirm_request");
    // No goodbye, as when iOS suspends the app.
    phone.socket.get_ref().shutdown(std::net::Shutdown::Both).unwrap();

    let mut phone = browser.open().ok().unwrap();
    let again = phone.request(1, chat);
    assert_eq!(again, json!({"type": "already_started", "conversation": conversation}));
    let waiting = phone.request(1, json!({"type": "list_approvals"}));
    assert_eq!(waiting["items"].as_array().unwrap().len(), 1);
    phone.request(2, json!({"type": "subscribe"}));
    let approval = waiting["items"][0]["id"].clone();
    phone.request(
        1,
        json!({"type": "answer_approval", "approval": approval, "approve": true}),
    );
    assert_eq!(phone.until(2, "turn_finished")["ok"], true);
    let shown = phone.request(1, json!({"type": "get_conversation", "conversation": conversation}));
    assert_eq!(shown["transcript"].as_array().unwrap().len(), 4, "{shown}");
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_can_ask_for_too_much() {
    let (daemon, browser) = open_door().await;
    let browser = paired(&daemon, &browser, "iPhone").await;
    let mut phones: Vec<_> = (0..4).map(|_| browser.open().ok().unwrap()).collect();
    assert_eq!(browser.open().err(), Some(429), "too many connections");
    let mut phone = phones.remove(0);
    let reply = phone.request(1, json!({"type": "make_coffee"}));
    assert_eq!(reply["type"], "error", "what isn't a message gets an answer");
    for lane in 1..=33 {
        // It may hang up before the last ones are sent.
        let frame = json!({ "lane": lane, "message": {"type": "list_approvals"} }).to_string();
        let _ = phone.socket.send(Message::text(frame));
    }
    assert_eq!(phone.until_closed(), Some(4003), "too many lanes");
    let mut phone = phones.remove(0);
    let _ = phone.socket.send(Message::text("x".repeat(300 * 1024)));
    phone.until_closed();
    let mut phone = phones.remove(0);
    phone.socket.send(Message::text("{}")).unwrap();
    assert_eq!(phone.until_closed(), Some(4003), "not a frame");
    // They're counted out again.
    let since = Instant::now();
    while browser.open().is_err() {
        assert!(since.elapsed() < Duration::from_secs(5));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
