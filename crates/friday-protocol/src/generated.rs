//! Keeps what's generated from this crate up to date: the app's TypeScript types and the
//! parity table in docs/features.md. The test fails when either is stale; to write them:
//!
//! ```sh
//! FRIDAY_GENERATE=1 cargo test -p friday-protocol generated
//! ```

use std::path::PathBuf;

use ts_rs::{Config, TS};

use crate::capabilities::{Capability, Client, EXEMPTIONS};
use crate::*;

fn repository(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(path)
}

fn typescript() -> String {
    // JavaScript's own numbers hold every id and count here exactly.
    let config = Config::new().with_large_int("number");
    let mut file = String::from(
        "// Generated from crates/friday-protocol. Don't edit; run:\n\
         // FRIDAY_GENERATE=1 cargo test -p friday-protocol generated\n\n",
    );
    file += &format!("export const PROTOCOL_VERSION = {PROTOCOL_VERSION};\n\n");
    file += "export type JsonValue = null | boolean | number | string | JsonValue[] | { [key: string]: JsonValue };\n";
    macro_rules! declare {
        ($($name:ident),+ $(,)?) => { $(file += &format!("\nexport {}\n", <$name as TS>::decl(&config));)+ };
    }
    declare!(
        ActiveTurn,
        Approval,
        AssistantState,
        AuditEntry,
        AuditOutcome,
        Backup,
        BackupChanges,
        BackupStatus,
        Backups,
        Block,
        BlockStatus,
        CalendarEvent,
        Cloud,
        CloudCompared,
        CloudCount,
        CloudFound,
        CloudRoom,
        CloudState,
        CloudStatus,
        CloudSummary,
        CloudUnsent,
        CloudWhy,
        ConversationSummary,
        Device,
        EventStatus,
        Goal,
        GoalChanges,
        GoalStatus,
        ImportedDetails,
        Integration,
        IntegrationState,
        KeySource,
        Material,
        MaterialKind,
        Milestone,
        Pairing,
        Plan,
        Suggestion,
        PlanChange,
        PlanCalendar,
        AccountCalendar,
        ChosenMailAccount,
        MailAccount,
        Leftover,
        LeftoverReason,
        Question,
        QuestionOption,
        PlanLimits,
        PlanReview,
        PlannedLater,
        PlannerChanges,
        PlannerSettings,
        Proposal,
        ProviderInfo,
        KeyUse,
        KeyInfo,
        Remote,
        RemoteChanges,
        Routine,
        RoutineKind,
        Settings,
        SettingsChanges,
        Shortage,
        Task,
        TaskChanges,
        TaskStatus,
        TimeRange,
        TranscriptItem,
        UsedUpModel,
        WorkItem,
        ClientMessage,
        Event,
        DaemonMessage,
    );
    file += "\n/** Everything the user can do (docs/decisions/0017). `parity.test.tsx` needs an entry for each. */\n";
    file += "export const CAPABILITIES = {\n";
    for capability in Capability::ALL {
        let messages: Vec<_> = capability.messages().iter().map(|kind| format!("{kind:?}")).collect();
        file += &format!("  {}: [{}],\n", capability.id(), messages.join(", "));
    }
    file += "} as const satisfies Record<string, readonly ClientMessage[\"type\"][]>;\n";
    file
}

fn table() -> String {
    let mut table = String::from("| You can | CLI | App | Messages |\n| --- | --- | --- | --- |\n");
    for capability in Capability::ALL {
        let commands: Vec<_> = capability.cli().iter().map(|line| format!("`friday {line}`")).collect();
        let messages: Vec<_> = capability.messages().iter().map(|kind| format!("`{kind}`")).collect();
        table += &format!(
            "| {} | {} | {} | {} |\n",
            capability.title(),
            commands.join("<br>"),
            capability.app(),
            if messages.is_empty() {
                "—".into()
            } else {
                messages.join(", ")
            },
        );
    }
    table += "\nOnly in one client, on purpose:\n\n| Client | What | Why |\n| --- | --- | --- |\n";
    for exemption in EXEMPTIONS {
        let client = match exemption.only_in {
            Client::Cli => "CLI",
            Client::App => "App",
            Client::Phone => "Phone",
        };
        table += &format!("| {client} | {} | {} |\n", exemption.what, exemption.reason);
    }
    table
}

fn check(path: &str, expected: &str) {
    let file = repository(path);
    // Git on Windows may turn line ends into CRLF.
    let current = std::fs::read_to_string(&file).unwrap_or_default().replace("\r\n", "\n");
    if current == expected {
        return;
    }
    assert!(
        std::env::var_os("FRIDAY_GENERATE").is_some(),
        "{path} is out of date; run: FRIDAY_GENERATE=1 cargo test -p friday-protocol generated"
    );
    std::fs::write(file, expected).unwrap();
}

#[test]
fn the_apps_types_are_generated_from_these() {
    check("apps/desktop/src/protocol.ts", &typescript());
}

#[test]
fn the_parity_table_is_generated_from_the_capabilities() {
    const START: &str = "<!-- parity table: generated -->\n";
    const END: &str = "<!-- end of parity table -->";
    let features = std::fs::read_to_string(repository("docs/features.md"))
        .unwrap()
        .replace("\r\n", "\n");
    let (before, rest) = features.split_once(START).expect("features.md has the marker");
    let (_, after) = rest.split_once(END).expect("features.md has the end marker");
    check(
        "docs/features.md",
        &format!("{before}{START}\n{}\n{END}{after}", table()),
    );
}
