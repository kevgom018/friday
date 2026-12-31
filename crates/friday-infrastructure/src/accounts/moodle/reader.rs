//! What Friday reads from Moodle: courses, assignments, quizzes, other due dates and grades.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use async_trait::async_trait;
use chrono::{DateTime, Local, NaiveDate, NaiveTime, TimeDelta, TimeZone, Utc};
use friday_application::time::{to_due, to_local};
use friday_domain::work::parse_date;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::task::JoinSet;

use super::Site;
use super::client::{Client, Function, NotOffered};
use crate::accounts::items::{Items, TaskItem};
use crate::accounts::serve::{IMPORT, Reader};
use crate::web::text::plain;

const LONGEST_DESCRIPTION: usize = 1500;
/// Whether work was handed in takes one request each, so it's only asked about recent and coming
/// work, this many at most and this many at a time.
const STATUS_DAYS_BACK: i64 = 7;
const MOST_STATUSES: usize = 60;
const AT_ONCE: usize = 4;
/// The most Moodle gives at a time, and how often to ask for more.
const EVENTS_PER_PAGE: usize = 50;
const MOST_PAGES: usize = 10;

pub struct MoodleReader(Arc<Client>);

#[derive(Deserialize)]
struct Credential {
    site: String,
    token: String,
}

#[derive(Deserialize)]
struct SiteInfo {
    userid: i64,
}

#[derive(Deserialize)]
struct Course {
    id: i64,
    #[serde(default)]
    shortname: String,
    #[serde(default)]
    fullname: String,
    #[serde(default)]
    startdate: Option<i64>,
    #[serde(default)]
    enddate: Option<i64>,
}

#[derive(Deserialize)]
struct Assignments {
    #[serde(default)]
    courses: Vec<CourseAssignments>,
    #[serde(default)]
    warnings: Vec<Value>,
}

#[derive(Deserialize)]
struct CourseAssignments {
    id: i64,
    #[serde(default)]
    assignments: Vec<Assignment>,
}

#[derive(Deserialize)]
struct Assignment {
    id: i64,
    cmid: i64,
    name: String,
    #[serde(default)]
    duedate: i64,
    #[serde(default)]
    cutoffdate: i64,
    #[serde(default)]
    intro: String,
    /// Not handed in through Moodle.
    #[serde(default)]
    nosubmissions: i64,
}

#[derive(Deserialize)]
struct Quizzes {
    #[serde(default)]
    quizzes: Vec<Quiz>,
    #[serde(default)]
    warnings: Vec<Value>,
}

#[derive(Deserialize)]
struct Quiz {
    id: i64,
    course: i64,
    coursemodule: i64,
    name: String,
    #[serde(default)]
    intro: String,
    /// Missing when the site hides it.
    #[serde(default)]
    timeclose: Option<i64>,
}

#[derive(Deserialize)]
struct Events {
    #[serde(default)]
    events: Vec<Event>,
}

#[derive(Deserialize)]
struct Event {
    id: i64,
    name: String,
    #[serde(default)]
    activityname: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    modulename: Option<String>,
    timesort: i64,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    course: Option<Course>,
}

#[derive(Deserialize)]
struct Status {
    #[serde(default)]
    lastattempt: Option<Attempt>,
}

#[derive(Deserialize)]
struct Attempt {
    #[serde(default)]
    submission: Option<Submission>,
    #[serde(default)]
    teamsubmission: Option<Submission>,
    /// More time for this student.
    #[serde(default)]
    extensionduedate: Option<i64>,
}

#[derive(Deserialize)]
struct Submission {
    status: String,
}

#[derive(Clone, Copy)]
struct Handed {
    in_: bool,
    extended_to: Option<i64>,
}

#[derive(Deserialize)]
struct CourseInput {
    course: Option<i64>,
}

impl MoodleReader {
    pub fn new(credential: Value) -> Result<Self> {
        let credential: Credential =
            serde_json::from_value(credential).map_err(|_| anyhow!("started without a credential"))?;
        let client = Client::new(Site::new(&credential.site)?, credential.token)?;
        Ok(Self(Arc::new(client)))
    }

    async fn user(&self) -> Result<i64> {
        Ok(self.0.call::<SiteInfo>(Function::SiteInfo, &[]).await?.userid)
    }

    async fn courses(&self) -> Result<Vec<Course>> {
        let user = self.user().await?.to_string();
        self.0.call(Function::Courses, &[("userid".into(), user)]).await
    }

