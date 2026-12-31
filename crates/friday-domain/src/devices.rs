//! **Devices**: the user's phone, and other things that may talk to Friday from outside this computer
//! (docs/decisions/0042-paired-devices.md).

use std::fmt;

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use chrono::TimeDelta;
use serde::{Deserialize, Serialize};
use url::{Host, Url};

use crate::shared::{ClientSource, Timestamp, typed_id};

typed_id!(DeviceId);

/// What the user calls a device. What comes from it is signed with this, so no two are the same.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceName(String);

impl DeviceName {
    const LONGEST: usize = 30;
    /// Friday's own clients sign with these.
    const TAKEN: &[&str] = &["cli", "app", "voice", "friday"];

    pub fn new(text: &str) -> Result<Self> {
        let text = text.trim();
        if text.is_empty() {
            bail!("give the device a name, such as iPhone");
        }
        if text.chars().count() > Self::LONGEST {
            bail!("a device's name has at most {} characters", Self::LONGEST);
        }
        if !text.chars().all(|c| c.is_alphanumeric() || " -_.'’".contains(c)) {
            bail!("a device's name has only letters, numbers, spaces and hyphens");
        }
        let name = Self(text.to_string());
        if Self::TAKEN.iter().any(|taken| name.is(taken)) {
            bail!("`{text}` is what Friday calls one of her own programs; choose another name");
        }
        Ok(name)
    }

    /// Whether `text` means this one, however it's capitalized.
    pub fn is(&self, text: &str) -> bool {
        self.0.to_lowercase() == text.trim().to_lowercase()
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// How its turns and approvals are signed.
    pub fn source(&self) -> ClientSource {
        ClientSource::new(self.0.clone())
    }
}

impl fmt::Display for DeviceName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A device that was paired.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub id: DeviceId,
    pub name: DeviceName,
    pub paired_at: Timestamp,
    pub last_seen: Timestamp,
    /// Whether it gets notifications.
    pub is_notified: bool,
}

impl Device {
    /// One that isn't used for this long has to be paired again.
    pub const UNUSED: TimeDelta = TimeDelta::days(90);

    pub fn pair(name: DeviceName, now: Timestamp) -> Self {
        Self {
            id: DeviceId::new(),
            name,
            paired_at: now,
            last_seen: now,
            is_notified: false,
        }
    }

    pub fn has_expired(&self, now: Timestamp) -> bool {
        now.instant() - self.last_seen.instant() >= Self::UNUSED
    }
}

/// What's kept of a device's token: enough to recognize it, and not to use it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenHash(pub String);

/// An invitation for one device. It works once, for a short time, and stands few mistakes.
#[derive(Clone)]
pub struct Pairing {
    pub name: DeviceName,
    code: String,
    pub expires_at: Timestamp,
    tries_left: u32,
}

/// How a code was wrong.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// It can be tried again.
    Wrong,
    /// The user has to start over on the computer.
    Over,
}

impl Pairing {
    pub const VALID: TimeDelta = TimeDelta::minutes(10);
    const TRIES: u32 = 5;
    /// Without letters and numbers that look alike.
    pub const ALPHABET: &[u8; 30] = b"ABCDEFGHJKMNPQRSTVWXYZ23456789";
    pub const LENGTH: usize = 8;

    pub fn new(name: DeviceName, code: String, now: Timestamp) -> Self {
        Self {
            name,
            code,
            expires_at: Timestamp::new(now.instant() + Self::VALID),
            tries_left: Self::TRIES,
        }
    }

    /// `ABCD-EFGH`, for the user to read and type.
    pub fn code(&self) -> String {
        let (first, second) = self.code.split_at(self.code.len() / 2);
        format!("{first}-{second}")
    }

    /// Checks what was typed. `same` compares in constant time.
    pub fn try_code(&mut self, typed: &str, now: Timestamp, same: impl Fn(&str, &str) -> bool) -> Result<(), Refused> {
        if self.tries_left == 0 || now >= self.expires_at {
            return Err(Refused::Over);
        }
        let typed: String = typed.chars().filter(char::is_ascii_alphanumeric).collect();
        if same(&typed.to_ascii_uppercase(), &self.code) {
            self.tries_left = 0;
            return Ok(());
        }
        self.tries_left -= 1;
        Err(match self.tries_left {
            0 => Refused::Over,
            _ => Refused::Wrong,
        })
    }
}

