//! Calls to Moodle's web service. Only the functions listed here can be called, and all of them
//! only read. The token could do more, so this list is what keeps Friday from doing it.

use std::fmt;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use friday_domain::integrations::Account;
use reqwest::StatusCode;
use reqwest::redirect::Policy;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::Site;
use crate::accounts::how_to_sign_in;
use crate::llm::CONNECT;

const PATIENCE: Duration = Duration::from_secs(30);
const LARGEST_ANSWER: usize = 20 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Function {
    SiteInfo,
    Courses,
    Assignments,
    SubmissionStatus,
    Quizzes,
    DueSoon,
    CourseGrades,
    GradeItems,
}

impl Function {
    fn name(self) -> &'static str {
        match self {
            Self::SiteInfo => "core_webservice_get_site_info",
            Self::Courses => "core_enrol_get_users_courses",
            Self::Assignments => "mod_assign_get_assignments",
            Self::SubmissionStatus => "mod_assign_get_submission_status",
            Self::Quizzes => "mod_quiz_get_quizzes_by_courses",
            Self::DueSoon => "core_calendar_get_action_events_by_timesort",
            Self::CourseGrades => "gradereport_overview_get_course_grades",
            Self::GradeItems => "gradereport_user_get_grade_items",
        }
    }
}

/// The site works, but doesn't let Friday use this function.
#[derive(Debug)]
pub struct NotOffered;

impl fmt::Display for NotOffered {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("this Moodle site doesn't let its mobile app do that")
    }
}

impl std::error::Error for NotOffered {}

pub struct Client {
    http: reqwest::Client,
    site: Site,
    token: String,
}

impl Client {
    pub fn new(site: Site, token: String) -> Result<Self> {
        let http = reqwest::Client::builder()
            .connect_timeout(CONNECT)
            .timeout(PATIENCE)
            // Following one could send the token somewhere else.
            .redirect(Policy::none())
            .user_agent(concat!("Friday/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self { http, site, token })
    }

    pub fn site(&self) -> &Site {
        &self.site
    }

    pub async fn call<T: DeserializeOwned>(&self, function: Function, input: &[(String, String)]) -> Result<T> {
        // In the body, not the address: addresses end up in logs.
        let mut form = vec![
            ("wstoken".to_string(), self.token.clone()),
            ("wsfunction".into(), function.name().into()),
            ("moodlewsrestformat".into(), "json".into()),
        ];
        form.extend_from_slice(input);
        let request = self.http.post(self.site.page("webservice/rest/server.php")).form(&form);
        let mut response = request
            .send()
            .await
            .map_err(|err| match err.is_timeout() && !err.is_connect() {
                true => anyhow!("Moodle didn't answer in time; Friday will try again later"),
                false => anyhow!("Friday couldn't reach Moodle; check the internet connection"),
            })?;
        match response.status() {
            StatusCode::OK => {}
            status if status.is_server_error() => {
                return Err(anyhow!(
                    "Moodle isn't working right now ({status}); Friday will try again later"
                ));
            }
            status => {
                return Err(anyhow!(
                    "there's no Moodle web service at {} ({status}); check `url` under [moodle] in friday.toml",
                    self.site.0
                ));
            }
        }
        let mut body = Vec::new();
        while let Some(piece) = response.chunk().await.context("Moodle's answer broke off")? {
            body.extend_from_slice(&piece);
            if body.len() > LARGEST_ANSWER {
                return Err(anyhow!("Moodle's answer was too long"));
            }
        }
        // Serde's messages can quote what it read, so they aren't passed on.
        let answer: Value = serde_json::from_slice(&body)
            .map_err(|_| anyhow!("Moodle's answer made no sense; it may be down for maintenance"))?;
        if let Some(code) = answer.get("errorcode").and_then(Value::as_str) {
            return Err(refusal(code));
        }
        serde_json::from_value(answer).map_err(|_| anyhow!("Moodle's answer wasn't what Friday expected"))
    }
}

/// Moodle reports errors with status 200 and a code.
fn refusal(code: &str) -> anyhow::Error {
    match code {
        "invalidtoken" | "invalidtimedtoken" | "accessexceptiontoken" => anyhow!(
            "Moodle doesn't accept Friday's sign-in any more; {}",
            how_to_sign_in(Account::Moodle)
        ),
        "accessexception" | "invalidrecord" | "nopermissions" | "requireloginerror" => anyhow!(NotOffered),
        "sitemaintenance" => anyhow!("Moodle is down for maintenance; Friday will try again later"),
        "sitepolicynotagreed" | "forcepasswordchangenotice" | "usernotfullysetup" => {
            anyhow!("Moodle wants you to do something first; sign in to it in your browser, then try again")
        }
        "servicenotavailable" | "enablewsdescription" => {
            anyhow!("this Moodle site has turned off the web service that Friday uses")
        }
        _ => {
            let code: String = code.chars().filter(char::is_ascii_alphanumeric).take(40).collect();
            anyhow!("Moodle reported an error ({code})")
        }
    }
}
