//! `cloud`: the encrypted copy in Supabase. Only the daemon connects to it; the connection string goes
//! from the keyboard to the keychain with `friday auth set supabase`.

use anyhow::Result;
use friday_protocol::{
    ClientMessage, Cloud, CloudCompared, CloudCount, CloudFound, CloudRoom, CloudState, CloudStatus, CloudWhy,
    DaemonMessage,
};

use crate::args::CloudCommand;
use crate::link::{Link, Place, unexpected};
use crate::render::{dim, local_time, secret, visible};

pub async fn cloud(place: &Place, command: Option<CloudCommand>) -> Result<()> {
    let message = match command {
        None => {
            let mut link = Link::open(place).await?;
            return show(&mut link, ClientMessage::GetCloud).await;
        }
        Some(CloudCommand::Script) => return script(),
        Some(CloudCommand::On) => ClientMessage::TurnOnCloud,
        Some(CloudCommand::Off { delete, yes }) => {
            let question = "Delete the copy there? What's on this computer stays. Type yes: ";
            if delete && !yes && visible(question)? != "yes" {
                println!("Nothing changed.");
                return Ok(());
            }
            ClientMessage::TurnOffCloud { delete }
        }
        Some(CloudCommand::Check) => return check(place).await,
        Some(CloudCommand::Replace { delete_first, yes }) => return replace(place, delete_first, yes).await,
    };
    let mut link = Link::running(place).await?;
    show(&mut link, message).await
}

async fn show(link: &mut Link, message: ClientMessage) -> Result<()> {
    match link.request(message).await? {
        DaemonMessage::Cloud { cloud } => {
            print(&cloud);
            Ok(())
        }
        other => unexpected(other),
    }
}

fn script() -> Result<()> {
    eprintln!("The script makes a role in your project that can reach the copy and nothing else. Choose a");
    eprintln!("password for it: at least 16 letters and digits. Your password manager can make one. The script");
    eprintln!("only has what tells whether it's right.");
    let first = secret("Password for the role (input hidden): ")?;
    let second = secret("The same again: ")?;
    println!("{}", friday_infrastructure::cloud::script_for(&first, &second)?);
    eprintln!("Paste all of it into the SQL Editor of a project that's only for this, and press Run. Then save the");
    eprintln!("connection with `friday auth set supabase` (docs/operations.md).");
    Ok(())
}

async fn replace(place: &Place, delete_first: bool, yes: bool) -> Result<()> {
    let mut link = Link::running(place).await?;
    let found = match link.request(ClientMessage::FindCloud).await? {
        DaemonMessage::CloudFound { found } => found,
        other => return unexpected(other),
    };
    print_found(&found);
    println!("A new copy of what's here takes its place, with a new key.");
    println!(
        "{}",
        match delete_first {
            true => "The old one is deleted first: until the new one is whole, you only have your backups.",
            false => "The old one is deleted once the new one is whole.",
        }
    );
    if !yes && visible("Type yes to write it: ")? != "yes" {
        println!("Nothing changed.");
        return Ok(());
    }
    let seen = found.seen;
    show(&mut link, ClientMessage::ReplaceCloud { seen, delete_first }).await
}

async fn check(place: &Place) -> Result<()> {
    let mut link = Link::running(place).await?;
    eprintln!("Downloading the whole copy, and opening every record…");
    match link.request(ClientMessage::CheckCloud).await? {
        DaemonMessage::CloudChecked { items } => {
            let all = items.iter().all(CloudCompared::matches);
            for item in &items {
                println!("  {}", compared(item));
            }
            match all {
                true => println!("The copy is whole, and it has exactly what's here."),
                false => anyhow::bail!("the copy doesn't match; `friday cloud replace` writes a new one"),
            }
            Ok(())
        }
        other => unexpected(other),
    }
}

fn compared(item: &CloudCompared) -> String {
    let parts = [
        (item.same, "the same"),
        (item.different, "different"),
        (item.only_here, "only here"),
        (item.only_there, "only in the cloud"),
        (item.waiting, "still to be sent"),
    ];
    let parts: Vec<_> = parts
        .iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, how)| format!("{count} {how}"))
        .collect();
    format!("{}: {}", item.what, parts.join(", "))
}

fn counts(counts: &[CloudCount]) -> String {
    let counts: Vec<_> = counts
        .iter()
        .map(|count| format!("{} {}", count.count, count.what))
        .collect();
    match counts.is_empty() {
        true => "nothing".into(),
        false => counts.join(", "),
    }
}

