//! Which integrations the user has connected.

use anyhow::Result;
use async_trait::async_trait;
use friday_domain::Timestamp;
use friday_domain::integrations::{Integration, IntegrationName, IntegrationRecord, IntegrationRepository};
use rusqlite::params;

use super::{Database, read, read_optional};

#[async_trait]
impl IntegrationRepository for Database {
    async fn list(&self) -> Result<Vec<Integration>> {
        let db = self.db();
        let mut statement =
            db.prepare("SELECT name, connected, last_refresh, problem FROM integrations ORDER BY name")?;
        let rows = statement.query_map([], |row| {
            Ok(Integration::restore(IntegrationRecord {
                name: read(row.get(0)?, IntegrationName::new)?,
                connected: row.get(1)?,
                last_refresh: read_optional(row.get(2)?, Timestamp::parse)?,
                problem: row.get(3)?,
            }))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    async fn save(&self, integration: &Integration) -> Result<()> {
        self.db().execute(
            "INSERT INTO integrations (name, connected, last_refresh, problem) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (name) DO UPDATE SET connected = excluded.connected,
                 last_refresh = excluded.last_refresh, problem = excluded.problem",
            params![
                integration.name.as_str(),
                integration.connected,
                integration.last_refresh.map(|at| at.to_string()),
                integration.problem,
            ],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn integrations_come_back_as_they_were_saved() {
        let database = Database::open_in_memory().unwrap();
        let mut weather = Integration::new(IntegrationName::new("weather").unwrap());
        database.save(&weather).await.unwrap();
        weather.connect(Timestamp::parse("2027-01-01T00:00:00Z").unwrap());
        weather.failed("gone").unwrap();
        database.save(&weather).await.unwrap();
        assert_eq!(IntegrationRepository::list(&database).await.unwrap(), [weather]);
    }
}