/// So that the code can't end up in a log by accident.
impl fmt::Debug for Pairing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pairing")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// The address that devices open, such as `https://mac.tail1234.ts.net`. A page from any other
/// address is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteAddress {
    origin: String,
    host: String,
}

impl RemoteAddress {
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        let wrong = || format!("`{text}` isn't an address like https://mac.tail1234.ts.net");
        let with_scheme = match text.contains("://") {
            true => text.to_string(),
            false => format!("https://{text}"),
        };
        let url = Url::parse(&with_scheme).with_context(wrong)?;
        let is_here = match url.host() {
            Some(Host::Domain(name)) => name == "localhost",
            Some(Host::Ipv4(ip)) => ip.is_loopback(),
            Some(Host::Ipv6(ip)) => ip.is_loopback(),
            None => bail!(wrong()),
        };
        match url.scheme() {
            "https" => {}
            "http" if is_here => {} // it never leaves the computer
            _ => bail!("the address has to begin with https://, so that what's sent is encrypted"),
        }
        let is_bare = url.path() == "/" && url.query().is_none() && url.fragment().is_none();
        if !is_bare || !url.username().is_empty() || url.password().is_some() {
            bail!(wrong());
        }
        let host = url.host_str().with_context(wrong)?;
        Ok(Self {
            origin: url.origin().ascii_serialization(),
            host: match url.port() {
                Some(port) => format!("{host}:{port}"),
                None => host.to_string(),
            },
        })
    }

    /// What a browser sends as `Origin`, and what the user opens.
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// What a browser sends as `Host`.
    pub fn host(&self) -> &str {
        &self.host
    }
}

/// Whether devices can reach Friday, and how.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RemoteSettings {
    pub enabled: bool,
    /// On this computer only. Tailscale brings the devices there.
    pub port: u16,
    pub address: Option<String>,
    /// How long an approval waits before the devices are told.
    pub notify_after_seconds: u32,
    /// An environment variable with the key that signs notifications, instead of the keychain's.
    pub push_key_env: Option<String>,
    /// For Friday's own tests: a pretend push service on this computer.
    pub test_push_server: Option<String>,
}

impl Default for RemoteSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            port: 7433,
            address: None,
            notify_after_seconds: 20,
            push_key_env: Some("FRIDAY_PUSH_KEY".into()),
            test_push_server: None,
        }
    }
}

/// An edit to the [`RemoteSettings`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemoteChanges {
    pub enabled: Option<bool>,
    pub port: Option<u16>,
    pub address: Option<String>,
}

impl RemoteSettings {
    pub fn check(&self) -> Result<()> {
        if self.port < 1024 {
            bail!("choose a port from 1024 up for remote access");
        }
        if self.notify_after_seconds > 3600 {
            bail!("`notify_after_seconds` is an hour at most");
        }
        match &self.address {
            Some(address) => drop(RemoteAddress::parse(address)?),
            None if self.enabled => bail!("remote access needs the address that your devices open"),
            None => {}
        }
        Ok(())
    }

    pub fn address(&self) -> Option<RemoteAddress> {
        RemoteAddress::parse(self.address.as_deref()?).ok()
    }

    pub fn edited(&self, changes: &RemoteChanges) -> Result<Self> {
        let mut settings = self.clone();
        settings.enabled = changes.enabled.unwrap_or(settings.enabled);
        settings.port = changes.port.unwrap_or(settings.port);
        if let Some(address) = &changes.address {
            settings.address = Some(RemoteAddress::parse(address)?.origin);
        }
        settings.check()?;
        Ok(settings)
    }
}

