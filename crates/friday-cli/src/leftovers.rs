//! `friday plan calendar clean-up`: the events of blocks that aren't planned any more. Google may
//! ask before it lets Friday delete one. The question is shown as it came, and only somebody at a
//! terminal can answer it: piped input counts as closing it, so no script says yes for the user.

use std::io::IsTerminal;

use anyhow::Result;
use friday_protocol::{ClientMessage, DaemonMessage, Leftover, LeftoverReason, PlanCalendar, Question, TimeRange};

use crate::link::{Link, unexpected};
use crate::plan::when;
use crate::render::{dim, visible};

pub async fn clean_up(link: &mut Link) -> Result<()> {
    let items = match link.request(ClientMessage::ListLeftovers).await? {
        DaemonMessage::Leftovers { items } => items,
        other => return unexpected(other),
    };
    if items.is_empty() {
        println!("There's nothing to clean up in Google Calendar.");
        return Ok(());
    }
    println!("{}", dim("Not planned any more, and still in Google Calendar"));
    for item in &items {
        println!("{}", line(item));
    }
    for item in &items {
        if !clear(link, item).await? {
            println!("The rest stays for now. Go on with `friday plan calendar clean-up`.");
            break;
        }
    }
    Ok(())
}

/// Says that Google is waiting for the user. Those that they kept aren't worth a line each time.
pub fn notice(calendar: &PlanCalendar) -> Option<String> {
    let events = match calendar.asking {
        0 => return None,
        1 => "an event that isn't".to_string(),
        many => format!("{many} events that aren't"),
    };
    Some(format!(
        "Google wants to ask you before Friday deletes {events} planned any more: `friday plan calendar clean-up`"
    ))
}

/// Deletes one, unless the user or Google says no. Returns whether to go on with the others.
async fn clear(link: &mut Link, item: &Leftover) -> Result<bool> {
    let block = item.block.clone();
    let mut request = ClientMessage::DeleteLeftover { block: block.clone() };
    let mut is_closed = false;
    loop {
        let (question, because) = match link.request(request).await? {
            DaemonMessage::Leftover { question, because } => (question, because),
            other => return unexpected(other).map(|()| false),
        };
        if is_closed {
            return Ok(false);
        }
        let Some(question) = question else {
            println!("{}: {}", item.title, outcome(because));
            return Ok(true);
        };
        let choice = ask(&question)?;
        is_closed = choice.is_none();
        request = ClientMessage::AnswerLeftover {
            block: block.clone(),
            question: question.id,
            choice,
        };
    }
}

/// Which option the user picked, or `None` if they'd rather not say.
fn ask(question: &Question) -> Result<Option<String>> {
    println!("\n{}", shown(question));
    if !std::io::stdin().is_terminal() {
        println!("{}", dim("Run this in a terminal to answer."));
        return Ok(None);
    }
    let options = question.options.len();
    loop {
        let answer = visible(&format!("Your answer (1-{options}, or c to leave it for later): "))?;
        // Also when the input ends.
        if answer.is_empty() || answer.eq_ignore_ascii_case("c") {
            return Ok(None);
        }
        let picked = answer.parse::<usize>().ok().and_then(|number| number.checked_sub(1));
        if let Some(option) = picked.and_then(|index| question.options.get(index)) {
            return Ok(Some(option.value.clone()));
        }
    }
}

fn shown(question: &Question) -> String {
    let mut lines = vec![format!(
        "=== {} ({}) ===",
        plain(&question.product),
        plain(&question.tool)
    )];
    lines.push(plain(&question.message));
    lines.push(plain(&question.title));
    for (index, option) in question.options.iter().enumerate() {
        lines.push(format!("  [{}] {}", index + 1, plain(&option.label)));
    }
    lines.join("\n")
}

/// Google's Markdown without its marks, and without anything that a terminal would obey.
fn plain(markdown: &str) -> String {
    let text = markdown.replace("**", "").replace("  \n", "\n");
    text.chars().filter(|c| *c == '\n' || !c.is_control()).collect()
}

fn line(item: &Leftover) -> String {
    let range = TimeRange {
        start: item.start.clone(),
        end: item.end.clone(),
    };
    let because = match item.because {
        Some(LeftoverReason::Asks) => "Google wants to ask you first",
        Some(LeftoverReason::Kept) => "you kept it",
        Some(LeftoverReason::Refused) => "Google didn't let Friday delete it",
        None => "not deleted yet",
    };
    format!("{}  {}  {}", when(&range), item.title, dim(because))
}

fn outcome(because: Option<LeftoverReason>) -> &'static str {
    match because {
        None => "deleted.",
        Some(LeftoverReason::Refused) => {
            "Google doesn't let Friday delete it, so delete it in Google Calendar if you like."
        }
        Some(LeftoverReason::Kept | LeftoverReason::Asks) => "it stays in your calendar.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn googles_question_is_shown_with_its_own_options() {
        let option = |value: &str, label: &str| friday_protocol::QuestionOption {
            value: value.into(),
            label: label.into(),
        };
        let question = Question {
            id: "q".into(),
            product: "Google Calendar".into(),
            tool: "delete_event".into(),
            message: "**Read**  \nTomorrow\x1b[2J".into(),
            title: "Allow Friday to use delete_event?".into(),
            options: vec![option("ALLOW_ONCE", "Allow once"), option("DENY_ONCE", "Don't allow")],
        };
        assert_eq!(
            shown(&question),
            "=== Google Calendar (delete_event) ===\nRead\nTomorrow[2J\nAllow Friday to use delete_event?\n  \
             [1] Allow once\n  [2] Don't allow"
        );
    }
}
