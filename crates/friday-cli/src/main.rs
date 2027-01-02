//! `friday`: talk to Friday from a terminal.
//!
//! It connects to `fridayd` when the daemon is running. Otherwise it runs Friday in this
//! process, which is handy while developing. Everything the desktop app can do, this can do
//! too (docs/decisions/0017-cli-and-app-parity.md).

mod approvals;
mod args;
mod backups;
mod chat;
mod cloud;
mod conversations;
mod daemon;
mod devices;
mod integrations;
mod leftovers;
mod link;
#[cfg(all(test, unix))]
mod parity;
mod plan;
mod records;
mod render;
mod settings;

use anyhow::Result;
use clap::Parser;
use friday_infrastructure::paths;
use friday_protocol::ClientMessage;

use args::{Cli, Command, DaemonCommand, ScheduleCommand};
use link::Place;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(std::env::var("RUST_LOG").unwrap_or_else(|_| "warn".into()))
        .with_writer(std::io::stderr)
        .init();
    let code = match run(Cli::parse()).await {
        Ok(()) => 0,
        Err(err) => {
            eprintln!("Error: {err:?}");
            1
        }
    };
    // Not a plain return: Tokio reads stdin on a thread that can't be interrupted, and would
    // wait for one more line after "Allow?" was answered from the app.
    std::process::exit(code);
}

async fn run(cli: Cli) -> Result<()> {
    let place = Place {
        socket_given: cli.socket.is_some(),
        socket: match cli.socket {
            Some(socket) => socket,
            None => paths::socket_path()?,
        },
        config: cli.config,
    };
    let place = &place;
    match cli.command.unwrap_or(Command::Chat(Default::default())) {
        Command::Chat(args) => chat::chat(place, args).await,
        Command::Ask { question, local } => chat::ask(place, &question.join(" "), local).await,
        Command::Stop { conversation } => conversations::stop(place, conversation).await,
        Command::Retry { conversation } => chat::retry(place, conversation).await,
        Command::History { search, limit, all } => conversations::history(place, search, limit, all).await,
        Command::Show { conversation } => conversations::show(place, conversation).await,
        Command::Rename { conversation, title } => conversations::rename(place, conversation, title.join(" ")).await,
        Command::Archive { conversation } => conversations::set_archived(place, conversation, true).await,
        Command::Unarchive { conversation } => conversations::set_archived(place, conversation, false).await,
        Command::Delete { conversation, yes } => conversations::delete(place, conversation, yes).await,
        Command::Approvals => approvals::list(place).await,
        Command::Approve { approval } => approvals::answer(place, approval, true).await,
        Command::Decline { approval } => approvals::answer(place, approval, false).await,
        Command::Board { all } => records::board(place, all).await,
        Command::Goal(command) => records::goal(place, command).await,
        Command::Task(command) => records::task(place, command).await,
        Command::Schedule {
            command: Some(ScheduleCommand::Busy { event, busy }),
            ..
        } => records::set_busy(place, event, busy).await,
        Command::Schedule { from, days, all, .. } => records::schedule(place, from, days, all).await,
        Command::Plan { command } => plan::plan(place, command).await,
        Command::Audit {
            limit,
            outcome,
            conversation,
            before,
        } => {
            let list = ClientMessage::ListAudit {
                limit: Some(limit),
                before,
                conversation,
                outcome,
            };
            records::audit(place, list).await
        }
        Command::Settings(command) => settings::settings(place, command).await,
        Command::Auth(command) => settings::auth(place, command).await,
        Command::Integrations { command } => integrations::integrations(place, command).await,
        Command::Config(command) => settings::config(place, command).await,
        Command::Backup { command } => backups::backup(place, command).await,
        Command::Restore { backup } => backups::restore(place, &backup).await,
        Command::Cloud { command } => cloud::cloud(place, command).await,
        Command::Remote { command } => devices::remote(place, command).await,
        Command::Devices { command } => devices::devices(place, command).await,
        Command::Status => daemon::status(place).await,
        Command::Daemon(DaemonCommand::Start) => daemon::start(place).await,
        Command::Watch => daemon::watch(place).await,
    }
}