#[async_trait]
pub trait DeviceRepository: Send + Sync {
    /// In order of name.
    async fn list(&self) -> Result<Vec<Device>>;
    async fn find(&self, token: &TokenHash) -> Result<Option<Device>>;
    async fn add(&self, device: &Device, token: &TokenHash) -> Result<()>;
    async fn seen(&self, id: DeviceId, at: Timestamp) -> Result<()>;
    /// Nothing is left of it here. What it did stays signed with its name.
    async fn delete(&self, id: DeviceId) -> Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> Timestamp {
        Timestamp::parse(text).unwrap()
    }

    #[test]
    fn a_device_cant_sign_as_one_of_fridays_own_programs() {
        for taken in ["cli", "App", " VOICE ", "friday", "", "a\nb", "<b>", &"x".repeat(31)] {
            assert!(DeviceName::new(taken).is_err(), "{taken}");
        }
        let name = DeviceName::new(" Ana’s iPhone ").unwrap();
        assert_eq!(name.source().as_str(), "Ana’s iPhone");
        assert!(name.is("ana’s iphone"));
    }

    #[test]
    fn a_code_works_once_for_ten_minutes_and_stands_few_mistakes() {
        let now = at("2027-01-12T10:00:00Z");
        let new = || Pairing::new(DeviceName::new("iPhone").unwrap(), "ABCDEFGH".into(), now);
        let same = |a: &str, b: &str| a == b;
        let mut pairing = new();
        assert_eq!(pairing.code(), "ABCD-EFGH");
        assert!(!format!("{pairing:?}").contains("ABCD"));
        assert_eq!(pairing.try_code("abcd efgg", now, same), Err(Refused::Wrong));
        assert_eq!(pairing.try_code("abcd efgh", now, same), Ok(()));
        assert_eq!(pairing.try_code("ABCD-EFGH", now, same), Err(Refused::Over));

        let mut pairing = new();
        assert_eq!(
            pairing.try_code("ABCDEFGH", at("2027-01-12T10:10:00Z"), same),
            Err(Refused::Over)
        );

        let mut pairing = new();
        for _ in 0..4 {
            assert_eq!(pairing.try_code("", now, same), Err(Refused::Wrong));
        }
        assert_eq!(pairing.try_code("", now, same), Err(Refused::Over));
        assert_eq!(pairing.try_code("ABCDEFGH", now, same), Err(Refused::Over));
    }

    #[test]
    fn a_device_expires_after_ninety_days_without_use() {
        let mut device = Device::pair(DeviceName::new("iPhone").unwrap(), at("2027-01-01T00:00:00Z"));
        assert!(!device.has_expired(at("2027-03-31T23:59:59Z")));
        assert!(device.has_expired(at("2027-04-01T00:00:00Z")));
        device.last_seen = at("2027-03-01T00:00:00Z");
        assert!(!device.has_expired(at("2027-04-01T00:00:00Z")));
    }

    #[test]
    fn only_an_encrypted_address_without_anything_after_it_counts() {
        let address = RemoteAddress::parse("mac.tail1234.ts.net/").unwrap();
        assert_eq!(address.origin(), "https://mac.tail1234.ts.net");
        assert_eq!(address.host(), "mac.tail1234.ts.net");
        assert_eq!(
            RemoteAddress::parse("https://Mac.example:8443").unwrap().host(),
            "mac.example:8443"
        );
        assert!(RemoteAddress::parse("http://127.0.0.1:7433").is_ok());
        for wrong in [
            "http://mac.ts.net",
            "https://mac.ts.net/x",
            "https://a:b@mac.ts.net",
            "ftp://x",
            "",
            "https://",
        ] {
            assert!(RemoteAddress::parse(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn it_cant_be_turned_on_without_an_address() {
        let settings = RemoteSettings::default();
        let on = RemoteChanges {
            enabled: Some(true),
            ..Default::default()
        };
        assert!(settings.edited(&on).is_err());
        let address = Some("mac.tail1234.ts.net".to_string());
        let on = settings.edited(&RemoteChanges { address, ..on }).unwrap();
        assert_eq!(on.address.as_deref(), Some("https://mac.tail1234.ts.net"));
        assert!(
            on.edited(&RemoteChanges {
                port: Some(80),
                ..Default::default()
            })
            .is_err()
        );
    }
}
