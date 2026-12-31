//! Google's calendar server for AI agents, as far as Friday uses it. It keeps what's written, so
//! tests can look at it, and change it as the user would.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::Headers;

/// The id of the calendar that the user made for Friday.
pub const FRIDAY: &str = "friday@group.calendar.google.com";

pub struct Agenda {
    /// Each has an `id`, a `summary` and the user's `accessRole`.
    pub calendars: Vec<Value>,
    /// As Google sends them, and with the `calendar` that they're in.
    pub events: Vec<Value>,
    /// The next changes are made, but their answers get lost.
    pub lose_answers: usize,
    /// A person has to confirm every change.
    pub confirm: bool,
    pub refuse_sign_in: bool,
    /// What happens when Friday wants to delete something.
    pub deleting: Deleting,
    /// The questions that wait for an answer, by their state: what they were asked about.
    pub questions: HashMap<String, Value>,
    made: usize,
}

/// Google decides for each call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deleting {
    Works,
    /// The person has to allow it.
    Asks,
    /// Programs may not do it at all.
    Blocked,
}

impl Default for Agenda {
    fn default() -> Self {
        let calendar = |id: &str, name: &str, role: &str| json!({ "id": id, "summary": name, "accessRole": role, "timeZone": "UTC" });
        Self {
            calendars: vec![
                calendar("me@example.com", "Friday", "owner"),
                calendar("shared@group.calendar.google.com", "Friday", "writer"),
                calendar(FRIDAY, "Friday", "owner"),
            ],
            events: Vec::new(),
            lose_answers: 0,
            confirm: false,
            refuse_sign_in: false,
            deleting: Deleting::Works,
            questions: HashMap::new(),
            made: 0,
        }
    }
}

impl Agenda {
    /// The titles and starts of what's there, in order.
    pub fn shown(&self) -> Vec<(String, String)> {
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        let there = self.events.iter().filter(|event| event["status"] != "cancelled");
        let mut shown: Vec<_> = there
            .map(|event| (text(&event["summary"]), text(&event["start"]["dateTime"])))
            .collect();
        shown.sort_by(|one, other| one.1.cmp(&other.1));
        shown
    }

    pub(crate) fn answer(&mut self, head: &str, headers: &Headers, request: &Value) -> (String, String) {
        assert!(head.starts_with("POST "));
        // As the real one does, before it looks at the sign-in: the headers have to say what the
        // body says.
        let params = &request["params"];
        let said = [
            (
                "mcp-protocol-version",
                &params["_meta"]["io.modelcontextprotocol/protocolVersion"],
            ),
            ("mcp-method", &request["method"]),
            ("mcp-name", &params["name"]),
        ];
        if said
            .iter()
            .any(|(name, value)| headers.get(*name).map(String::as_str) != value.as_str())
        {
            let error = json!({ "error": { "code": -32020, "message": "Header mismatch" } });
            return ("400 Bad Request".into(), with_id(request, error).to_string());
        }
        if self.refuse_sign_in {
            return ("401 Unauthorized".into(), "{}".into());
        }
        assert_eq!(request["method"], "tools/call");
        let capabilities = &request["params"]["_meta"]["io.modelcontextprotocol/clientCapabilities"];
        if head.contains("/mcp/v1 ") {
            // Friday goes there for nothing else.
            assert_eq!(request["params"]["name"], "delete_event");
            assert_eq!(*capabilities, json!({ "elicitation": { "form": {} } }));
            return (
                "200 OK".into(),
                with_id(request, self.delete(&request["params"])).to_string(),
            );
        }
        // Everywhere else she can't be asked to confirm, and must say so.
        assert_eq!(*capabilities, json!({}));
        let (tool, given) = (
            request["params"]["name"].as_str().unwrap(),
            &request["params"]["arguments"],
        );
        let is_change = tool == "create_event" || tool == "update_event";
        let reply = |body: Value| ("200 OK".to_string(), with_id(request, body).to_string());
        if is_change && self.confirm {
            return reply(json!({ "error": { "code": -32021, "message": "needs elicitation" } }));
        }
        let result = self.run(tool, given);
        if is_change && self.lose_answers > 0 {
            self.lose_answers -= 1;
            return ("502 Bad Gateway".into(), String::new());
        }
        match result {
            // Changes are answered as a stream of events, which servers may do.
            Some(result) if is_change => {
                let notice = json!({ "jsonrpc": "2.0", "method": "notifications/progress" });
                let answer = with_id(request, json!({ "result": { "structuredContent": result } }));
                (
                    "200 OK".into(),
                    format!("event: message\ndata: {notice}\n\nevent: message\ndata: {answer}\n\n"),
                )
            }
            Some(result) => {
                let text = json!([{ "type": "text", "text": result.to_string() }]);
                reply(json!({ "result": { "content": text } }))
            }
            None => reply(json!({ "result": {
                "isError": true, "content": [{ "type": "text", "text": "Event not found: secret title" }],
            } })),
        }
    }

