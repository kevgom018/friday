//! Google's mail server for AI agents, as far as Friday uses it, and as awkward as its documentation
//! allows.

use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate, Utc};
use serde_json::{Value, json};

use crate::Headers;
use crate::mcp::{mismatch, with_id};

/// Google may give fewer than a page has room for.
const PER_PAGE: usize = 2;
/// Of each conversation, in a search.
const SHOWN: usize = 5;

#[derive(Default)]
pub struct Letters {
    /// As Google sends them, with their `threadId` (their own id, if there's none), `plaintextBody`
    /// and `attachments`.
    pub messages: Vec<Value>,
    /// Conversations that programs can't read, and why. Searches count them.
    pub held_back: BTreeMap<String, String>,
}

fn takes(tool: &str) -> &'static [&'static str] {
    match tool {
        "search_threads" => &["includeTrash", "pageSize", "pageToken", "query", "view"],
        "get_thread" => &["messageFormat", "threadId"],
        "get_message" => &["messageFormat", "messageId"],
        other => panic!("Friday called {other}"),
    }
}

fn thread_of(message: &Value) -> String {
    let id = message["threadId"].as_str().or(message["id"].as_str());
    id.unwrap().to_string()
}

fn at(message: &Value) -> DateTime<Utc> {
    message["date"].as_str().unwrap().parse().unwrap()
}

fn has_label(message: &Value, label: &str) -> bool {
    message["labelIds"]
        .as_array()
        .is_some_and(|labels| labels.contains(&json!(label)))
}

/// Google's midnight isn't the user's: in California, in this case.
fn midnight(day: &str) -> DateTime<Utc> {
    let day = NaiveDate::parse_from_str(day, "%Y/%m/%d").unwrap_or_else(|_| panic!("not a day: {day}"));
    day.and_hms_opt(8, 0, 0).unwrap().and_utc()
}

/// Whether one email has everything in the query, which can only have what Friday writes.
fn matches(message: &Value, query: &str) -> bool {
    let text = |fields: &[&str]| -> String {
        let all = fields.iter().map(|field| message[*field].to_string().to_lowercase());
        all.collect()
    };
    let mut rest = query.trim();
    while !rest.is_empty() {
        let (part, after) = match rest.find('"') {
            // Quotes can have spaces in them.
            Some(open) if !rest[..open].contains(' ') => {
                let close = open + 1 + rest[open + 1..].find('"').expect("a quote without its end");
                rest.split_at(close + 1)
            }
            _ => rest.split_at(rest.find(' ').unwrap_or(rest.len())),
        };
        let is_there = if let Some(from) = part.strip_prefix("from:") {
            text(&["sender", "addressDisplayNames"]).contains(&from.trim_matches('"').to_lowercase())
        } else if let Some(day) = part.strip_prefix("after:") {
            at(message) >= midnight(day)
        } else if let Some(day) = part.strip_prefix("before:") {
            at(message) < midnight(day)
        } else if part == "is:unread" {
            has_label(message, "UNREAD")
        } else {
            assert!(part.starts_with('"'), "Friday sent a command: {part}");
            text(&["subject", "snippet", "plaintextBody"]).contains(&part.trim_matches('"').to_lowercase())
        };
        if !is_there {
            return false;
        }
        rest = after.trim_start();
    }
    true
}

/// Without what this format doesn't have.
fn shown(message: &Value, whole: bool) -> Value {
    let mut message = message.clone();
    if !whole {
        for field in ["plaintextBody", "attachments"] {
            message.as_object_mut().unwrap().remove(field);
        }
    }
    message
}

impl Letters {
    /// Puts an email in the mailbox: from `a@b.example`, and in a conversation of its own.
    pub fn receive(&mut self, id: &str, subject: &str, snippet: &str) {
        self.messages.push(json!({
            "id": id, "subject": subject, "snippet": snippet, "plaintextBody": snippet, "sender": "a@b.example",
            "date": "2027-01-03T18:13:20Z",
        }));
    }

    /// The emails of one conversation, oldest first.
    fn thread(&self, id: &str) -> Vec<&Value> {
        let mut messages: Vec<_> = self.messages.iter().filter(|one| thread_of(one) == id).collect();
        messages.sort_by_key(|message| at(message));
        messages
    }

