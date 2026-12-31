//! The CLI's half of "both clients can do the same things"
//! (docs/decisions/0017-cli-and-app-parity.md). `tests/parity.rs` checks that the commands
//! also send what they should.

use std::collections::BTreeSet;

use clap::parser::ValueSource;
use clap::{ArgMatches, Command, CommandFactory};
use friday_protocol::capabilities::Capability;

use crate::args::Cli;

/// Options in the exemption list, which the app doesn't need.
const EXEMPT: &[&str] = &["local", "config", "socket"];

/// Every way to call `friday`, as "goal add" or "goal add --notes".
fn everything(command: &Command, path: &str, found: &mut BTreeSet<String>) {
    let name = |sub: &Command| format!("{path} {}", sub.get_name()).trim().to_string();
    let mut leaf = true;
    for sub in command.get_subcommands().filter(|sub| sub.get_name() != "help") {
        leaf = false;
        everything(sub, &name(sub), found);
    }
    // `friday schedule` does something by itself, besides having commands under it.
    if leaf || (!path.is_empty() && !command.is_subcommand_required_set()) {
        found.insert(path.to_string());
        for arg in command.get_arguments() {
            let id = arg.get_id().as_str();
            if !EXEMPT.contains(&id) && !["help", "version"].contains(&id) {
                found.insert(format!("{path} --{id}"));
            }
        }
    }
}

/// The same names for what one parsed command line used.
fn used(command: &Command, matches: &ArgMatches, path: &str, found: &mut BTreeSet<String>) {
    match matches.subcommand() {
        Some((name, matches)) => {
            let sub = command.find_subcommand(name).unwrap();
            used(sub, matches, format!("{path} {name}").trim(), found);
        }
        None => {
            found.insert(path.to_string());
            for arg in command.get_arguments() {
                let id = arg.get_id().as_str();
                if matches.try_contains_id(id).unwrap_or(false)
                    && matches.value_source(id) == Some(ValueSource::CommandLine)
                {
                    found.insert(format!("{path} --{id}"));
                }
            }
        }
    }
}

#[test]
fn every_command_and_option_is_a_capability_the_app_has_too() {
    let mut app = Cli::command();
    app.build();
    let mut all = BTreeSet::new();
    everything(&app, "", &mut all);

    let mut listed = BTreeSet::new();
    for capability in Capability::ALL {
        for example in capability.cli() {
            let line = std::iter::once("friday".to_string()).chain(friday_testkit::words(example));
            let matches = app
                .clone()
                .try_get_matches_from(line)
                .unwrap_or_else(|err| panic!("`friday {example}` ({capability:?}) doesn't work: {err}"));
            used(&app, &matches, "", &mut listed);
        }
    }
    let missing: Vec<_> = all.difference(&listed).collect();
    assert!(
        missing.is_empty(),
        "not in friday-protocol/src/capabilities.rs, so the app may lack them: {missing:?}"
    );
}
