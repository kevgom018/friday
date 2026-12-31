//! Going on with an account whose events were copied before Friday knew about its calendars, on a
//! real database.

mod common;

use std::sync::{Arc, Mutex};

use common::{NoEvents, Planner, at, span};
use friday_application::imports::ImportService;
use friday_application::ports::{AccountItems, FoundItems, MissingEvent, Whereabouts};
use friday_domain::integrations::{Account, FoundCalendar, Integration};
use friday_domain::schedule::{Availability, CalendarEvent, EventImport, EventRepository, ImportedEvent, TimeSpan};
use friday_domain::work::ImportWindow;
use friday_domain::{Change, Title};

/// The user's own calendar, their classes, and one that they hid.
#[derive(Default)]
struct Google {
    before: bool,
    events: Vec<(&'static str, &'static str)>,
    listed: Vec<&'static str>,
    held_back: Vec<&'static str>,
    asked: Mutex<Vec<String>>,
}

fn event(id: &str, calendar: Option<&str>) -> ImportedEvent {
    ImportedEvent {
        external_id: format!("event:{id}"),
        title: Title::new(id).unwrap(),
        span: span(12, 10, 11),
        all_day: false,
        location: None,
        description: None,
        link: None,
        availability: Availability::Busy,
        calendar: calendar.map(str::to_string),
    }
}

#[async_trait::async_trait]
impl AccountItems for Google {
    async fn fetch(&self, _window: ImportWindow, chosen: Option<&[String]>) -> anyhow::Result<FoundItems> {
        let is_read = |calendar: &str| chosen.is_none_or(|ids| ids.iter().any(|id| id == calendar));
        let shown = self.events.iter().filter(|(_, calendar)| is_read(calendar));
        let calendars = self.listed.iter().map(|id| FoundCalendar {
            id: id.to_string(),
            name: id.to_uppercase(),
            main: id.starts_with("me") && is_read(id),
            busy_only: is_read(id).then_some(false),
        });
        Ok(FoundItems {
            events: EventImport {
                events: shown
                    .map(|(id, calendar)| event(id, (!self.before).then_some(calendar)))
                    .collect(),
                complete: true,
                ..Default::default()
            },
            calendars: (!self.before).then(|| calendars.collect()),
            ..Default::default()
        })
    }

    async fn look_for(&self, missing: &[MissingEvent], _: &[String]) -> anyhow::Result<Vec<Whereabouts>> {
        let answer = |event: &MissingEvent| {
            let id = event.external_id.trim_start_matches("event:");
            self.asked.lock().unwrap().push(id.to_string());
            match self.held_back.contains(&id) {
                true => Whereabouts::HeldBack,
                false => Whereabouts::Gone,
            }
        };
        Ok(missing.iter().map(answer).collect())
    }
}

#[tokio::test]
async fn an_update_neither_doubles_events_nor_loses_notes_nor_shows_hidden_calendars() {
    let planner = Planner::new();
    let database = planner.database.clone();
    let imports = ImportService::new(
        database.clone(),
        database.clone(),
        database.clone(),
        Arc::new(NoEvents),
        planner.clock.clone(),
    );
    let mut google = Integration::new(Account::Google.integration());
    let own = [
        ("lunch", "me"),
        ("math", "classes"),
        ("invited", "me"),
        ("cancelled", "me"),
    ];
    let before = Google {
        before: true,
        events: own.to_vec(),
        ..Default::default()
    };
    imports.import(&mut google, &before).await.unwrap();
    assert!(google.calendars.is_empty());
    let here = async || -> Vec<CalendarEvent> {
        let mut all = database.imported("google").await.unwrap();
        all.sort_by_key(|event| event.title.to_string());
        all
    };
    let first = here().await;
    for one in &first {
        let note = &mut |event: &mut CalendarEvent| {
            event.edit(friday_domain::schedule::CalendarEventChanges {
                notes: Change::Set("mine".into()),
                ..Default::default()
            })
        };
        use friday_application::ports::Clock;
        EventRepository::update(&*database, one.id, planner.clock.now(), note)
            .await
            .unwrap();
    }

    let now = Google {
        events: vec![("lunch", "me"), ("math", "classes"), ("holiday", "hidden")],
        listed: vec!["me", "classes", "hidden"],
        held_back: vec!["invited"],
        ..Default::default()
    };
    for _ in 0..2 {
        imports.import(&mut google, &now).await.unwrap();
        assert_eq!(google.chosen_calendars().unwrap(), ["me", "classes"]);
        assert_eq!(google.held_back, 1);
    }
    let after = here().await;
    let ids = |events: &[CalendarEvent]| events.iter().map(|event| event.id).collect::<Vec<_>>();
    assert_eq!(ids(&after), ids(&first), "the same ones, and no others");
    assert!(after.iter().all(|event| event.notes.as_deref() == Some("mine")));
    let gone: Vec<_> = after.iter().filter(|event| event.details.gone).collect();
    assert_eq!(gone.len(), 1);
    assert_eq!(gone[0].title.as_str(), "cancelled");
    let mut asked = now.asked.lock().unwrap().clone();
    asked.sort();
    assert_eq!(asked, ["cancelled", "invited"], "once each");

    // Someone else's account: what was chosen in the last one says nothing about it.
    let other = Google {
        events: vec![("dentist", "me2"), ("party", "friends")],
        listed: vec!["me2", "friends"],
        ..Default::default()
    };
    imports.import(&mut google, &other).await.unwrap();
    assert_eq!(google.chosen_calendars().unwrap(), ["me2"]);
    let window = TimeSpan::new(at(1, 0), at(30, 0)).unwrap();
    let shown = database.list(window, false).await.unwrap();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].title.as_str(), "dentist");
}
