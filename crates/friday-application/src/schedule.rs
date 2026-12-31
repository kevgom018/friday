//! Use cases for the schedule: events and weekly routines.

use std::sync::Arc;

use anyhow::{Context, Result, bail};
use chrono::Duration;
use friday_domain::conversations::PrivateSources;
use friday_domain::events::DomainEvent;
use friday_domain::schedule::{
    CalendarEvent, CalendarEventChanges, EventId, EventRepository, Routine, RoutineChanges, RoutineId,
    RoutineRepository, TimeSpan,
};

use crate::ports::{Clock, EventPublisher};
use crate::time::{local_midnight, parse_local_datetime};

pub const MAX_SCHEDULE_DAYS: u32 = 62;
const DEFAULT_DAYS: u32 = 7;

pub struct ScheduleService {
    calendar: Arc<dyn EventRepository>,
    routines: Arc<dyn RoutineRepository>,
    events: Arc<dyn EventPublisher>,
    clock: Arc<dyn Clock>,
}

pub struct Schedule {
    pub events: Vec<CalendarEvent>,
    /// The active ones.
    pub routines: Vec<Routine>,
}

impl ScheduleService {
    pub fn new(
        calendar: Arc<dyn EventRepository>,
        routines: Arc<dyn RoutineRepository>,
        events: Arc<dyn EventPublisher>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            calendar,
            routines,
            events,
            clock,
        }
    }

    /// Events in the `days` (default 7) from `from` (default today), plus active routines.
    pub async fn list(&self, from: Option<&str>, days: Option<u32>, include_cancelled: bool) -> Result<Schedule> {
        let from = match from {
            Some(from) => parse_local_datetime(from)?,
            None => local_midnight(self.clock.now().instant()),
        };
        let days = days.unwrap_or(DEFAULT_DAYS);
        if days == 0 || days > MAX_SCHEDULE_DAYS {
            bail!("days must be between 1 and {MAX_SCHEDULE_DAYS}");
        }
        let window = TimeSpan::new(from, from + Duration::days(i64::from(days)))?;
        Ok(Schedule {
            events: self.calendar.list(window, include_cancelled).await?,
            routines: self.routines.list(false).await?,
        })
    }

    pub async fn resolve_event(&self, given: &str) -> Result<EventId> {
        match self.calendar.ids_starting_with(&crate::prefix("event", given)?).await?[..] {
            [id] => Ok(id),
            [] => bail!("no event `{given}`"),
            _ => bail!("`{given}` matches more than one event; give more of the id"),
        }
    }

    pub async fn resolve_routine(&self, given: &str) -> Result<RoutineId> {
        match self
            .routines
            .ids_starting_with(&crate::prefix("routine", given)?)
            .await?[..]
        {
            [id] => Ok(id),
            [] => bail!("no routine `{given}`"),
            _ => bail!("`{given}` matches more than one routine; give more of the id"),
        }
    }

    pub async fn create_event(&self, changes: CalendarEventChanges) -> Result<CalendarEvent> {
        let event = CalendarEvent::create(changes)?;
        self.calendar.add(&event, self.clock.now()).await?;
        self.events.publish(DomainEvent::EventSaved(event.clone()));
        Ok(event)
    }

    pub async fn edit_event(&self, id: EventId, changes: CalendarEventChanges) -> Result<CalendarEvent> {
        let event = self
            .calendar
            .update(id, self.clock.now(), &mut |event| event.edit(changes.clone()))
            .await?
            .with_context(|| format!("no event `{id}`"))?;
        self.events.publish(DomainEvent::EventSaved(event.clone()));
        Ok(event)
    }

    /// Whose private content an event may hold.
    pub async fn private_in_event(&self, id: &str) -> Result<PrivateSources> {
        let event = self.calendar.find(self.resolve_event(id).await?).await?;
        Ok(event.map(|event| event.private()).unwrap_or_default())
    }

    /// The event as it would be saved, if that takes up time that it doesn't take up now.
    pub async fn takes_time_anew(
        &self,
        id: Option<EventId>,
        changes: &CalendarEventChanges,
    ) -> Result<Option<CalendarEvent>> {
        let Some(id) = id else {
            return Ok(Some(CalendarEvent::create(changes.clone())?));
        };
        let now = self
            .calendar
            .find(id)
            .await?
            .with_context(|| format!("no event `{id}`"))?;
        let mut then = now.clone();
        then.edit(changes.clone())?;
        let same = then.span == now.span && then.availability() == now.availability();
        Ok((!same).then_some(then))
    }

    pub async fn create_routine(&self, changes: RoutineChanges) -> Result<Routine> {
        let routine = Routine::create(changes)?;
        self.routines.add(&routine, self.clock.now()).await?;
        self.events.publish(DomainEvent::RoutineSaved(routine.clone()));
        Ok(routine)
    }

    pub async fn edit_routine(&self, id: RoutineId, changes: RoutineChanges) -> Result<Routine> {
        let routine = self
            .routines
            .update(id, self.clock.now(), &mut |routine| {
                routine.edit(changes.clone());
                Ok(())
            })
            .await?
            .with_context(|| format!("no routine `{id}`"))?;
        self.events.publish(DomainEvent::RoutineSaved(routine.clone()));
        Ok(routine)
    }
}
