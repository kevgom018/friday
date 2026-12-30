//! Use cases for settings: read, edit, and write a first annotated file.

use std::sync::Arc;

use anyhow::Result;
use friday_domain::events::DomainEvent;
use friday_domain::settings::{Settings, SettingsChanges, SettingsRepository};

use crate::ports::EventPublisher;

pub struct SettingsService {
    settings: Arc<dyn SettingsRepository>,
    events: Arc<dyn EventPublisher>,
}

impl SettingsService {
    pub fn new(settings: Arc<dyn SettingsRepository>, events: Arc<dyn EventPublisher>) -> Self {
        Self { settings, events }
    }

    pub async fn load(&self) -> Result<Settings> {
        self.settings.load().await
    }

    pub async fn edit(&self, changes: &SettingsChanges) -> Result<Settings> {
        let settings = self.settings.edit(changes).await?;
        self.events.publish(DomainEvent::SettingsChanged);
        Ok(settings)
    }

    pub async fn create_example(&self) -> Result<bool> {
        let created = self.settings.create_example().await?;
        if created {
            self.events.publish(DomainEvent::SettingsChanged);
        }
        Ok(created)
    }

    pub fn location(&self) -> String {
        self.settings.location()
    }

    pub fn exists(&self) -> bool {
        self.settings.exists()
    }
}