fn print_found(found: &CloudFound) {
    match &found.there {
        None => println!("In the cloud: no copy yet"),
        Some(there) => {
            let when = there.changed_at.as_deref().map(local_time).unwrap_or_default();
            println!("In the cloud: last changed {when}");
            match &there.counts {
                Some(there) => println!("  {}", counts(there)),
                None => println!("  The passphrase of this computer doesn't open it, so nobody can say what it has."),
            }
        }
    }
    println!("Here:\n  {}", counts(&found.here));
}

fn changes(number: u64) -> String {
    format!("{number} change{}", if number == 1 { "" } else { "s" })
}

fn megabytes(bytes: u64) -> u64 {
    bytes / 1_000_000
}

fn print(cloud: &Cloud) {
    println!("{}", headline(cloud.state, cloud.waiting, cloud.arrived_at.as_deref()));
    if let Some(why) = cloud.why {
        println!("{}", because(why));
    }
    if let Some(problem) = &cloud.problem {
        println!("It has to wait: {problem}. Nothing is lost: Friday works as always, and tries again.");
    }
    if let Some(bytes) = cloud.bytes {
        println!("Space:       {} of {} MB", megabytes(bytes), megabytes(cloud.space));
    }
    if let Some(warning) = warning(cloud.room) {
        println!("{warning}");
    }
    if !cloud.has_passphrase {
        println!("Passphrase:  none yet; choose one with `friday backup passphrase`. The backups have the same.");
    }
    if !cloud.has_connection {
        println!("Connection:  none yet; `friday cloud script` says how to get one");
    }
    println!(
        "{}",
        dim("Everything is encrypted before it leaves. Without the passphrase nobody can read it, not even you.")
    );
}

fn headline(state: CloudState, waiting: u64, arrived_at: Option<&str>) -> String {
    let last = arrived_at.map(|at| format!("everything had arrived on {}", local_time(at)));
    match (state, last) {
        (CloudState::Off, _) => "Cloud copy: off.".into(),
        (CloudState::On, None) => format!(
            "Cloud copy: the first one is on its way, with {} to go.",
            changes(waiting)
        ),
        (CloudState::On, Some(last)) if waiting == 0 => format!("Cloud copy: up to date, {last}."),
        (CloudState::On, Some(last)) => format!("Cloud copy: {} still to send, {last}.", changes(waiting)),
        (CloudState::Asks, _) => "Cloud copy: nothing is sent until you decide.".into(),
        (CloudState::Taken, _) => "Cloud copy: another computer has taken over, so Friday only reads here.".into(),
    }
}

fn because(why: CloudWhy) -> &'static str {
    match why {
        CloudWhy::Found => {
            "There's a copy already that this computer didn't write. `friday cloud replace` compares both, and \
             writes this computer's in its place if you say so."
        }
        CloudWhy::Restored => {
            "You restored a backup, and the copy may be newer. `friday cloud replace` compares both, and writes this \
             computer's in its place if you say so."
        }
        CloudWhy::SetBack => {
            "The copy there is older than what this computer sent, as if somebody had set it back. `friday cloud \
             replace` writes a new one."
        }
        CloudWhy::Claimed => "What was still to be sent from here is kept.",
        CloudWhy::Cloned => {
            "This is a clone of another computer's folder, and only one of them may write. What was still to be sent \
             from here is kept."
        }
    }
}

fn warning(room: CloudRoom) -> Option<&'static str> {
    match room {
        CloudRoom::Plenty => None,
        CloudRoom::Filling => Some("It's more than half full. There's still time to think about it."),
        CloudRoom::NearlyFull => Some("It's nearly full. Delete chats that you don't need, or get a bigger plan."),
        CloudRoom::Full => Some("It's full, so only deletions are sent until there's room again."),
    }
}

/// The line in `friday status`.
pub fn status_line(status: &CloudStatus) -> String {
    let mut line = headline(status.state, status.waiting, status.arrived_at.as_deref());
    if let Some(problem) = &status.problem {
        line += &format!(" It has to wait: {problem}.");
    }
    if let Some(warning) = warning(status.room) {
        line += &format!(" {warning}");
    }
    if matches!(status.state, CloudState::Asks | CloudState::Taken) {
        line += " See `friday cloud`.";
    }
    line
}
