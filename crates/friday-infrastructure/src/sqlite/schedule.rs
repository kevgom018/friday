//! Calendar events and routines.

use anyhow::Result;
use async_trait::async_trait;
use chrono::{DateTime, SecondsFormat, Utc};
use friday_domain::Timestamp;
use friday_domain::schedule::{
    Availability, CalendarEvent, CalendarEventState, ClockTime, EventDetails, EventId, EventRepository, EventStatus,
    Routine, RoutineId, RoutineKind, RoutineRepository, RoutineState, TimeSpan, Weekdays,
};
use friday_domain::work::{Edit, Origin, Reconcile};
use rusqlite::{Connection, OptionalExtension, Row, params};

use super::{Database, private, read, read_optional, timestamp, title};

const EVENT_COLUMNS: &str = "id, title, starts_at, ends_at, all_day, location, notes, status, source, external_id, \
                             description, link, gone, shown_as, availability, private_sources, calendar";
const ROUTINE_COLUMNS: &str = "id, title, kind, days, start_time, end_time, active, notes, private_sources";

fn utc(instant: DateTime<Utc>) -> String {
    instant.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn event_row(row: &Row<'_>) -> rusqlite::Result<CalendarEvent> {
    let (start, end) = (timestamp(row.get(2)?)?, timestamp(row.get(3)?)?);
    Ok(CalendarEvent::restore(CalendarEventState {
        id: read(row.get(0)?, EventId::parse)?,
        title: title(row.get(1)?)?,
        span: read(String::new(), |_| TimeSpan::new(start.instant(), end.instant()))?,
        all_day: row.get(4)?,
        location: row.get(5)?,
        notes: row.get(6)?,
        status: read(row.get(7)?, EventStatus::parse)?,
        origin: Origin {
            source: row.get(8)?,
            external_id: row.get(9)?,
        },
        details: EventDetails {
            description: row.get(10)?,
            link: row.get(11)?,
            gone: row.get(12)?,
            availability: read(row.get(13)?, Availability::parse)?,
            calendar: row.get(16)?,
        },
        availability: read_optional(row.get(14)?, Availability::parse)?,
        private: private(row.get(15)?),
    }))
}

fn routine_row(row: &Row<'_>) -> rusqlite::Result<Routine> {
    Ok(Routine::restore(RoutineState {
        id: read(row.get(0)?, RoutineId::parse)?,
        title: title(row.get(1)?)?,
        kind: read(row.get(2)?, RoutineKind::parse)?,
        days: read(row.get(3)?, |days| Weekdays::new(days.split(',')))?,
        start: read(row.get(4)?, ClockTime::parse)?,
        end: read(row.get(5)?, ClockTime::parse)?,
        active: row.get(6)?,
        notes: row.get(7)?,
        private: private(row.get(8)?),
    }))
}

fn find_event(db: &Connection, id: EventId) -> Result<Option<CalendarEvent>> {
    let sql = format!("SELECT {EVENT_COLUMNS} FROM events WHERE id = ?1");
    Ok(db.query_row(&sql, [id.to_string()], event_row).optional()?)
}

fn save_event(db: &Connection, event: &CalendarEvent, now: Timestamp) -> Result<()> {
    db.execute(
        "INSERT INTO events (id, title, starts_at, ends_at, all_day, location, notes, status, source,
                             external_id, created_at, updated_at, description, link, gone, shown_as,
                             availability, private_sources, calendar)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)
         ON CONFLICT (id) DO UPDATE SET title = ?2, starts_at = ?3, ends_at = ?4, all_day = ?5,
             location = ?6, notes = ?7, status = ?8, updated_at = ?11, description = ?12, link = ?13,
             gone = ?14, shown_as = ?15, availability = ?16, private_sources = ?17, calendar = ?18",
        params![
            event.id.to_string(),
            event.title.as_str(),
            utc(event.span.start()),
            utc(event.span.end()),
            event.all_day,
            event.location,
            event.notes,
            event.status.as_str(),
            event.origin.source,
            event.origin.external_id,
            now.to_string(),
            event.details.description,
            event.details.link,
            event.details.gone,
            event.details.availability.as_str(),
            event.availability.map(Availability::as_str),
            event.private.to_string(),
            event.details.calendar,
        ],
    )?;
    Ok(())
}

