//! Paired devices.

use anyhow::Result;
use async_trait::async_trait;
use friday_domain::Timestamp;
use friday_domain::devices::{Device, DeviceId, DeviceName, DeviceRepository, TokenHash};
use rusqlite::{OptionalExtension, Row, params};

use super::{Database, read, timestamp};

const COLUMNS: &str = "id, name, paired_at, last_seen,
    EXISTS (SELECT 1 FROM push_subscriptions WHERE device_id = devices.id)";

fn device(row: &Row<'_>) -> rusqlite::Result<Device> {
    Ok(Device {
        id: read(row.get(0)?, DeviceId::parse)?,
        name: read(row.get(1)?, DeviceName::new)?,
        paired_at: timestamp(row.get(2)?)?,
        last_seen: timestamp(row.get(3)?)?,
        is_notified: row.get(4)?,
    })
}

#[async_trait]
impl DeviceRepository for Database {
    async fn list(&self) -> Result<Vec<Device>> {
        let db = self.db();
        let mut statement = db.prepare(&format!("SELECT {COLUMNS} FROM devices ORDER BY name"))?;
        let devices = statement.query_map([], device)?;
        Ok(devices.collect::<rusqlite::Result<_>>()?)
    }

    async fn find(&self, token: &TokenHash) -> Result<Option<Device>> {
        let sql = format!("SELECT {COLUMNS} FROM devices WHERE token_hash = ?1");
        Ok(self.db().query_row(&sql, [&token.0], device).optional()?)
    }

    async fn add(&self, device: &Device, token: &TokenHash) -> Result<()> {
        self.db().execute(
            "INSERT INTO devices (id, name, token_hash, paired_at, last_seen) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                device.id.to_string(),
                device.name.as_str(),
                token.0,
                device.paired_at.to_string(),
                device.last_seen.to_string(),
            ],
        )?;
        Ok(())
    }

    async fn seen(&self, id: DeviceId, at: Timestamp) -> Result<()> {
        self.db().execute(
            "UPDATE devices SET last_seen = ?2 WHERE id = ?1",
            params![id.to_string(), at.to_string()],
        )?;
        Ok(())
    }

    async fn delete(&self, id: DeviceId) -> Result<()> {
        self.db()
            .execute("DELETE FROM devices WHERE id = ?1", [id.to_string()])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn devices_are_found_by_their_token_and_leave_nothing_behind() {
        let database = Database::open_in_memory().unwrap();
        let now = Timestamp::parse("2027-01-12T10:00:00Z").unwrap();
        let phone = Device::pair(DeviceName::new("iPhone").unwrap(), now);
        let token = TokenHash("abc".into());
        database.add(&phone, &token).await.unwrap();
        assert_eq!(database.find(&token).await.unwrap().as_ref(), Some(&phone));
        assert_eq!(database.find(&TokenHash("abd".into())).await.unwrap(), None);
        let twin = Device::pair(DeviceName::new("IPHONE").unwrap(), now);
        assert!(database.add(&twin, &TokenHash("x".into())).await.is_err());

        let later = Timestamp::parse("2027-01-13T10:00:00Z").unwrap();
        database.seen(phone.id, later).await.unwrap();
        assert_eq!(DeviceRepository::list(&database).await.unwrap()[0].last_seen, later);
        database.delete(phone.id).await.unwrap();
        assert_eq!(database.find(&token).await.unwrap(), None);
    }
}
