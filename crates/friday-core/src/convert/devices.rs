//! Devices and remote access, between the wire format and the domain model.

use anyhow::Result;
use friday_application::devices::{DevicesView, Listening};
use friday_domain::devices::{self as domain};
use friday_infrastructure::devices::qr;
use friday_protocol::{DaemonMessage, Device, Pairing, Remote, RemoteChanges};

pub fn reply(view: DevicesView) -> DaemonMessage {
    DaemonMessage::Devices { remote: remote(view) }
}

pub fn remote(view: DevicesView) -> Remote {
    let DevicesView {
        settings,
        listening,
        devices,
    } = view;
    Remote {
        enabled: settings.enabled,
        address: settings.address,
        port: settings.port,
        is_listening: listening == Listening::On,
        problem: match listening {
            Listening::Failed(problem) => Some(problem),
            Listening::Off | Listening::On => None,
        },
        devices: devices
            .iter()
            .map(|(known, is_connected)| device(known, *is_connected))
            .collect(),
    }
}

fn device(device: &domain::Device, is_connected: bool) -> Device {
    Device {
        name: device.name.to_string(),
        paired_at: device.paired_at.to_string(),
        last_seen: device.last_seen.to_string(),
        is_connected,
        is_notified: device.is_notified,
    }
}

pub fn pairing(pairing: &domain::Pairing, address: &str) -> Result<DaemonMessage> {
    Ok(DaemonMessage::Pairing {
        pairing: Pairing {
            name: pairing.name.to_string(),
            code: pairing.code(),
            expires_at: pairing.expires_at.to_string(),
            address: address.to_string(),
            qr: qr(address)?,
        },
    })
}

pub fn changes(wire: RemoteChanges) -> domain::RemoteChanges {
    domain::RemoteChanges {
        enabled: wire.enabled,
        address: wire.address,
        port: wire.port,
    }
}
