//! Use cases for paired devices: pairing one, recognizing it, and taking its access away at once.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use anyhow::{Context, Result, bail};
use chrono::TimeDelta;
use friday_domain::Timestamp;
use friday_domain::devices::{
    Device, DeviceId, DeviceName, DeviceRepository, Pairing, Refused, RemoteChanges, RemoteSettings, TokenHash,
};
use friday_domain::events::DomainEvent;
use friday_domain::settings::{SettingsChanges, SettingsRepository};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use crate::ports::{Clock, EventPublisher};

/// Random numbers and hashes.
pub trait Credentials: Send + Sync {
    /// A code of [`Pairing::LENGTH`] letters from [`Pairing::ALPHABET`].
    fn code(&self) -> Result<String>;
    /// A token that can't be guessed. It's only ever given to the device.
    fn token(&self) -> Result<String>;
    fn hash(&self, token: &str) -> TokenHash;
    /// Takes as long whether they're the same or not.
    fn are_same(&self, a: &str, b: &str) -> bool;
}

/// How often it's written down that a device is still in use.
const SEEN_EVERY: TimeDelta = TimeDelta::hours(1);
/// One device never needs more: an app and the tab it was opened from.
const MOST_VISITS: usize = 4;

/// A device that was recognized by its token.
#[derive(Debug, Clone)]
pub struct Visitor {
    pub device: Device,
    /// Cancelled when the device's access is taken away. Nothing it sends counts after that.
    pub ended: CancellationToken,
}

/// Counts a visitor's connection until it's dropped.
pub struct Visit {
    service: Arc<DeviceService>,
    id: DeviceId,
}

impl Drop for Visit {
    fn drop(&mut self) {
        if let Some(present) = self.service.present().get_mut(&self.id) {
            present.connections = present.connections.saturating_sub(1);
        }
        self.service.events.publish(DomainEvent::DevicesChanged);
    }
}

#[derive(Default)]
struct Present {
    ended: CancellationToken,
    connections: usize,
    seen: Option<Timestamp>,
}

/// How the listener is doing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Listening {
    #[default]
    Off,
    On,
    Failed(String),
}

pub struct DevicesView {
    pub settings: RemoteSettings,
    pub listening: Listening,
    /// Each with whether it's connected now.
    pub devices: Vec<(Device, bool)>,
}