    /// As the real one does it: a question is about one call exactly, and is good for one answer.
    fn delete(&mut self, params: &Value) -> Value {
        let given = &params["arguments"];
        assert_eq!(given["notificationLevel"], "NONE");
        let calendar = given["calendarId"].as_str().unwrap().to_string();
        let failed = |reason: &str, text: &str| {
            let details = json!([{ "reason": reason, "domain": "mcp.googleapis.com" }]);
            json!({ "result": {
                "resultType": "complete", "isError": true, "content": [{ "type": "text", "text": text }],
                "_meta": { "google.com/error": { "code": 400, "details": details } },
            } })
        };
        let Some(event) = self
            .find(&calendar, given)
            .filter(|event| event["status"] != "cancelled")
        else {
            return failed("notFound", "Event not found: secret title");
        };
        let title = event["summary"].as_str().unwrap_or_default().to_string();
        match self.deleting {
            Deleting::Works => {}
            Deleting::Blocked => {
                return failed(
                    "AdminPolicyBlock",
                    "Action could not be completed. Your administrator has blocked third-party agents from \
                     performing this action.",
                );
            }
            Deleting::Asks => {
                let state = params["requestState"].as_str().unwrap_or_default();
                let is_about_this = self.questions.remove(state).as_ref() == Some(given);
                let said = &params["inputResponses"]["approval_choice"];
                match (said["action"].as_str(), said["content"]["approval_choice"].as_str()) {
                    (Some("accept"), Some("ALLOW_ONCE")) if is_about_this => {}
                    (Some("accept"), Some("DENY_ONCE")) | (Some("cancel" | "decline"), None) if is_about_this => {
                        let text = "Action canceled. The user declined the confirmation request.";
                        return failed("UserDeniedAction", text);
                    }
                    _ => return self.question(given, &title),
                }
            }
        }
        if let Some(event) = self.find(&calendar, given) {
            event["status"] = json!("cancelled");
        }
        json!({ "result": { "resultType": "complete", "content": [], "structuredContent": {} } })
    }

    fn question(&mut self, given: &Value, title: &str) -> Value {
        self.made += 1;
        let state = format!("{{\"elicitationId\":\"{}\"}}", self.made);
        self.questions.insert(state.clone(), given.clone());
        let choice = json!({
            "type": "string",
            "title": "Allow Friday to use delete_event?",
            "enum": ["ALLOW_ONCE", "DENY_ONCE"],
            "enumNames": ["Allow once", "Don't allow"],
        });
        let schema =
            json!({ "type": "object", "required": ["approval_choice"], "properties": { "approval_choice": choice } });
        json!({ "result": {
            "resultType": "input_required",
            "requestState": state,
            "inputRequests": { "approval_choice": { "method": "elicitation/create", "params": {
                "mode": "form", "message": format!("**{title}**  \nThis event will be deleted."), "requestedSchema": schema,
            } } },
        } })
    }

    fn run(&mut self, tool: &str, given: &Value) -> Option<Value> {
        let calendar = given["calendarId"].as_str().unwrap_or("me@example.com").to_string();
        let role = self.calendars.iter().find(|known| known["id"] == calendar)?["accessRole"].clone();
        match tool {
            "list_calendars" => {
                let shown = self
                    .calendars
                    .iter()
                    .map(|known| json!({ "id": known["id"], "summary": known["summary"] }));
                Some(json!({ "calendars": shown.collect::<Vec<_>>() }))
            }
            "list_events" => {
                let text = |value: &Value| value.as_str().map(str::to_string);
                let (from, to) = (text(&given["startTime"]), text(&given["endTime"]));
                let is_in = |event: &&Value| {
                    let before = to
                        .as_ref()
                        .is_none_or(|to| text(&event["start"]["dateTime"]).as_ref() < Some(to));
                    let after = from
                        .as_ref()
                        .is_none_or(|from| text(&event["end"]["dateTime"]).as_ref() > Some(from));
                    event["calendar"] == calendar && event["status"] != "cancelled" && before && after
                };
                // A page at a time.
                let mut found: Vec<_> = self.events.iter().filter(is_in).cloned().collect();
                found.sort_by_key(|event| event["id"].to_string());
                let skipped = given["pageToken"].as_str().map_or(0, |token| token.parse().unwrap());
                let page: Vec<_> = found.iter().skip(skipped).take(3).cloned().collect();
                let mut answer = json!({ "events": page, "accessRole": role });
                if skipped + 3 < found.len() {
                    answer["nextPageToken"] = json!((skipped + 3).to_string());
                }
                Some(answer)
            }
            "get_event" => self.find(&calendar, given).map(|event| event.clone()),
            "create_event" => {
                self.made += 1;
                let mut event =
                    json!({ "id": format!("event{:03}", self.made), "calendar": calendar, "status": "confirmed" });
                event["created"] = json!(chrono::Utc::now().to_rfc3339());
                change(&mut event, given);
                self.events.push(event.clone());
                Some(event)
            }
            "update_event" => {
                let event = self.find(&calendar, given)?;
                change(event, given);
                Some(event.clone())
            }
            other => panic!("Friday called {other}"),
        }
    }

    fn find(&mut self, calendar: &str, given: &Value) -> Option<&mut Value> {
        let mut events = self.events.iter_mut();
        events.find(|event| event["calendar"] == calendar && event["id"] == given["eventId"])
    }
}

fn change(event: &mut Value, given: &Value) {
    for field in ["summary", "description", "availability"] {
        if !given[field].is_null() {
            event[field] = given[field].clone();
        }
    }
    for (field, end) in [("startTime", "start"), ("endTime", "end")] {
        if !given[field].is_null() {
            assert_eq!(given["timeZone"], "UTC");
            event[end] = json!({ "dateTime": given[field], "timeZone": "UTC" });
        }
    }
}

fn with_id(request: &Value, mut answer: Value) -> Value {
    answer["jsonrpc"] = json!("2.0");
    answer["id"] = request["id"].clone();
    answer
}
