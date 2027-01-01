//! `cloud`: the encrypted copy in Supabase. Only the daemon connects to it; the connection string goes
//! from the keyboard to the keychain with `friday auth set supabase`.

use anyhow::{Context, Result, bail};
use friday_application::ports::SecretStore;
use friday_domain::backups::Passphrase;
use friday_infrastructure::backups::Files;
use friday_infrastructure::cloud::PASSPHRASE_TO_TAKE_OVER;
use friday_infrastructure::secrets::Keychain;
use friday_protocol::{
    ClientMessage, Cloud, CloudCompared, CloudCount, CloudFound, CloudRoom, CloudState, CloudStatus, CloudUnsent,
    CloudWhy, DaemonMessage,
};

use crate::args::CloudCommand;
use crate::backups::{PATIENCE, until_restored};
use crate::link::{Link, Place, unexpected};
use crate::render::{dim, local_time, secret, visible};
use crate::settings::reload_credentials;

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
        Some(CloudCommand::TakeOver { yes }) => return take_over(place, yes).await,
        Some(CloudCommand::Unsent) => return unsent(place).await,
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
    let found = find(&mut link).await?;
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

async fn find(link: &mut Link) -> Result<CloudFound> {
    match link.request(ClientMessage::FindCloud).await? {
        DaemonMessage::CloudFound { found } => Ok(found),
        other => unexpected(other),
    }
}

async fn take_over(place: &Place, yes: bool) -> Result<()> {
    let mut link = Link::running(place).await?;
    let mut found = find(&mut link).await?;
    let has_counts = |found: &CloudFound| match &found.there {
        None => bail!("there's no copy in the cloud to take over"),
        Some(there) => Ok(there.counts.is_some()),
    };
    let mut has_typed = false;
    if !has_counts(&found)? {
        println!("This computer doesn't have the passphrase that the copy is encrypted with. It's the one of the");
        println!("backups on the computer that wrote it.");
        let passphrase = Passphrase::typed(&secret("The copy's passphrase (input hidden): ")?)?;
        Keychain::open().set(PASSPHRASE_TO_TAKE_OVER, passphrase.reveal())?;
        has_typed = true;
        reload_credentials(place, PASSPHRASE_TO_TAKE_OVER).await?;
        found = find(&mut link).await?;
        if !has_counts(&found)? {
            forget_passphrase(place).await?;
            bail!("that isn't the copy's passphrase");
        }
    }
    print_found(&found);
    println!("This computer goes on with what's in the cloud. Everything that Friday has here now is moved aside");
    println!("and not deleted. The computer that wrote the copy until now only reads from then on. If it's still");
    println!("running, look at `friday cloud` there first, to see whether it has sent everything.");
    if !yes && visible("Type yes to take over: ")? != "yes" {
        if has_typed {
            forget_passphrase(place).await?;
        }
        println!("Nothing changed.");
        return Ok(());
    }
    println!("Downloading and checking…");
    let seen = found.seen;
    let (aside, unsent) = match link.request(ClientMessage::TakeOverCloud { seen }).await? {
        DaemonMessage::CloudTakenOver { aside, unsent } => (aside, unsent),
        other => return unexpected(other),
    };
    let files = Files::locate(place.config.as_deref())?;
    tokio::time::timeout(PATIENCE, until_restored(place, &files))
        .await
        .context("fridayd didn't come back; its log says why (docs/operations.md)")?;
    println!("This computer writes the copy now. What was here before is in {aside}");
    if let Some(unsent) = unsent {
        println!("What was never sent from here is in {unsent}");
    }
    println!("Now save your keys with `friday auth set`, sign in to your accounts, pair your phone again, and choose");
    println!("the Mail account. Writing the plan to Google Calendar is off until you turn it on. `friday backup list`");
    println!("says where backups go from here.");
    Ok(())
}

async fn forget_passphrase(place: &Place) -> Result<()> {
    Keychain::open().delete(PASSPHRASE_TO_TAKE_OVER)?;
    reload_credentials(place, PASSPHRASE_TO_TAKE_OVER).await
}

async fn unsent(place: &Place) -> Result<()> {
    let mut link = Link::open(place).await?;
    let items = match link.request(ClientMessage::ListUnsent).await? {
        DaemonMessage::Unsent { items } => items,
        other => return unexpected(other),
    };
    if items.is_empty() {
        println!("Nothing: no other computer has taken over, or everything had been sent.");
        return Ok(());
    }
    println!("This was never sent from here. It stays on this computer:");
    for item in &items {
        println!("  {}", described(item));
    }
    println!("If this computer takes over again, it's written to a file first, which Friday never deletes.");
    Ok(())
}

fn described(item: &CloudUnsent) -> String {
    let mut line = item.what.clone();
    if let Some(label) = &item.label {
        line += &format!(": {label}");
    }
    if item.count > 1 {
        line += &format!(" ({})", item.count);
    }
    if item.is_deleted {
        line += ", deleted here";
    }
    line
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
    if cloud.state == CloudState::Taken {
        if cloud.waiting > 0 {
            println!(
                "Not sent:    {}; `friday cloud unsent` lists them",
                changes(cloud.waiting)
            );
        }
        println!("`friday cloud take-over` goes on here instead, with what's in the cloud.");
    }
    if let Some(file) = &cloud.set_aside {
        println!("Set aside:   {file} has what was never sent from here");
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
            "There's a copy already that this computer didn't write. `friday cloud take-over` goes on with it here. \
             `friday cloud replace` writes this computer's in its place. Both show you the two sides first."
        }
        CloudWhy::Restored => {
            "You restored a backup, and the copy may be newer. `friday cloud replace` keeps what you restored and \
             writes it in the copy's place. `friday cloud take-over` goes back to what the copy has. Both show you \
             the two sides first."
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