    async fn assignments(&self, courses: &[i64]) -> Result<Assignments> {
        self.0.call(Function::Assignments, &list("courseids", courses)).await
    }

    /// Everything with a due date in every course.
    async fn import(&self, from: NaiveDate, to: NaiveDate) -> Result<Items> {
        let courses = self.courses().await?;
        let names: HashMap<i64, String> = courses
            .iter()
            .map(|course| (course.id, one_line(&course.shortname)))
            .collect();
        let ids: Vec<i64> = courses.iter().map(|course| course.id).collect();
        let mut items = Items::default();
        if ids.is_empty() {
            // Nothing to ask about. (Moodle takes "no courses" to mean all of them.)
            return Ok(items);
        }

        let found = self.assignments(&ids).await?;
        // A course it couldn't read may still have the assignments that are missing here.
        if found.warnings.is_empty() {
            items.complete_tasks.insert("assign".into());
        }
        let assignments: Vec<(i64, Assignment)> = found
            .courses
            .into_iter()
            .flat_map(|course| {
                course
                    .assignments
                    .into_iter()
                    .map(move |assignment| (course.id, assignment))
            })
            .collect();
        let handed = self.handed_in(assignments.iter().map(|(_, one)| one), to).await;
        for (course, one) in assignments {
            let handed = handed.get(&one.id);
            let due = handed.and_then(|handed| handed.extended_to).unwrap_or(one.due());
            items.tasks.push(TaskItem {
                external_id: format!("assign:{}", one.id),
                title: title(&one.name, names.get(&course)),
                due: local_due(due),
                description: description(&one.intro),
                link: Some(self.link("assign", one.cmid)),
                submitted: handed.map(|handed| handed.in_),
            });
        }

        match self
            .0
            .call::<Quizzes>(Function::Quizzes, &list("courseids", &ids))
            .await
        {
            Ok(found) => {
                if found.warnings.is_empty() {
                    items.complete_tasks.insert("quiz".into());
                }
                items.tasks.extend(found.quizzes.into_iter().map(|quiz| TaskItem {
                    external_id: format!("quiz:{}", quiz.id),
                    title: title(&quiz.name, names.get(&quiz.course)),
                    due: local_due(quiz.timeclose.unwrap_or_default()),
                    description: description(&quiz.intro),
                    link: Some(self.link("quiz", quiz.coursemodule)),
                    submitted: None,
                }));
            }
            Err(err) if err.is::<NotOffered>() => {}
            Err(err) => return Err(err),
        }

        // Forums, workshops, lessons and the rest. Moodle leaves out what the user has finished,
        // so a missing one says nothing (it's never in `complete`).
        let covered = BTreeSet::from(["assign", "quiz"]);
        for event in self.due_between(from, to).await? {
            if event.modulename.as_deref().is_some_and(|name| covered.contains(name)) {
                continue;
            }
            let course = event.course.map(|course| one_line(&course.shortname));
            items.tasks.push(TaskItem {
                external_id: format!("event:{}", event.id),
                title: title(event.activityname.as_ref().unwrap_or(&event.name), course.as_ref()),
                due: local_due(event.timesort),
                description: description(&event.description.unwrap_or_default()),
                link: event.url,
                submitted: None,
            });
        }
        // One without a name can't become a task, and isn't worth failing for.
        items.tasks.retain(|task| !task.title.is_empty());
        Ok(items)
    }

    async fn due_between(&self, from: NaiveDate, to: NaiveDate) -> Result<Vec<Event>> {
        let mut all: Vec<Event> = Vec::new();
        for _ in 0..MOST_PAGES {
            let mut input = vec![
                ("timesortfrom".to_string(), start_of(from).to_string()),
                ("timesortto".into(), start_of(to).to_string()),
                ("limitnum".into(), EVENTS_PER_PAGE.to_string()),
            ];
            if let Some(last) = all.last() {
                input.push(("aftereventid".into(), last.id.to_string()));
            }
            let page = match self.0.call::<Events>(Function::DueSoon, &input).await {
                Ok(page) => page.events,
                Err(err) if err.is::<NotOffered>() => break,
                Err(err) => return Err(err),
            };
            let is_last = page.len() < EVENTS_PER_PAGE;
            all.extend(page);
            if is_last {
                break;
            }
        }
        Ok(all)
    }