fn imported(db: &Connection, source: &str) -> Result<Vec<CalendarEvent>> {
    let sql = format!("SELECT {EVENT_COLUMNS} FROM events WHERE source = ?1 AND external_id IS NOT NULL");
    let mut statement = db.prepare(&sql)?;
    let rows = statement.query_map([source], event_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn find_routine(db: &Connection, id: RoutineId) -> Result<Option<Routine>> {
    let sql = format!("SELECT {ROUTINE_COLUMNS} FROM routines WHERE id = ?1");
    Ok(db.query_row(&sql, [id.to_string()], routine_row).optional()?)
}

fn save_routine(db: &Connection, routine: &Routine, now: Timestamp) -> Result<()> {
    db.execute(
        "INSERT INTO routines (id, title, kind, days, start_time, end_time, active, notes, created_at, updated_at,
                               private_sources)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9, ?10)
         ON CONFLICT (id) DO UPDATE SET title = ?2, kind = ?3, days = ?4, start_time = ?5, end_time = ?6,
             active = ?7, notes = ?8, updated_at = ?9, private_sources = ?10",
        params![
            routine.id.to_string(),
            routine.title.as_str(),
            routine.kind.as_str(),
            routine.days.as_slice().join(","),
            routine.start.to_string(),
            routine.end.to_string(),
            routine.active,
            routine.notes,
            now.to_string(),
            routine.private.to_string(),
        ],
    )?;
    Ok(())
}

#[async_trait]
impl EventRepository for Database {
    async fn add(&self, event: &CalendarEvent, now: Timestamp) -> Result<()> {
        save_event(&self.db(), event, now)
    }

    async fn find(&self, id: EventId) -> Result<Option<CalendarEvent>> {
        find_event(&self.db(), id)
    }

    async fn ids_starting_with(&self, prefix: &str) -> Result<Vec<EventId>> {
        let ids = Database::ids_starting_with(self, "events", prefix)?;
        ids.iter().map(|id| EventId::parse(id)).collect()
    }