pub struct DeviceService {
    devices: Arc<dyn DeviceRepository>,
    settings: Arc<dyn SettingsRepository>,
    credentials: Arc<dyn Credentials>,
    events: Arc<dyn EventPublisher>,
    clock: Arc<dyn Clock>,
    /// One at a time: another takes its place.
    pairing: Mutex<Option<Pairing>>,
    present: Mutex<HashMap<DeviceId, Present>>,
    /// Held while a device is recognized or loses its access, so that one can't slip in between.
    access: tokio::sync::Mutex<()>,
    listening: Mutex<Listening>,
    /// Remote access was turned on or off, or moved.
    changed: Notify,
}

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl DeviceService {
    pub fn new(
        devices: Arc<dyn DeviceRepository>,
        settings: Arc<dyn SettingsRepository>,
        credentials: Arc<dyn Credentials>,
        events: Arc<dyn EventPublisher>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            devices,
            settings,
            credentials,
            events,
            clock,
            pairing: Mutex::default(),
            present: Mutex::default(),
            access: tokio::sync::Mutex::default(),
            listening: Mutex::default(),
            changed: Notify::new(),
        }
    }

    fn present(&self) -> MutexGuard<'_, HashMap<DeviceId, Present>> {
        held(&self.present)
    }

    pub async fn view(&self) -> Result<DevicesView> {
        let settings = self.settings().await?;
        let now = self.clock.now();
        let mut devices = self.devices.list().await?;
        // They can't come in any more, and are deleted when they try.
        devices.retain(|device| !device.has_expired(now));
        let present = self.present();
        let is_connected = |id| present.get(&id).is_some_and(|device| device.connections > 0);
        Ok(DevicesView {
            devices: devices
                .into_iter()
                .map(|device| (device.clone(), is_connected(device.id)))
                .collect(),
            listening: held(&self.listening).clone(),
            settings,
        })
    }

    pub async fn settings(&self) -> Result<RemoteSettings> {
        Ok(self.settings.load().await?.remote)
    }

    /// Turns remote access on or off, or moves it. The listener follows at once.
    pub async fn change(&self, changes: RemoteChanges) -> Result<DevicesView> {
        let edited = self.settings().await?.edited(&changes)?;
        if !edited.enabled {
            self.cancel_pairing();
        }
        let changes = SettingsChanges {
            remote: changes,
            ..Default::default()
        };
        self.settings.edit(&changes).await?;
        self.settings_changed();
        self.view().await
    }

    /// `friday.toml` may say something else now.
    pub fn settings_changed(&self) {
        self.changed.notify_one();
        self.events.publish(DomainEvent::DevicesChanged);
    }

    /// Returns when the listener should look at the settings again.
    pub async fn remote_changed(&self) {
        self.changed.notified().await;
    }

    pub fn now_listening(&self, listening: Listening) {
        let before = std::mem::replace(&mut *held(&self.listening), listening.clone());
        if before != listening {
            self.events.publish(DomainEvent::DevicesChanged);
        }
    }

    /// Invites one device. Its code is for the user to type there.
    pub async fn invite(&self, name: &str) -> Result<Pairing> {
        let name = DeviceName::new(name)?;
        let view = self.view().await?;
        if !view.settings.enabled {
            bail!("turn on remote access first");
        }
        if view.devices.iter().any(|(device, _)| device.name.is(name.as_str())) {
            bail!("there's already a device called {name}; revoke that one first, or choose another name");
        }
        let pairing = Pairing::new(name, self.credentials.code()?, self.clock.now());
        *held(&self.pairing) = Some(pairing.clone());
        Ok(pairing)
    }

    pub fn cancel_pairing(&self) {
        *held(&self.pairing) = None;
    }

    /// Pairs the device that has the code, and returns its token. It can't be had again.
    pub async fn pair(&self, code: &str) -> Result<Result<String, Refused>> {
        let _access = self.access.lock().await;
        let now = self.clock.now();
        let name = {
            let mut open = held(&self.pairing);
            let Some(pairing) = open.as_mut() else {
                return Ok(Err(Refused::Over));
            };
            let same = |a: &str, b: &str| self.credentials.are_same(a, b);
            let result = pairing.try_code(code, now, same);
            let name = pairing.name.clone();
            if result != Err(Refused::Wrong) {
                *open = None;
            }
            match result {
                Ok(()) => name,
                Err(refused) => return Ok(Err(refused)),
            }
        };
        // One of the same name can only be one that expired.
        for device in self.devices.list().await? {
            if device.name.is(name.as_str()) {
                self.devices.delete(device.id).await?;
            }
        }
        let token = self.credentials.token()?;
        let device = Device::pair(name, now);
        self.devices.add(&device, &self.credentials.hash(&token)).await?;
        tracing::info!("a device was paired");
        self.events.publish(DomainEvent::DevicesChanged);
        Ok(Ok(token))
    }

    /// Whose token this is. `None` for one that's wrong, was revoked, or wasn't used for too long.
    pub async fn recognize(&self, token: &str) -> Result<Option<Visitor>> {
        let _access = self.access.lock().await;
        let Some(device) = self.devices.find(&self.credentials.hash(token)).await? else {
            return Ok(None);
        };
        if device.has_expired(self.clock.now()) {
            self.forget(device.id).await?;
            return Ok(None);
        }
        let ended = self.present().entry(device.id).or_default().ended.clone();
        self.seen(device.id).await?;
        Ok(Some(Visitor { device, ended }))
    }

    /// Counts a connection for as long as what this returns is kept. `None` if there are too many.
    pub fn visit(self: &Arc<Self>, visitor: &Visitor) -> Option<Visit> {
        {
            let mut present = self.present();
            let device = present.get_mut(&visitor.device.id)?;
            if visitor.ended.is_cancelled() || device.connections >= MOST_VISITS {
                return None;
            }
            device.connections += 1;
        }
        self.events.publish(DomainEvent::DevicesChanged);
        Some(Visit {
            service: self.clone(),
            id: visitor.device.id,
        })
    }

    /// A device did something just now.
    pub async fn seen(&self, id: DeviceId) -> Result<()> {
        let now = self.clock.now();
        {
            let mut present = self.present();
            let Some(device) = present.get_mut(&id) else {
                return Ok(());
            };
            let is_recent = |seen: Timestamp| now.instant() - seen.instant() < SEEN_EVERY;
            if device.seen.is_some_and(is_recent) {
                return Ok(());
            }
            device.seen = Some(now);
        }
        self.devices.seen(id, now).await
    }

    /// Takes a device's access away, and closes its connections.
    pub async fn revoke(&self, given: &str) -> Result<DevicesView> {
        let devices = self.devices.list().await?;
        let device = devices
            .iter()
            .find(|device| device.name.is(given) || device.id.to_string() == given)
            .with_context(|| format!("no device is called `{given}`"))?;
        {
            let _access = self.access.lock().await;
            self.forget(device.id).await?;
        }
        tracing::info!("a device's access was taken away");
        self.view().await
    }

    async fn forget(&self, id: DeviceId) -> Result<()> {
        let deleted = self.devices.delete(id).await;
        // Even if that failed: the user wants it out now.
        if let Some(present) = self.present().remove(&id) {
            present.ended.cancel();
        }
        deleted?;
        self.events.publish(DomainEvent::DevicesChanged);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use async_trait::async_trait;
    use friday_domain::settings::Settings;

    use super::*;

    struct Fake {
        settings: Mutex<Settings>,
        devices: Mutex<Vec<(Device, TokenHash)>>,
        now: Mutex<Timestamp>,
    }

    impl Default for Fake {
        fn default() -> Self {
            Self {
                settings: Mutex::default(),
                devices: Mutex::default(),
                now: Mutex::new(at("2027-01-12T10:00:00Z")),
            }
        }
    }

    #[async_trait]
    impl DeviceRepository for Fake {
        async fn list(&self) -> Result<Vec<Device>> {
            Ok(held(&self.devices).iter().map(|(device, _)| device.clone()).collect())
        }
        async fn find(&self, token: &TokenHash) -> Result<Option<Device>> {
            let devices = held(&self.devices);
            let found = devices.iter().find(|(_, hash)| hash == token);
            Ok(found.map(|(device, _)| device.clone()))
        }
        async fn add(&self, device: &Device, token: &TokenHash) -> Result<()> {
            held(&self.devices).push((device.clone(), token.clone()));
            Ok(())
        }
        async fn seen(&self, id: DeviceId, at: Timestamp) -> Result<()> {
            for (device, _) in held(&self.devices).iter_mut().filter(|(device, _)| device.id == id) {
                device.last_seen = at;
            }
            Ok(())
        }
        async fn delete(&self, id: DeviceId) -> Result<()> {
            held(&self.devices).retain(|(device, _)| device.id != id);
            Ok(())
        }
    }

    #[async_trait]
    impl SettingsRepository for Fake {
        async fn load(&self) -> Result<Settings> {
            Ok(held(&self.settings).clone())
        }
        async fn edit(&self, changes: &SettingsChanges) -> Result<Settings> {
            let mut settings = held(&self.settings);
            *settings = settings.edited(changes)?;
            Ok(settings.clone())
        }
        async fn create_example(&self) -> Result<bool> {
            Ok(false)
        }
        fn location(&self) -> String {
            String::new()
        }
        fn exists(&self) -> bool {
            true
        }
    }

    impl Credentials for Fake {
        fn code(&self) -> Result<String> {
            Ok("ABCDEFGH".into())
        }
        fn token(&self) -> Result<String> {
            Ok(format!("token {}", held(&self.devices).len()))
        }
        fn hash(&self, token: &str) -> TokenHash {
            TokenHash(format!("hash of {token}"))
        }
        fn are_same(&self, a: &str, b: &str) -> bool {
            a == b
        }
    }

    impl EventPublisher for Fake {
        fn publish(&self, _: DomainEvent) {}
    }

    impl Clock for Fake {
        fn now(&self) -> Timestamp {
            *held(&self.now)
        }
    }

    fn at(text: &str) -> Timestamp {
        Timestamp::parse(text).unwrap()
    }

    async fn turned_on() -> (Arc<Fake>, Arc<DeviceService>) {
        let fake = Arc::new(Fake::default());
        let service = DeviceService::new(fake.clone(), fake.clone(), fake.clone(), fake.clone(), fake.clone());
        assert!(service.invite("iPhone").await.is_err(), "it's off");
        let on = RemoteChanges {
            enabled: Some(true),
            address: Some("mac.example".into()),
            ..Default::default()
        };
        service.change(on).await.unwrap();
        (fake, Arc::new(service))
    }

    #[tokio::test]
    async fn a_code_pairs_one_device_and_revoking_it_closes_its_connections() {
        let (_, service) = turned_on().await;
        assert_eq!(
            service.pair("ABCDEFGH").await.unwrap(),
            Err(Refused::Over),
            "nobody was invited"
        );
        service.invite("iPhone").await.unwrap();
        assert_eq!(service.pair("XXXX").await.unwrap(), Err(Refused::Wrong));
        let token = service.pair("abcd-efgh").await.unwrap().unwrap();
        assert_eq!(
            service.pair("ABCDEFGH").await.unwrap(),
            Err(Refused::Over),
            "it works once"
        );
        assert!(service.invite("IPHONE").await.is_err(), "the name is taken");

        assert!(service.recognize("another").await.unwrap().is_none());
        let visitor = service.recognize(&token).await.unwrap().unwrap();
        let visits: Vec<_> = (0..MOST_VISITS).map(|_| service.visit(&visitor).unwrap()).collect();
        assert!(service.visit(&visitor).is_none());
        assert!(service.view().await.unwrap().devices[0].1);

        let view = service.revoke("iphone").await.unwrap();
        assert!(view.devices.is_empty());
        assert!(visitor.ended.is_cancelled());
        assert!(service.visit(&visitor).is_none());
        assert!(service.recognize(&token).await.unwrap().is_none());
        drop(visits);
    }

    #[tokio::test]
    async fn one_that_isnt_used_for_ninety_days_is_forgotten() {
        let (fake, service) = turned_on().await;
        service.invite("iPhone").await.unwrap();
        let token = service.pair("ABCDEFGH").await.unwrap().unwrap();
        *held(&fake.now) = at("2027-04-01T10:00:00Z");
        assert!(service.recognize(&token).await.unwrap().is_some());
        *held(&fake.now) = at("2027-06-29T10:00:00Z");
        assert!(
            service.recognize(&token).await.unwrap().is_some(),
            "it was used in between"
        );
        *held(&fake.now) = at("2027-09-27T10:00:00Z");
        assert!(service.view().await.unwrap().devices.is_empty());
        assert!(service.recognize(&token).await.unwrap().is_none());
        assert!(held(&fake.devices).is_empty());
    }

    #[tokio::test]
    async fn turning_remote_access_off_takes_the_invitation_back() {
        let (_, service) = turned_on().await;
        service.invite("iPhone").await.unwrap();
        let off = RemoteChanges {
            enabled: Some(false),
            ..Default::default()
        };
        service.change(off).await.unwrap();
        assert_eq!(service.pair("ABCDEFGH").await.unwrap(), Err(Refused::Over));
    }
}
