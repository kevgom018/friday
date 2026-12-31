//! `remote` and `devices`: whether the user's phone can reach Friday, and which devices may.

use anyhow::Result;
use friday_protocol::{ClientMessage, DaemonMessage, Device, Pairing, Remote, RemoteChanges};

use crate::args::{DeviceCommand, RemoteCommand};
use crate::link::{Link, Place, expect_ok, unexpected};
use crate::render::{dim, local_time, visible};

pub async fn remote(place: &Place, command: Option<RemoteCommand>) -> Result<()> {
    let message = match command {
        None => ClientMessage::ListDevices,
        Some(RemoteCommand::On { address, port }) => ClientMessage::SetRemote(RemoteChanges {
            enabled: Some(true),
            address,
            port,
        }),
        Some(RemoteCommand::Off) => ClientMessage::SetRemote(RemoteChanges {
            enabled: Some(false),
            ..Default::default()
        }),
    };
    let mut link = Link::open(place).await?;
    let remote = ask(&mut link, message).await?;
    println!("Remote access: {}", if remote.enabled { "on" } else { "off" });
    if let Some(address) = &remote.address {
        println!("Address:       {address}");
    }
    println!("Port:          {}, on this computer only", remote.port);
    if let Some(problem) = &remote.problem {
        println!("It doesn't work now: {problem}");
    } else if remote.enabled && link.is_local() {
        println!("fridayd isn't running, so nothing can reach Friday; start it with `friday daemon start`.");
    }
    Ok(())
}

pub async fn devices(place: &Place, command: Option<DeviceCommand>) -> Result<()> {
    match command {
        None => print(
            &ask(&mut Link::open(place).await?, ClientMessage::ListDevices)
                .await?
                .devices,
        ),
        // The daemon has to remember the code until the device sends it.
        Some(DeviceCommand::Add { name }) => {
            let message = ClientMessage::PairDevice { name: name.join(" ") };
            match Link::running(place).await?.request(message).await? {
                DaemonMessage::Pairing { pairing } => invite(&pairing),
                other => return unexpected(other),
            }
        }
        Some(DeviceCommand::Cancel) => {
            expect_ok(&mut Link::running(place).await?, ClientMessage::CancelPairing).await?;
            println!("No code works any more.");
        }
        Some(DeviceCommand::Revoke { name, yes }) => {
            let device = name.join(" ");
            if !yes && visible(&format!("Type yes to take away the access of {device}: "))? != "yes" {
                println!("Nothing changed.");
                return Ok(());
            }
            let left = ask(&mut Link::open(place).await?, ClientMessage::RevokeDevice { device }).await?;
            println!("Done. It's out, and has to be paired again to come back.");
            print(&left.devices);
        }
    }
    Ok(())
}

async fn ask(link: &mut Link, message: ClientMessage) -> Result<Remote> {
    match link.request(message).await? {
        DaemonMessage::Devices { remote } => Ok(remote),
        other => unexpected(other),
    }
}

fn print(devices: &[Device]) {
    if devices.is_empty() {
        println!("No device is paired. Add one with `friday devices add iPhone`.");
    }
    for device in devices {
        let when = match device.is_connected {
            true => "connected now".into(),
            false => format!("last used {}", local_time(&device.last_seen)),
        };
        let notified = if device.is_notified { ", gets notifications" } else { "" };
        println!(
            "{}  {}",
            device.name,
            dim(&format!("{when}, paired {}{notified}", local_time(&device.paired_at)))
        );
    }
}

fn invite(pairing: &Pairing) {
    println!("{}", qr(&pairing.qr));
    println!(
        "1. Open {} on {}: scan this with its camera.",
        pairing.address, pairing.name
    );
    println!("2. Add it to the Home Screen, and open it from there.");
    println!("3. Type this code there: {}", pairing.code);
    println!(
        "{}",
        dim(&format!(
            "It works once, until {}. `friday devices` says whether it did.",
            local_time(&pairing.expires_at)
        ))
    );
}

/// Two rows in each line of text, since letters are twice as tall as they're wide. Dark on light
/// whatever the terminal's colors are, with the margin that cameras need.
fn qr(rows: &[String]) -> String {
    const MARGIN: usize = 4;
    let width = rows.len() + 2 * MARGIN;
    let is_dark = |row: usize, column: usize| {
        let row = row.checked_sub(MARGIN).and_then(|row| rows.get(row));
        let column = column.checked_sub(MARGIN);
        row.zip(column).and_then(|(row, column)| row.as_bytes().get(column)) == Some(&b'1')
    };
    let line = |top: usize| -> String {
        let blocks = (0..width).map(|column| match (is_dark(top, column), is_dark(top + 1, column)) {
            (true, true) => '█',
            (true, false) => '▀',
            (false, true) => '▄',
            (false, false) => ' ',
        });
        format!("\x1b[30;107m{}\x1b[0m\n", blocks.collect::<String>())
    };
    (0..width).step_by(2).map(line).collect()
}

/// The lines in `friday status`.
pub fn status_line(remote: &Remote) -> String {
    let names: Vec<_> = remote.devices.iter().map(|device| device.name.as_str()).collect();
    let devices = match names.is_empty() {
        true => "no devices".into(),
        false => names.join(", "),
    };
    match (&remote.problem, remote.enabled) {
        (Some(problem), true) => format!("Remote access: on, but it doesn't work now: {problem}"),
        (_, true) => format!("Remote access: on, for {devices}."),
        (_, false) => "Remote access: off.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_code_is_drawn_with_a_margin() {
        let drawn = qr(&["10".into(), "11".into()]);
        let lines: Vec<_> = drawn.lines().collect();
        assert_eq!(lines.len(), 5);
        assert!(lines[2].contains("    █▄    "), "{drawn}");
        assert!(lines[0].contains("          "));
    }
}
