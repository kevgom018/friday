//! Use cases for notifications: a device asks for them, and gets one when an approval has waited for a
//! while. The rules are in `friday_domain::notifications`.
//!
//! What waits is only in memory, and so is this. If Friday stops, nothing waits any more, and nobody
//! is told about it.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use friday_domain::devices::{DeviceId, RemoteSettings};
use friday_domain::events::DomainEvent;
use friday_domain::notifications::{Notification, Patience, PushAddress, Subscription, SubscriptionRepository};
use tokio::time::sleep;

use crate::approvals::ApprovalService;
use crate::devices::{DeviceService, Visitor};
use crate::ports::EventPublisher;

/// The pauses before each try. The computer may have woken up a moment ago, without a network yet.
const TRIES: [Duration; 3] = [Duration::ZERO, Duration::from_secs(5), Duration::from_secs(30)];

#[derive(Debug, PartialEq, Eq)]
pub enum Delivery {
    Done,
    /// The device doesn't take them any more, and won't again at this address.
    Gone,
}

/// Brings notifications to devices, through the service of whoever made them.
#[async_trait]
pub trait PushService: Send + Sync {
    /// The public half of the key that Friday signs with. The device gives it to its push service, which
    /// then takes notifications from nobody else.
    async fn key(&self, settings: &RemoteSettings) -> Result<String>;
    async fn send(&self, settings: &RemoteSettings, to: &Subscription, what: Notification) -> Result<Delivery>;
}

/// What a device gives to get notifications.
pub struct Wish {
    pub address: String,
    pub key: String,
    pub secret: String,
}

/// What a device needs to know about its notifications.
pub struct Offer {
    pub key: String,
    /// Where they go now, if anywhere.
    pub address: Option<PushAddress>,
}

pub struct NotificationService {
    subscriptions: Arc<dyn SubscriptionRepository>,
    push: Arc<dyn PushService>,
    devices: Arc<DeviceService>,
    approvals: Arc<ApprovalService>,
    events: Arc<dyn EventPublisher>,
}

impl NotificationService {
    pub fn new(
        subscriptions: Arc<dyn SubscriptionRepository>,
        push: Arc<dyn PushService>,
        devices: Arc<DeviceService>,
        approvals: Arc<ApprovalService>,
        events: Arc<dyn EventPublisher>,
    ) -> Self {
        Self {
            subscriptions,
            push,
            devices,
            approvals,
            events,
        }
    }

    pub async fn offer(&self, visitor: &Visitor) -> Result<Offer> {
        let subscription = self.subscriptions.of(visitor.device.id).await?;
        Ok(Offer {
            key: self.push.key(&self.devices.settings().await?).await?,
            address: subscription.map(|subscription| subscription.address),
        })
    }

    /// Sends the first notification, and remembers the address only if that worked. So the user sees at
    /// once whether they arrive.
    pub async fn turn_on(&self, visitor: &Visitor, wish: Wish) -> Result<()> {
        let settings = self.devices.settings().await?;
        let subscription = Subscription {
            device: visitor.device.id,
            address: PushAddress::parse(&wish.address, settings.test_push_server.as_deref())?,
            key: wish.key,
            secret: wish.secret,
        };
        match self.push.send(&settings, &subscription, Notification::Welcome).await? {
            Delivery::Done => {}
            Delivery::Gone => bail!("the push service doesn't know this device"),
        }
        self.subscriptions.save(&subscription).await?;
        self.events.publish(DomainEvent::DevicesChanged);
        Ok(())
    }

    pub async fn turn_off(&self, device: DeviceId) -> Result<()> {
        self.subscriptions.delete(device).await?;
        self.events.publish(DomainEvent::DevicesChanged);
        Ok(())
    }

    /// Tells the devices about approvals that wait, for as long as the daemon runs.
    pub async fn keep_notifying(self: Arc<Self>) {
        if let Err(err) = self.get_ready().await {
            tracing::warn!("devices may not get notifications: {err:#}");
        }
        let mut patience = Patience::default();
        loop {
            let wait = self.devices.settings().await.unwrap_or_default().notify_after_seconds;
            let waiting: Vec<_> = self.approvals.list().iter().map(|approval| approval.id).collect();
            let (is_due, next) = patience.look(&waiting, Instant::now(), Duration::from_secs(wait.into()));
            if is_due {
                let service = self.clone();
                tokio::spawn(async move {
                    if let Err(err) = service.tell().await {
                        tracing::warn!("couldn't notify the devices: {err:#}");
                    }
                });
            }
            tokio::select! {
                () = self.approvals.asked() => {}
                () = sleep(next.unwrap_or_default()), if next.is_some() => {}
            }
        }
    }

    /// macOS may ask whether Friday may read her key. It should do so when she starts and the user is
    /// there, not when they're out with their phone.
    async fn get_ready(&self) -> Result<()> {
        if !self.subscriptions.list().await?.is_empty() {
            self.push.key(&self.devices.settings().await?).await?;
        }
        Ok(())
    }

    async fn tell(&self) -> Result<()> {
        let mut done = HashSet::new();
        let mut problem = None;
        for pause in TRIES {
            sleep(pause).await;
            // Whether that's still so, and who's still allowed to know.
            if self.approvals.list().is_empty() {
                return Ok(());
            }
            let view = self.devices.view().await?;
            if !view.settings.enabled {
                return Ok(());
            }
            problem = None;
            for subscription in self.subscriptions.list().await? {
                let device = subscription.device;
                let is_paired = view.devices.iter().any(|(paired, _)| paired.id == device);
                if !is_paired || done.contains(&device) {
                    continue;
                }
                match self
                    .push
                    .send(&view.settings, &subscription, Notification::Needed)
                    .await
                {
                    Ok(Delivery::Done) => drop(done.insert(device)),
                    Ok(Delivery::Gone) => {
                        tracing::info!("a device doesn't take notifications any more");
                        self.turn_off(device).await?;
                    }
                    Err(err) => problem = Some(err),
                }
            }
            if problem.is_none() {
                return Ok(());
            }
        }
        match problem {
            Some(err) => Err(err).context("gave up after a few tries"),
            None => Ok(()),
        }
    }
}
