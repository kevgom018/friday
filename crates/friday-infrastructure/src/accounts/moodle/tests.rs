//! Against a pretend Moodle site (`friday-testkit`), with answers shaped like the real ones.

use chrono::{Local, NaiveDate, TimeDelta, Utc};
use friday_testkit::{Script, fake_services};

use super::*;
use crate::accounts::Items;
use crate::accounts::serve::{IMPORT, Reader};

const TOKEN: &str = "0123456789abcdef0123456789abcdef";

struct World {
    script: Script,
    reader: MoodleReader,
}

/// The instant so many days from now, as Moodle writes it.
fn in_days(days: i64) -> i64 {
    (Utc::now() + TimeDelta::days(days)).timestamp()
}

fn day(days: i64) -> NaiveDate {
    Local::now().date_naive() + TimeDelta::days(days)
}

impl World {
    async fn new() -> Self {
        let script = Script::default();
        let port = fake_services(script.clone()).await;
        script.moodle("core_webservice_get_site_info", json!({"userid": 9, "username": "x"}));
        script.moodle(
            "core_enrol_get_users_courses",
            json!([{"id": 3, "shortname": "MATE3032", "fullname": "C&aacute;lculo II", "enddate": 0}]),
        );
        script.moodle(
            "mod_assign_get_assignments",
            json!({"courses": [{"id": 3, "assignments": [
                {"id": 7, "cmid": 70, "name": "Tarea &amp; ensayo", "duedate": in_days(5), "cutoffdate": 0, "nosubmissions": 0,
                 "intro": "<p>Dos p&aacute;ginas.</p><script>alert(1)</script><p>En PDF.</p>"},
                {"id": 8, "cmid": 80, "name": "Sin fecha", "duedate": 0, "cutoffdate": 0},
            ]}], "warnings": []}),
        );
        script.moodle(
            "mod_assign_get_submission_status",
            json!({"lastattempt": {"submission": {"status": "submitted"}, "extensionduedate": null}, "warnings": []}),
        );
        script.moodle(
            "mod_quiz_get_quizzes_by_courses",
            json!({"quizzes": [{"id": 4, "course": 3, "coursemodule": 40, "name": "Quiz 1", "timeclose": in_days(6)}],
                   "warnings": []}),
        );
        script.moodle(
            "core_calendar_get_action_events_by_timesort",
            json!({"events": [
                {"id": 1, "name": "Tarea is due", "modulename": "assign", "timesort": in_days(5)},
                {"id": 2, "name": "Foro is due", "activityname": "Foro", "modulename": "forum", "timesort": in_days(7),
                 "url": "https://moodle.example/mod/forum/view.php?id=5", "course": {"id": 3, "shortname": "MATE3032"}},
            ], "firstid": 1, "lastid": 2}),
        );
        let credential = json!({"site": format!("http://127.0.0.1:{port}/moodle"), "token": TOKEN});
        Self {
            script,
            reader: MoodleReader::new(credential).unwrap(),
        }
    }

    async fn import(&self) -> Result<Items> {
        let input = json!({"from": day(-30).to_string(), "to": day(180).to_string()});
        Ok(serde_json::from_value(self.reader.call(IMPORT, &input).await?)?)
    }

    fn refuse(&self, function: &str, code: &str) {
        let answer = json!({"exception": "moodle_exception", "errorcode": code, "message": "private words"});
        self.script.moodle(function, answer);
    }
}

#[tokio::test]
async fn everything_with_a_due_date_is_found_once() {
    let world = World::new().await;
    let items = world.import().await.unwrap();
    let ids: Vec<_> = items.tasks.iter().map(|task| task.external_id.as_str()).collect();
    assert_eq!(ids, ["assign:7", "assign:8", "quiz:4", "event:2"]);
    let essay = &items.tasks[0];
    assert_eq!(essay.title, "Tarea & ensayo (MATE3032)");
    assert_eq!(essay.submitted, Some(true));
    let text = essay.description.as_deref().unwrap();
    assert!(text.starts_with("Dos páginas.") && text.ends_with("En PDF."), "{text}");
    assert!(!text.contains("alert"), "{text}");
    assert!(
        essay
            .link
            .as_deref()
            .unwrap()
            .ends_with("/moodle/mod/assign/view.php?id=70")
    );
    assert_eq!(essay.due.as_deref().unwrap()[..10], day(5).to_string());
    assert_eq!(items.tasks[1].due, None);
    assert_eq!(items.tasks[3].title, "Foro (MATE3032)");
    // Moodle leaves finished activities out of the calendar, so only these are complete.
    assert_eq!(items.complete_tasks.into_iter().collect::<Vec<_>>(), ["assign", "quiz"]);
}