    pub(crate) fn answer(&self, head: &str, headers: &Headers, request: &Value) -> (String, String) {
        assert!(head.starts_with("POST /google/gmailmcp/mcp/v1self "), "{head}");
        if let Some(refused) = mismatch(headers, request) {
            return refused;
        }
        let params = &request["params"];
        assert_eq!(request["method"], "tools/call");
        assert_eq!(
            params["_meta"]["io.modelcontextprotocol/clientCapabilities"],
            json!({}),
            "Friday can't be asked here"
        );
        let (tool, given) = (params["name"].as_str().unwrap(), &params["arguments"]);
        for name in given.as_object().unwrap().keys() {
            assert!(takes(tool).contains(&name.as_str()), "{tool} doesn't take {name}");
        }
        let text = |field: &str| given[field].as_str().unwrap_or_default();
        let found = match tool {
            "search_threads" => Some(self.search(given)),
            "get_thread" => {
                assert_eq!(given["messageFormat"], "MINIMAL");
                let messages = self.thread(text("threadId"));
                (!messages.is_empty()).then(|| {
                    let all: Vec<_> = messages.iter().map(|one| shown(one, false)).collect();
                    json!({ "id": given["threadId"], "messageCount": all.len(), "messages": all })
                })
            }
            _ => {
                assert_eq!(given["messageFormat"], "PLAIN_TEXT");
                let message = self.messages.iter().find(|one| one["id"] == given["messageId"]);
                message.map(|message| shown(message, true))
            }
        };
        let thread = match (tool, &found) {
            ("get_message", Some(message)) => thread_of(message),
            _ => text("threadId").to_string(),
        };
        let answer = match found {
            _ if self.held_back.contains_key(&thread) => {
                json!({ "error": { "code": -32021, "message": "needs elicitation for: secret subject" } })
            }
            Some(found) => json!({ "result": { "content": [], "structuredContent": found } }),
            None => json!({ "result": {
                "isError": true, "content": [{ "type": "text", "text": "Requested entity was not found: secret" }],
            } }),
        };
        ("200 OK".into(), with_id(request, answer).to_string())
    }

    fn search(&self, given: &Value) -> Value {
        assert!(given["pageSize"].as_u64().is_none_or(|size| (1..=50).contains(&size)));
        let query = given["query"].as_str().unwrap_or_default();
        let fits =
            |message: &&Value| !has_label(message, "TRASH") && !has_label(message, "DRAFT") && matches(message, query);
        // The conversation with the newest email first.
        let mut threads: Vec<_> = self.messages.iter().filter(fits).map(thread_of).collect();
        threads.sort();
        threads.dedup();
        threads.sort_by_key(|id| std::cmp::Reverse(self.thread(id).last().map(|message| at(message))));
        let skipped = given["pageToken"].as_str().map_or(0, |token| token.parse().unwrap());
        let here = threads.iter().skip(skipped).take(PER_PAGE);
        let (held, open): (Vec<_>, Vec<_>) = here.partition(|id| self.held_back.contains_key(*id));
        let open = open.into_iter().map(|id| {
            let all = self.thread(id);
            // One that matches, and then the oldest ones: nobody said it would be the newest.
            let first = all.iter().position(&fits).unwrap();
            let others = (0..all.len()).filter(|at| *at != first).take(SHOWN - 1);
            let mut chosen: Vec<_> = others.chain([first]).collect();
            chosen.sort();
            let messages: Vec<_> = chosen.into_iter().map(|at| shown(all[at], false)).collect();
            json!({ "id": id, "messageCount": all.len(), "messages": messages })
        });
        let open: Vec<_> = open.collect();
        // What's empty is left out.
        let mut answer = json!({});
        if !open.is_empty() {
            answer["threads"] = json!(open);
        }
        if !held.is_empty() {
            let mut counts = BTreeMap::new();
            for id in held {
                *counts.entry(&self.held_back[id]).or_insert(0) += 1;
            }
            let counts = counts
                .iter()
                .map(|(reason, count)| json!({ "reason": reason, "omittedCount": count }));
            answer["omittedContent"] = json!({ "omittedReasonCounts": counts.collect::<Vec<_>>() });
        }
        if skipped + PER_PAGE < threads.len() {
            answer["nextPageToken"] = json!((skipped + PER_PAGE).to_string());
        }
        answer
    }
}