    async fn list(&self, window: TimeSpan, include_cancelled: bool) -> Result<Vec<CalendarEvent>> {
        let sql = format!(
            "SELECT {EVENT_COLUMNS} FROM events
             WHERE starts_at < ?2 AND ends_at > ?1 AND (?3 OR (status = 'confirmed' AND NOT gone))
             ORDER BY starts_at, ends_at"
        );
        let db = self.db();
        let mut statement = db.prepare(&sql)?;
        let rows = statement.query_map(
            params![utc(window.start()), utc(window.end()), include_cancelled],
            event_row,
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    async fn update(
        &self,
        id: EventId,
        now: Timestamp,
        edit: Edit<'_, CalendarEvent>,
    ) -> Result<Option<CalendarEvent>> {
        self.write(|tx| {
            let Some(mut event) = find_event(tx, id)? else {
                return Ok(None);
            };
            edit(&mut event)?;
            save_event(tx, &event, now)?;
            Ok(Some(event))
        })
    }

    async fn import(&self, source: &str, now: Timestamp, reconcile: Reconcile<'_, CalendarEvent>) -> Result<usize> {
        self.write(|tx| {
            let changed = reconcile(imported(tx, source)?);
            for event in &changed {
                save_event(tx, event, now)?;
            }
            Ok(changed.len())
        })
    }

    async fn imported(&self, source: &str) -> Result<Vec<CalendarEvent>> {
        imported(&self.db(), source)
    }

    async fn forget(&self, source: &str) -> Result<usize> {
        let sql = "DELETE FROM events WHERE source = ?1 AND external_id IS NOT NULL";
        Ok(self.db().execute(sql, [source])?)
    }
}

#[async_trait]
impl RoutineRepository for Database {
    async fn add(&self, routine: &Routine, now: Timestamp) -> Result<()> {
        save_routine(&self.db(), routine, now)
    }

    async fn find(&self, id: RoutineId) -> Result<Option<Routine>> {
        find_routine(&self.db(), id)
    }

    async fn ids_starting_with(&self, prefix: &str) -> Result<Vec<RoutineId>> {
        let ids = Database::ids_starting_with(self, "routines", prefix)?;
        ids.iter().map(|id| RoutineId::parse(id)).collect()
    }

    async fn list(&self, include_inactive: bool) -> Result<Vec<Routine>> {
        let sql = format!(
            "SELECT {ROUTINE_COLUMNS} FROM routines WHERE ?1 OR active = 1 ORDER BY active DESC, start_time, title"
        );
        let db = self.db();
        let mut statement = db.prepare(&sql)?;
        let rows = statement.query_map([include_inactive], routine_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    async fn update(&self, id: RoutineId, now: Timestamp, edit: Edit<'_, Routine>) -> Result<Option<Routine>> {
        self.write(|tx| {
            let Some(mut routine) = find_routine(tx, id)? else {
                return Ok(None);
            };
            edit(&mut routine)?;
            save_routine(tx, &routine, now)?;
            Ok(Some(routine))
        })
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;
    use friday_domain::Title;
    use friday_domain::schedule::{CalendarEventChanges, EventImport, ImportedEvent, RoutineChanges, reconcile_events};

    use super::*;

    fn now() -> Timestamp {
        Timestamp::parse("2027-01-01T00:00:00Z").unwrap()
    }

    fn hour(hour: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2027, 1, 15, hour, 0, 0).unwrap()
    }

    #[tokio::test]
    async fn events_are_listed_by_overlap() {
        let database = Database::open_in_memory().unwrap();
        let exam = CalendarEvent::create(CalendarEventChanges {
            title: Some(Title::new("Calculus exam").unwrap()),
            start: Some(hour(9)),
            ..Default::default()
        })
        .unwrap();
        EventRepository::add(&database, &exam, now()).await.unwrap();
        let count = async |from, to, cancelled| {
            let window = TimeSpan::new(hour(from), hour(to)).unwrap();
            EventRepository::list(&database, window, cancelled).await.unwrap().len()
        };
        assert_eq!(count(0, 23, false).await, 1);
        assert_eq!(count(9, 10, false).await, 1);
        assert_eq!(count(10, 23, false).await, 0);

        let cancel = &mut |event: &mut CalendarEvent| {
            event.edit(CalendarEventChanges {
                status: Some(EventStatus::Cancelled),
                ..Default::default()
            })
        };
        EventRepository::update(&database, exam.id, now(), cancel)
            .await
            .unwrap();
        assert_eq!(count(0, 23, false).await, 0);
        assert_eq!(count(0, 23, true).await, 1);
    }

    #[tokio::test]
    async fn imported_events_are_saved_once_and_hidden_when_they_are_gone() {
        let database = Database::open_in_memory().unwrap();
        let day = TimeSpan::new(hour(0), hour(23)).unwrap();
        let meeting = ImportedEvent {
            external_id: "event:1".into(),
            title: Title::new("Meeting").unwrap(),
            span: TimeSpan::new(hour(9), hour(10)).unwrap(),
            all_day: false,
            location: Some("Room 2".into()),
            description: Some("Bring the form".into()),
            link: Some("https://calendar.example/1".into()),
            availability: Availability::Free,
            calendar: Some("me".into()),
        };
        let import = async |events: Vec<ImportedEvent>| {
            let found = EventImport {
                events,
                complete: true,
                ..Default::default()
            };
            let reconcile = &mut |here| reconcile_events("google", here, &found, day);
            EventRepository::import(&database, "google", now(), reconcile)
                .await
                .unwrap()
        };
        let list = async |cancelled| EventRepository::list(&database, day, cancelled).await.unwrap();
        assert_eq!(import(vec![meeting.clone()]).await, 1);
        assert_eq!(import(vec![meeting]).await, 0);
        let saved = list(false).await.remove(0);
        assert_eq!(saved.details.description.as_deref(), Some("Bring the form"));
        assert_eq!(saved.availability(), Availability::Free);
        let busy = &mut |event: &mut CalendarEvent| {
            event.edit(CalendarEventChanges {
                availability: friday_domain::Change::Set(Availability::Busy),
                ..Default::default()
            })
        };
        let set = EventRepository::update(&database, saved.id, now(), busy).await.unwrap();
        assert_eq!(set.as_ref(), Some(&list(false).await[0]));
        assert_eq!(set.unwrap().availability(), Availability::Busy);
        assert_eq!(import(vec![]).await, 1);
        assert!(list(false).await.is_empty());
        assert!(list(true).await[0].details.gone);
    }

    #[tokio::test]
    async fn routines_round_trip_and_deactivate() {
        let database = Database::open_in_memory().unwrap();
        let sleep = Routine::create(RoutineChanges {
            title: Some(Title::new("Sleep").unwrap()),
            kind: Some(RoutineKind::Sleep),
            days: Some(Weekdays::new(["sun", "mon"]).unwrap()),
            start: Some(ClockTime::parse("23:00").unwrap()),
            end: Some(ClockTime::parse("7:00").unwrap()),
            ..Default::default()
        })
        .unwrap();
        RoutineRepository::add(&database, &sleep, now()).await.unwrap();
        assert_eq!(
            RoutineRepository::find(&database, sleep.id).await.unwrap(),
            Some(sleep.clone())
        );
        let stop = &mut |routine: &mut Routine| {
            routine.edit(RoutineChanges {
                active: Some(false),
                ..Default::default()
            });
            Ok(())
        };
        RoutineRepository::update(&database, sleep.id, now(), stop)
            .await
            .unwrap();
        assert!(RoutineRepository::list(&database, false).await.unwrap().is_empty());
        assert_eq!(RoutineRepository::list(&database, true).await.unwrap().len(), 1);
    }
}