#[tokio::test]
async fn an_extension_moves_the_due_date() {
    let world = World::new().await;
    let more_time = json!({"lastattempt": {"submission": {"status": "new"}, "extensionduedate": in_days(9)}});
    world.script.moodle("mod_assign_get_submission_status:7", more_time);
    let essay = &world.import().await.unwrap().tasks[0];
    assert_eq!(essay.due.as_deref().unwrap()[..10], day(9).to_string());
    assert_eq!(essay.submitted, Some(false));
}

#[tokio::test]
async fn what_the_site_does_not_offer_is_left_out_and_not_called_gone() {
    let world = World::new().await;
    world.refuse("mod_quiz_get_quizzes_by_courses", "accessexception");
    world.refuse("mod_assign_get_submission_status", "accessexception");
    let course_problem = json!({"courses": [], "warnings": [{"item": "course", "itemid": 3, "warningcode": "1"}]});
    world.script.moodle("mod_assign_get_assignments", course_problem);
    let items = world.import().await.unwrap();
    assert!(items.complete_tasks.is_empty());
    assert_eq!(items.tasks.len(), 1);
}

#[tokio::test]
async fn problems_say_what_to_do_and_quote_nothing() {
    for (function, code, expected) in [
        (
            "core_webservice_get_site_info",
            "invalidtoken",
            "friday integrations connect moodle",
        ),
        ("mod_assign_get_assignments", "sitemaintenance", "maintenance"),
        ("mod_quiz_get_quizzes_by_courses", "some<b>thing", "(somebthing)"),
    ] {
        let world = World::new().await;
        world.refuse(function, code);
        let err = format!("{:#}", world.import().await.unwrap_err());
        assert!(err.contains(expected), "{code}: {err}");
        assert!(!err.contains("private words") && !err.contains(TOKEN), "{err}");
    }
    // An answer that isn't what it should be is a problem too, not an empty list.
    let world = World::new().await;
    world
        .script
        .moodle("core_enrol_get_users_courses", json!("maintenance"));
    assert!(world.import().await.is_err());

    let nobody = json!({"site": "http://127.0.0.1:1", "token": TOKEN});
    let err = MoodleReader::new(nobody)
        .unwrap()
        .call("courses", &json!({}))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("internet connection"), "{err:#}");
}

#[tokio::test]
async fn the_token_stays_out_of_addresses_and_only_reading_functions_are_called() {
    let world = World::new().await;
    world.import().await.unwrap();
    let requests = world.script.moodle_requests();
    assert!(requests.len() >= 6);
    for request in requests {
        let (head, body) = request.split_once('\n').unwrap();
        assert!(!head.contains(TOKEN) && body.contains(TOKEN), "{head}");
        let function = body.split("wsfunction=").nth(1).unwrap().split('&').next().unwrap();
        assert!(function.contains("_get_"), "{function}");
    }
}

#[tokio::test]
async fn courses_assignments_and_grades_are_read_when_asked() {
    let world = World::new().await;
    let courses = world.reader.call("courses", &json!({})).await.unwrap();
    assert_eq!(courses[0]["name"], "Cálculo II");
    let found = world.reader.call("assignments", &json!({"course": 3})).await.unwrap();
    assert_eq!(
        (found[0]["submitted"].clone(), found[1]["due"].clone()),
        (json!(true), json!(null))
    );
    assert!(world.reader.call("assignments", &json!({"course": 99})).await.is_err());
    assert!(world.reader.call("assignments", &json!({})).await.is_err());

    world.script.moodle(
        "gradereport_overview_get_course_grades",
        json!({"grades": [{"courseid": 3, "grade": "91.00", "rawgrade": "91"}], "warnings": []}),
    );
    let totals = world.reader.call("grades", &json!({})).await.unwrap();
    assert_eq!(totals, json!([{"course": 3, "code": "MATE3032", "grade": "91.00"}]));
    world.script.moodle(
        "gradereport_user_get_grade_items",
        json!({"usergrades": [{"gradeitems": [
            {"itemname": "Examen 1", "itemtype": "manual", "gradeformatted": "88.00", "grademax": 100,
             "percentageformatted": "88.00 %", "feedback": "<p>Bien</p>"},
            {"itemname": null, "itemtype": "course", "gradeformatted": "91.00", "grademax": 100},
        ]}], "warnings": []}),
    );
    let items = world.reader.call("grades", &json!({"course": 3})).await.unwrap();
    assert_eq!(
        (&items[0]["feedback"], &items[1]["name"]),
        (&json!("Bien"), &json!("Course total"))
    );
}