    /// Which were handed in, by assignment. One that couldn't be found out is left out.
    async fn handed_in(&self, assignments: impl Iterator<Item = &Assignment>, to: NaiveDate) -> HashMap<i64, Handed> {
        let recent = (Utc::now() - TimeDelta::days(STATUS_DAYS_BACK)).timestamp()..start_of(to);
        let mut waiting: Vec<(i64, i64)> = assignments
            .filter(|one| one.nosubmissions == 0 && recent.contains(&one.due()))
            .map(|one| (one.due(), one.id))
            .collect();
        waiting.sort_unstable();
        waiting.truncate(MOST_STATUSES);
        let mut waiting = waiting.into_iter().map(|(_, id)| id);
        let mut handed = HashMap::new();
        let mut asking = JoinSet::new();
        loop {
            while asking.len() < AT_ONCE
                && let Some(id) = waiting.next()
            {
                let client = self.0.clone();
                asking.spawn(async move { (id, status(&client, id).await) });
            }
            match asking.join_next().await {
                None => return handed,
                Some(Ok((id, Ok(status)))) => drop(handed.insert(id, status)),
                Some(_) => {}
            }
        }
    }

    fn link(&self, module: &str, id: i64) -> String {
        self.0.site().page(&format!("mod/{module}/view.php?id={id}"))
    }

    async fn course_list(&self) -> Result<Value> {
        let courses = self.courses().await?.into_iter().map(|course| {
            json!({
                "id": course.id,
                "code": one_line(&course.shortname),
                "name": one_line(&course.fullname),
                "starts": course.startdate.and_then(local),
                "ends": course.enddate.and_then(local),
            })
        });
        Ok(courses.collect())
    }

    async fn course_assignments(&self, course: i64) -> Result<Value> {
        let found = self.assignments(&[course]).await?;
        let Some(found) = found.courses.into_iter().find(|one| one.id == course) else {
            bail!("there's no course {course} that you can see; `courses` lists them");
        };
        let far = Local::now().date_naive() + TimeDelta::days(400);
        let handed = self.handed_in(found.assignments.iter(), far).await;
        let assignments = found.assignments.iter().map(|one| {
            let handed = handed.get(&one.id);
            json!({
                "name": one_line(&one.name),
                "due": local(handed.and_then(|handed| handed.extended_to).unwrap_or(one.due())),
                "submitted": handed.map(|handed| handed.in_),
                "description": description(&one.intro),
                "link": self.link("assign", one.cmid),
            })
        });
        Ok(assignments.collect())
    }

    async fn grades(&self, course: Option<i64>) -> Result<Value> {
        #[derive(Deserialize)]
        struct Overview {
            grades: Vec<CourseGrade>,
        }
        #[derive(Deserialize)]
        struct CourseGrade {
            courseid: i64,
            grade: Option<String>,
        }
        #[derive(Deserialize)]
        struct Report {
            usergrades: Vec<UserGrades>,
        }
        #[derive(Deserialize)]
        struct UserGrades {
            #[serde(default)]
            gradeitems: Vec<GradeItem>,
        }
        #[derive(Deserialize)]
        struct GradeItem {
            itemname: Option<String>,
            #[serde(default)]
            itemtype: String,
            gradeformatted: Option<String>,
            grademax: Option<f64>,
            percentageformatted: Option<String>,
            weightformatted: Option<String>,
            feedback: Option<String>,
        }
        let Some(course) = course else {
            let courses = self.courses().await?;
            let overview: Overview = self.0.call(Function::CourseGrades, &[]).await?;
            let rows = overview.grades.into_iter().map(|row| {
                let name = courses.iter().find(|course| course.id == row.courseid);
                json!({
                    "course": row.courseid,
                    "code": name.map(|course| one_line(&course.shortname)),
                    "grade": row.grade.as_deref().map(one_line),
                })
            });
            return Ok(rows.collect());
        };
        let input = [
            ("courseid".to_string(), course.to_string()),
            ("userid".into(), self.user().await?.to_string()),
        ];
        let report: Report = self.0.call(Function::GradeItems, &input).await?;
        let items = report.usergrades.into_iter().flat_map(|user| user.gradeitems);
        let rows = items.map(|item| {
            let name = match item.itemtype.as_str() {
                "course" => Some("Course total".to_string()),
                _ => item.itemname.as_deref().map(one_line),
            };
            json!({
                "name": name,
                "grade": item.gradeformatted.as_deref().map(one_line),
                "out_of": item.grademax,
                "percentage": item.percentageformatted.as_deref().map(one_line),
                "weight": item.weightformatted.as_deref().map(one_line),
                "feedback": item.feedback.as_deref().and_then(description),
            })
        });
        Ok(rows.collect())
    }
}

