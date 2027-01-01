//! Which integrations the user has connected.

use anyhow::Result;
use async_trait::async_trait;
use friday_domain::Timestamp;
use friday_domain::integrations::{
    AccountCalendar, Integration, IntegrationName, IntegrationRecord, IntegrationRepository, MailAccount,
};
use rusqlite::{Connection, OptionalExtension, params};

use super::{Database, read, read_optional};

fn calendars(db: &Connection, integration: &str) -> rusqlite::Result<Vec<AccountCalendar>> {
    let sql = "SELECT id, name, chosen, busy_only FROM account_calendars WHERE integration = ?1 ORDER BY place";
    let mut statement = db.prepare_cached(sql)?;
    let rows = statement.query_map([integration], |row| {
        Ok(AccountCalendar {
            id: row.get(0)?,
            name: row.get(1)?,
            chosen: row.get(2)?,
            busy_only: row.get(3)?,
        })
    })?;
    rows.collect()
}

fn mail_account(db: &Connection, integration: &str) -> rusqlite::Result<Option<MailAccount>> {
    let sql = "SELECT id, name, is_outlook FROM mail_account WHERE integration = ?1";
    let mut statement = db.prepare_cached(sql)?;
    let found = statement.query_row([integration], |row| {
        Ok(MailAccount {
            id: row.get(0)?,
            name: row.get(1)?,
            is_outlook: row.get(2)?,
        })
    });
    found.optional()
}

#[async_trait]
impl IntegrationRepository for Database {
    async fn list(&self) -> Result<Vec<Integration>> {
        let db = self.db();
        let mut statement =
            db.prepare("SELECT name, connected, last_refresh, problem, held_back FROM integrations ORDER BY name")?;
        let rows = statement.query_map([], |row| {
            let name: String = row.get(0)?;
            Ok(Integration::restore(IntegrationRecord {
                calendars: calendars(&db, &name)?,
                mail_account: mail_account(&db, &name)?,
                name: read(name, IntegrationName::new)?,
                connected: row.get(1)?,
                last_refresh: read_optional(row.get(2)?, Timestamp::parse)?,
                problem: row.get(3)?,
                held_back: row.get(4)?,
            }))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    async fn save(&self, integration: &Integration) -> Result<()> {
        let name = integration.name.as_str();
        self.write(|tx| {
            tx.execute(
                "INSERT INTO integrations (name, connected, last_refresh, problem, held_back)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (name) DO UPDATE SET connected = excluded.connected,
                     last_refresh = excluded.last_refresh, problem = excluded.problem,
                     held_back = excluded.held_back",
                params![
                    name,
                    integration.connected,
                    integration.last_refresh.map(|at| at.to_string()),
                    integration.problem,
                    integration.held_back,
                ],
            )?;
            tx.execute("DELETE FROM account_calendars WHERE integration = ?1", [name])?;
            for (place, calendar) in integration.calendars.iter().enumerate() {
                // An account that lists one twice shouldn't stop everything.
                tx.execute(
                    "INSERT OR IGNORE INTO account_calendars (integration, id, place, name, chosen, busy_only)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        name,
                        calendar.id,
                        place as i64,
                        calendar.name,
                        calendar.chosen,
                        calendar.busy_only
                    ],
                )?;
            }
            tx.execute("DELETE FROM mail_account WHERE integration = ?1", [name])?;
            if let Some(chosen) = &integration.mail_account {
                tx.execute(
                    "INSERT INTO mail_account (integration, id, name, is_outlook) VALUES (?1, ?2, ?3, ?4)",
                    params![name, chosen.id, chosen.name, chosen.is_outlook],
                )?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use friday_domain::integrations::FoundCalendar;

    use super::*;

    #[tokio::test]
    async fn integrations_come_back_as_they_were_saved() {
        let database = Database::open_in_memory().unwrap();
        let mut weather = Integration::new(IntegrationName::new("weather").unwrap());
        database.save(&weather).await.unwrap();
        weather.connect(Timestamp::parse("2027-01-01T00:00:00Z").unwrap());
        weather.failed("gone").unwrap();
        let found = |id: &str| FoundCalendar {
            id: id.into(),
            name: "Classes".into(),
            main: id == "z",
            busy_only: Some(id == "a"),
        };
        weather.see_calendars(&[found("z"), found("a")], &HashSet::new());
        weather.hold_back(3);
        weather.choose_mail_account(MailAccount {
            id: "a".into(),
            name: "School".into(),
            is_outlook: true,
        });
        database.save(&weather).await.unwrap();
        database.save(&weather).await.unwrap();
        assert_eq!(IntegrationRepository::list(&database).await.unwrap(), [weather.clone()]);
        weather.disconnect();
        database.save(&weather).await.unwrap();
        assert_eq!(IntegrationRepository::list(&database).await.unwrap(), [weather]);
    }
}
