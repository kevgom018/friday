//! What counts as "can't be reached", with real connections
//! (docs/decisions/0049-a-local-model-without-internet.md).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use friday_application::ports::{ChatRequest, KeySource, Provider, SecretStore, ToolSpec};
use friday_domain::messages::{ContentBlock, Message, text_of};
use friday_domain::models::NotReached;
use friday_domain::settings::ProviderSettings;
use friday_infrastructure::llm::{build_local, build_provider};
use friday_infrastructure::secrets::MemorySecrets;
use friday_testkit::{Line, Script, fake_services, stream, text, used_up};
use serde_json::json;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;

fn at(server: &str) -> ProviderSettings {
    ProviderSettings::OpenaiCompatible {
        base_url: format!("http://{server}/v1"),
        model: "model-1".into(),
        fallback_models: Vec::new(),
        api_key_env: None,
        reasoning_effort: None,
    }
}

fn usual(server: &str) -> Arc<dyn Provider> {
    build_provider("usual", &at(server), &MemorySecrets::default()).unwrap()
}

fn local(server: &str) -> Arc<dyn Provider> {
    build_local("local", &at(server), &MemorySecrets::default()).unwrap()
}

fn question() -> Vec<Message> {
    vec![Message::user(vec![ContentBlock::Text { text: "Hi".into() }])]
}

fn asking<'a>(messages: &'a [Message], tools: &'a [ToolSpec]) -> ChatRequest<'a> {
    ChatRequest {
        system: "",
        messages,
        tools,
        max_tokens: 10,
        on_stand_in: None,
    }
}

fn a_tool() -> Vec<ToolSpec> {
    vec![ToolSpec {
        name: "list_tasks".into(),
        description: String::new(),
        input_schema: json!({"type": "object"}),
    }]
}

/// An address where nobody listens: the port was free a moment ago.
async fn nobody() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    listener.local_addr().unwrap().to_string()
}

#[tokio::test]
async fn a_closed_door_and_a_silent_one_are_not_reached() {
    // The second address is reserved for documentation, so nothing ever answers there.
    for server in [nobody().await, "192.0.2.1:9".into()] {
        let began = Instant::now();
        let failed = usual(&server).chat(asking(&question(), &[])).await.unwrap_err();
        assert!(failed.is::<NotReached>(), "{failed:#}");
        assert!(format!("{failed:#}").contains("could not reach"), "{failed:#}");
        assert!(began.elapsed() < Duration::from_secs(9), "{:?}", began.elapsed());
    }
}

#[tokio::test]
async fn an_answer_that_says_no_is_still_an_answer() {
    let script = Script::default();
    let port = fake_services(script.clone()).await;
    script.push([used_up()]);
    // The second time the script has run out, which is a 403, like a wrong key.
    for _ in 0..2 {
        let (question, tools) = (question(), a_tool());
        let model = usual(&format!("127.0.0.1:{port}"));
        let failed = model.chat(asking(&question, &tools)).await.unwrap_err();
        assert!(!failed.is::<NotReached>(), "{failed:#}");
    }
}

#[tokio::test]
async fn a_line_that_is_cut_halfway_is_noticed() {
    let script = Script::default();
    let line = Line::to(fake_services(script.clone()).await).await;
    script.push([stream(&["It's ", "due ", "on ", "Monday"])]);
    let (question, tools, pieces) = (question(), a_tool(), AtomicUsize::new(0));
    let hear = |_: &str| {
        pieces.fetch_add(1, Ordering::SeqCst);
        line.cut(true);
    };
    let model = usual(&format!("127.0.0.1:{}", line.port));
    let failed = model
        .chat_streaming(asking(&question, &tools), &hear)
        .await
        .unwrap_err();
    assert!(failed.is::<NotReached>(), "{failed:#}");
    assert!(pieces.load(Ordering::SeqCst) < 4);
}

#[tokio::test]
async fn a_model_of_ollamas_cloud_gets_nothing() {
    let script = Script::default();
    let model = local(&format!("127.0.0.1:{}", fake_services(script.clone()).await));
    for about in [
        json!({"remote_host": "https://ollama.com:443", "capabilities": ["tools"]}),
        json!({"remote_model": "gemma4:31b", "capabilities": ["tools"]}),
    ] {
        script.show(about);
        let failed = model.chat(asking(&question(), &a_tool())).await.unwrap_err();
        assert!(failed.to_string().contains("Ollama's cloud"), "{failed:#}");
    }
    assert!(script.asked().is_empty());
}

#[tokio::test]
async fn a_model_without_tools_says_so_and_others_answer() {
    let script = Script::default();
    let server = format!("127.0.0.1:{}", fake_services(script.clone()).await);
    let model = local(&server);
    script.show(json!({"capabilities": ["completion"]}));
    let failed = model.chat(asking(&question(), &a_tool())).await.unwrap_err();
    assert!(failed.to_string().contains("can't use tools"), "{failed:#}");
    script.push_title("Zebras");
    // Naming a chat needs none.
    model.chat(asking(&question(), &[])).await.unwrap();

    script.show(json!({"capabilities": ["completion", "tools"]}));
    script.push([text("Hello")]);
    let said = model.chat(asking(&question(), &a_tool())).await.unwrap();
    assert_eq!(text_of(&said.content), "Hello");

    // Another program than Ollama doesn't know the question.
    let script = Script::default();
    script.push([text("Hello too")]);
    let model = local(&format!("127.0.0.1:{}", fake_services(script).await));
    let said = model.chat(asking(&question(), &a_tool())).await.unwrap();
    assert_eq!(text_of(&said.content), "Hello too");

    let failed = local(&nobody().await).chat(asking(&question(), &[])).await.unwrap_err();
    assert!(failed.is::<NotReached>(), "{failed:#}");
}

#[test]
fn a_local_server_can_have_a_key_too() {
    let secrets = MemorySecrets::default();
    secrets.set("local", "not-a-real-key").unwrap();
    let model = build_local("local", &at("127.0.0.1:9"), &secrets).unwrap();
    assert!(model.key_source() == KeySource::Keychain);
}

/// Something else on the local port can't pass the conversation on to another computer.
#[tokio::test]
async fn the_local_model_cant_send_friday_elsewhere() {
    let script = Script::default();
    let elsewhere = fake_services(script.clone()).await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = listener.local_addr().unwrap().to_string();
    tokio::spawn(async move {
        while let Ok((mut client, _)) = listener.accept().await {
            let answer = format!(
                "HTTP/1.1 307 Temporary Redirect\r\nlocation: http://127.0.0.1:{elsewhere}/v1/chat/completions\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
            );
            let _ = client.write_all(answer.as_bytes()).await;
        }
    });
    assert!(local(&server).chat(asking(&question(), &a_tool())).await.is_err());
    assert!(script.asked().is_empty());
}