#[async_trait]
impl Reader for MoodleReader {
    fn tools(&self) -> Vec<(&'static str, &'static str, Value)> {
        let nothing = json!({ "type": "object", "properties": {} });
        let course = |required: &[&str]| {
            json!({
                "type": "object",
                "properties": {
                    "course": { "type": "integer", "description": "The course's id, from `courses`." }
                },
                "required": required
            })
        };
        vec![
            (
                "courses",
                "List the user's Moodle courses, past ones too, with their ids.",
                nothing,
            ),
            (
                "assignments",
                "List one Moodle course's assignments, with descriptions and whether they were handed in. For what \
                 is due, use list_work instead: it already has the assignments and quizzes of every course.",
                course(&["course"]),
            ),
            (
                "grades",
                "Read the user's Moodle grades: the total of every course, or with `course` each graded item in it \
                 with its feedback.",
                course(&[]),
            ),
        ]
    }

    async fn call(&self, tool: &str, input: &Value) -> Result<Value> {
        let course = || serde_json::from_value::<CourseInput>(input.clone()).context("`course` must be a course's id");
        match tool {
            "courses" => self.course_list().await,
            "assignments" => {
                let id = course()?.course.context("which course? `courses` lists them")?;
                self.course_assignments(id).await
            }
            "grades" => self.grades(course()?.course).await,
            IMPORT => {
                let day = |name: &str| parse_date(input[name].as_str().unwrap_or_default());
                Ok(serde_json::to_value(self.import(day("from")?, day("to")?).await?)?)
            }
            _ => bail!("there is no such tool"),
        }
    }
}

impl Assignment {
    /// When it's due, or else when it closes. 0 for neither.
    fn due(&self) -> i64 {
        match self.duedate {
            0 => self.cutoffdate,
            due => due,
        }
    }
}

async fn status(client: &Client, assignment: i64) -> Result<Handed> {
    let input = [("assignid".to_string(), assignment.to_string())];
    let status: Status = client.call(Function::SubmissionStatus, &input).await?;
    let attempt = status.lastattempt.context("Moodle didn't say")?;
    let submissions = [attempt.submission, attempt.teamsubmission];
    Ok(Handed {
        in_: submissions.iter().flatten().any(|one| one.status == "submitted"),
        extended_to: attempt.extensionduedate.filter(|&at| at > 0),
    })
}

/// How Moodle takes a list: `name[0]`, `name[1]`...
fn list(name: &str, values: &[i64]) -> Vec<(String, String)> {
    let numbered = values.iter().enumerate();
    numbered
        .map(|(index, value)| (format!("{name}[{index}]"), value.to_string()))
        .collect()
}

fn instant(seconds: i64) -> Option<DateTime<Utc>> {
    // Moodle writes "never" as 0.
    (seconds > 0).then(|| DateTime::from_timestamp(seconds, 0)).flatten()
}

fn local(seconds: i64) -> Option<String> {
    instant(seconds).map(to_local)
}

fn local_due(seconds: i64) -> Option<String> {
    instant(seconds).map(|at| to_due(at).to_string())
}

fn start_of(day: NaiveDate) -> i64 {
    let midnight = day.and_time(NaiveTime::MIN);
    let local = Local.from_local_datetime(&midnight).earliest();
    local.map_or_else(|| midnight.and_utc().timestamp(), |at| at.timestamp())
}

fn one_line(html: &str) -> String {
    plain(html).split_whitespace().collect::<Vec<_>>().join(" ")
}

fn title(name: &str, course: Option<&String>) -> String {
    let name = one_line(name);
    match course.filter(|course| !course.is_empty() && !name.is_empty()) {
        Some(course) => format!("{name} ({course})"),
        None => name,
    }
}

fn description(html: &str) -> Option<String> {
    let text = plain(html);
    let text = text.trim();
    let cut = match text.char_indices().nth(LONGEST_DESCRIPTION) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_string(),
    };
    (!cut.is_empty()).then_some(cut)
}
