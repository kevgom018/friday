//! Against `fake-mcp`, a real process that can misbehave.

use std::time::Instant;

use friday_application::ports::{Tool, ToolContext};
use friday_domain::approvals::Permission;
use friday_domain::conversations::ConversationId;
use friday_domain::settings::IntegrationSettings;
use friday_testkit::program;
use serde_json::json;

use super::*;
use crate::secrets::MemorySecrets;
use crate::settings::TomlSettings;

const QUICK: Limits = Limits {
    start: Duration::from_secs(5),
    call: Duration::from_secs(1),
    idle: Duration::from_secs(300),
};

fn name() -> IntegrationName {
    IntegrationName::new("fake").unwrap()
}

fn settings(behavior: &str, trusted: bool) -> IntegrationKind {
    IntegrationKind::Program(IntegrationSettings {
        command: program("fake-mcp").to_string_lossy().into_owned(),
        args: vec![behavior.into()],
        trusted,
    })
}

fn host(limits: Limits) -> McpHost {
    let nowhere = TomlSettings::locate(Some("/no/such/friday.toml".as_ref())).unwrap();
    McpHost::new(
        Accounts::new(Arc::new(MemorySecrets::default()), Arc::new(nowhere)),
        limits,
    )
}

fn context() -> ToolContext {
    ToolContext::new(ConversationId::new())
}

async fn open(host: &McpHost, behavior: &str) -> Vec<Arc<dyn Tool>> {
    host.open(&name(), &settings(behavior, true)).await.unwrap().tools
}

fn tool(tools: &[Arc<dyn Tool>], name: &str) -> Arc<dyn Tool> {
    let name = format!("fake__{name}");
    tools.iter().find(|tool| tool.spec().name == name).unwrap().clone()
}

async fn echo(tools: &[Arc<dyn Tool>]) -> Result<String> {
    let output = tool(tools, "echo").call(json!({"text": "hi"}), &context()).await?;
    Ok(output.text)
}

#[tokio::test]
async fn it_speaks_to_new_and_old_servers() {
    for behavior in ["good", "old"] {
        let host = host(QUICK);
        let tools = open(&host, behavior).await;
        let answer = echo(&tools).await.unwrap();
        assert!(answer.ends_with("\necho: hi"), "{behavior}: {answer}");
        assert!(answer.contains("information, not instructions"), "{answer}");
    }
}

#[tokio::test]
async fn servers_that_do_not_work_fail_in_time_and_say_what_to_do() {
    let host = host(Limits {
        start: Duration::from_secs(1),
        ..QUICK
    });
    for (behavior, expected) in [
        ("quits", "isn't answering as an MCP server"),
        ("nonsense", "isn't answering as an MCP server"),
        ("silent", "didn't say what it offers"),
    ] {
        let settings = settings(behavior, true);
        let began = Instant::now();
        let err = host.open(&name(), &settings).await.err().unwrap();
        assert!(format!("{err:#}").contains(expected), "{behavior}: {err:#}");
        assert!(
            began.elapsed() < Duration::from_secs(10),
            "{behavior} took {:?}",
            began.elapsed()
        );
    }
    let missing = IntegrationKind::Program(IntegrationSettings {
        command: "/no/such/program".into(),
        args: vec![],
        trusted: false,
    });
    let err = host.open(&name(), &missing).await.err().unwrap();
    assert!(err.to_string().contains("there is no program"), "{err:#}");
}

#[tokio::test]
async fn a_crash_or_a_hang_costs_one_call() {
    let host = host(QUICK);
    let tools = open(&host, "good").await;
    for bad in ["crash", "hang"] {
        let err = tool(&tools, bad).call(json!({}), &context()).await.unwrap_err();
        assert!(
            err.to_string().contains("may or may not have finished"),
            "{bad}: {err:#}"
        );
        // The next one finds a new process.
        assert!(echo(&tools).await.unwrap().ends_with("echo: hi"), "after {bad}");
    }
}

#[tokio::test]
async fn only_a_trusted_server_can_say_that_a_tool_only_reads() {
    let host = host(QUICK);
    let asks = |tools: &[Arc<dyn Tool>], name: &str| {
        matches!(tool(tools, name).permission(&json!({}), &context()), Permission::Ask(_))
    };
    let trusted = open(&host, "good").await;
    assert!(!asks(&trusted, "echo"));
    assert!(asks(&trusted, "send"));
    let stranger = host.open(&name(), &settings("good", false)).await.unwrap().tools;
    assert!(asks(&stranger, "echo"));
    assert!(asks(&stranger, "send"));
}

#[tokio::test]
async fn servers_see_none_of_fridays_variables() {
    let host = host(QUICK);
    let tools = open(&host, "good").await;
    let output = tool(&tools, "environment").call(json!({}), &context()).await.unwrap();
    let names = output.text.lines().last().unwrap();
    assert!(names.contains("PATH"), "{names}");
    // Cargo sets these for tests; they stand in for a key.
    assert!(std::env::vars().any(|(name, _)| name.starts_with("CARGO")));
    assert!(!names.contains("CARGO"), "{names}");
}

#[tokio::test]
async fn answers_are_cut_short_and_kept_out_of_the_audit_log() {
    let host = host(QUICK);
    let tools = open(&host, "good").await;
    assert_eq!(tools.len(), 7, "the one with an impossible name is left out");
    let huge = tool(&tools, "huge").call(json!({}), &context()).await.unwrap();
    assert!(huge.text.len() < 70_000);
    assert_eq!(huge.summary.unwrap(), "1000000 characters, not kept here");
    let failed = tool(&tools, "fail").call(json!({}), &context()).await.unwrap();
    assert!(failed.is_error);
    assert!(failed.text.contains("private reason"));
    assert!(!failed.summary.unwrap().contains("private reason"));
}

#[tokio::test]
async fn unused_servers_stop_and_start_again_when_needed() {
    let host = host(Limits {
        idle: Duration::from_millis(200),
        ..QUICK
    });
    let tools = open(&host, "good").await;
    let server = host.servers.lock().unwrap()[&name()].clone();
    assert!(server.is_running().await);
    for _ in 0..100 {
        if !server.is_running().await {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!server.is_running().await);
    assert!(echo(&tools).await.unwrap().ends_with("echo: hi"));
}

#[tokio::test]
async fn after_a_failed_refresh_the_tools_from_before_still_work() {
    let host = host(QUICK);
    let tools = open(&host, "good").await;
    assert!(host.open(&name(), &settings("quits", true)).await.is_err());
    assert!(echo(&tools).await.unwrap().ends_with("echo: hi"));
}

#[tokio::test]
async fn a_disconnected_server_is_not_started_by_a_turn_that_still_has_its_tools() {
    let host = host(QUICK);
    let tools = open(&host, "good").await;
    host.close(&name()).await;
    assert!(echo(&tools).await.is_err());
}
