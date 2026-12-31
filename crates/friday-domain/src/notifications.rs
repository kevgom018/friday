//! **Notifications**: telling the user's devices that Friday needs them, without saying why
//! (docs/decisions/0044-notifications.md).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use url::{Host, Url};

use crate::approvals::ApprovalId;
use crate::devices::DeviceId;

/// Where a push service takes notifications for one device. Whoever has it and Friday's key can send
/// them there, so it isn't logged.
#[derive(Clone, PartialEq, Eq)]
pub struct PushAddress(String);

impl PushAddress {
    /// Apple's. The device says which address it has, and Friday mustn't send anything to just any.
    const KNOWN: &str = ".push.apple.com";
    const LONGEST: usize = 1000;

    /// `test_server` is for Friday's own tests.
    pub fn parse(text: &str, test_server: Option<&str>) -> Result<Self> {
        let wrong = "that isn't the address of a push service that Friday knows";
        if text.len() > Self::LONGEST {
            bail!(wrong);
        }
        let url = Url::parse(text).ok().context(wrong)?;
        let is_known = match url.host() {
            Some(Host::Domain(name)) => name.ends_with(Self::KNOWN),
            _ => false,
        };
        let is_plain = url.scheme() == "https" && url.port().is_none();
        let is_test = test_server
            .and_then(|server| Url::parse(server).ok())
            .is_some_and(|server| {
                let is_here = matches!(server.host(), Some(Host::Ipv4(ip)) if ip.is_loopback());
                is_here && server.origin() == url.origin()
            });
        let has_user = !url.username().is_empty() || url.password().is_some();
        if has_user || !(is_test || is_known && is_plain) {
            bail!(wrong);
        }
        Ok(Self(url.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The service, without the part that's the device's own.
    pub fn service(&self) -> String {
        Url::parse(&self.0).map_or_else(|_| String::new(), |url| url.origin().ascii_serialization())
    }
}

/// A device that wants notifications. Its keys are for encrypting them, so that the push service
/// can't read them.
#[derive(Clone, PartialEq, Eq)]
pub struct Subscription {
    pub device: DeviceId,
    pub address: PushAddress,
    pub key: String,
    pub secret: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notification {
    /// The first one, which shows that they arrive.
    Welcome,
    /// Something waits for an answer. It appears on a locked screen, so it doesn't say what.
    Needed,
}

impl Notification {
    pub fn title(self) -> &'static str {
        match self {
            Self::Welcome => "Notifications are on",
            Self::Needed => "Friday needs you",
        }
    }

    pub fn body(self) -> &'static str {
        match self {
            Self::Welcome => "Friday tells you here when she needs you.",
            Self::Needed => "Open Friday to see what’s waiting.",
        }
    }
}

/// Which approvals have waited long enough to tell the devices. Each counts once. The user may be at
/// the computer, so they get a moment to answer there first.
#[derive(Default)]
pub struct Patience {
    /// `None` once the devices were told.
    since: HashMap<ApprovalId, Option<Instant>>,
}

impl Patience {
    /// What's `waiting` now. Returns whether to tell the devices, and how long until the next look, if
    /// nothing else happens.
    pub fn look(&mut self, waiting: &[ApprovalId], now: Instant, wait: Duration) -> (bool, Option<Duration>) {
        self.since.retain(|id, _| waiting.contains(id));
        let mut is_due = false;
        let mut next: Option<Duration> = None;
        for id in waiting {
            let since = self.since.entry(*id).or_insert(Some(now));
            let Some(began) = *since else { continue };
            match wait.checked_sub(now.duration_since(began)) {
                Some(left) if !left.is_zero() => next = Some(next.map_or(left, |next| next.min(left))),
                _ => {
                    is_due = true;
                    *since = None;
                }
            }
        }
        (is_due, next)
    }
}

#[async_trait]
pub trait SubscriptionRepository: Send + Sync {
    async fn list(&self) -> Result<Vec<Subscription>>;
    async fn of(&self, device: DeviceId) -> Result<Option<Subscription>>;
    /// Takes the place of the device's last one, and of any with the same address. Fails if the device
    /// isn't paired any more.
    async fn save(&self, subscription: &Subscription) -> Result<()>;
    async fn delete(&self, device: DeviceId) -> Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_addresses_of_a_known_push_service_count() {
        let address = PushAddress::parse("https://web.push.apple.com/QOb-x", None).unwrap();
        assert_eq!(address.service(), "https://web.push.apple.com");
        for wrong in [
            "http://web.push.apple.com/x",
            "https://web.push.apple.com:8443/x",
            "https://user@web.push.apple.com/x",
            "https://push.apple.com.evil.example/x",
            "https://evilpush.apple.com/x",
            "https://evil.example/.push.apple.com",
            "https://127.0.0.1/x",
            "http://127.0.0.1:9000/x",
            "file:///etc/passwd",
            "",
        ] {
            assert!(PushAddress::parse(wrong, None).is_err(), "{wrong}");
        }
        let long = format!("https://web.push.apple.com/{}", "x".repeat(1000));
        assert!(PushAddress::parse(&long, None).is_err());
        let here = Some("http://127.0.0.1:9000/push");
        assert!(PushAddress::parse("http://127.0.0.1:9000/push/x", here).is_ok());
        assert!(PushAddress::parse("http://127.0.0.1:9001/push/x", here).is_err());
        let elsewhere = Some("https://evil.example");
        assert!(PushAddress::parse("https://evil.example/x", elsewhere).is_err());
    }

    #[test]
    fn an_approval_that_waits_is_told_once_after_a_moment() {
        let wait = Duration::from_secs(20);
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let left = |seconds| Some(Duration::from_secs(seconds));
        let (first, second) = (ApprovalId::new(), ApprovalId::new());
        let mut patience = Patience::default();
        assert_eq!(patience.look(&[], at(0), wait), (false, None));
        assert_eq!(patience.look(&[first], at(0), wait), (false, left(20)));
        assert_eq!(patience.look(&[first, second], at(5), wait), (false, left(15)));
        assert_eq!(patience.look(&[first, second], at(20), wait), (true, left(5)));
        // The second was answered in time.
        assert_eq!(patience.look(&[first], at(25), wait), (false, None));
        assert_eq!(patience.look(&[first], at(500), wait), (false, None));
        assert_eq!(patience.look(&[second], at(500), Duration::ZERO), (true, None));
    }

    #[test]
    fn it_doesnt_say_what_waits() {
        // There's nowhere to put it: neither text takes anything.
        assert_eq!(Notification::Needed.title(), "Friday needs you");
    }
}
