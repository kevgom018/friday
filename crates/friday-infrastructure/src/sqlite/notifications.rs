//! Which devices want notifications, and where those go.

use anyhow::{Context, Result};
use async_trait::async_trait;
use friday_domain::devices::DeviceId;
use friday_domain::notifications::{PushAddress, Subscription, SubscriptionRepository};
use rusqlite::{OptionalExtension, Row, params};

use super::{Database, read};

const SELECT: &str = "SELECT device_id, address, key, secret FROM push_subscriptions";

fn subscription(row: &Row<'_>) -> rusqlite::Result<Subscription> {
    let address: String = row.get(1)?;
    Ok(Subscription {
        device: read(row.get(0)?, DeviceId::parse)?,
        // It was checked when the device gave it. In a test it's one on this computer.
        address: read(address.clone(), |text| PushAddress::parse(text, Some(&address)))?,
        key: row.get(2)?,
        secret: row.get(3)?,
    })
}

#[async_trait]
impl SubscriptionRepository for Database {
    async fn list(&self) -> Result<Vec<Subscription>> {
        let db = self.db();
        let mut statement = db.prepare(SELECT)?;
        let found = statement.query_map([], subscription)?;
        Ok(found.collect::<rusqlite::Result<_>>()?)
    }

    async fn of(&self, device: DeviceId) -> Result<Option<Subscription>> {
        let sql = format!("{SELECT} WHERE device_id = ?1");
        Ok(self
            .db()
            .query_row(&sql, [device.to_string()], subscription)
            .optional()?)
    }

    async fn save(&self, subscription: &Subscription) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "INSERT OR REPLACE INTO push_subscriptions (device_id, address, key, secret) VALUES (?1, ?2, ?3, ?4)",
                params![
                    subscription.device.to_string(),
                    subscription.address.as_str(),
                    subscription.key,
                    subscription.secret,
                ],
            )
            .context("the device isn't paired any more")?;
            Ok(())
        })
    }

    async fn delete(&self, device: DeviceId) -> Result<()> {
        self.db().execute(
            "DELETE FROM push_subscriptions WHERE device_id = ?1",
            [device.to_string()],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use friday_domain::Timestamp;
    use friday_domain::devices::{Device, DeviceName, DeviceRepository, TokenHash};

    use super::*;

    #[tokio::test]
    async fn a_subscription_goes_with_its_device() {
        let database = Database::open_in_memory().unwrap();
        let now = Timestamp::parse("2027-01-12T10:00:00Z").unwrap();
        let mut phones = Vec::new();
        for name in ["iPhone", "iPad"] {
            let phone = Device::pair(DeviceName::new(name).unwrap(), now);
            database.add(&phone, &TokenHash(name.into())).await.unwrap();
            phones.push(phone.id);
        }
        let at = |device, path: &str| Subscription {
            device,
            address: PushAddress::parse(&format!("https://web.push.apple.com/{path}"), None).unwrap(),
            key: "key".into(),
            secret: "secret".into(),
        };
        let all = async || SubscriptionRepository::list(&database).await.unwrap();
        database.save(&at(phones[0], "a")).await.unwrap();
        database.save(&at(phones[0], "b")).await.unwrap();
        assert!(all().await == [at(phones[0], "b")], "each device has one");
        assert!(
            database
                .find(&TokenHash("iPhone".into()))
                .await
                .unwrap()
                .unwrap()
                .is_notified
        );
        // The same phone, paired under another name.
        database.save(&at(phones[1], "b")).await.unwrap();
        assert!(all().await == [at(phones[1], "b")]);

        DeviceRepository::delete(&database, phones[1]).await.unwrap();
        assert!(all().await.is_empty());
        assert!(database.save(&at(phones[1], "c")).await.is_err(), "it was revoked");
    }
}
