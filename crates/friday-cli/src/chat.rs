//! Talking: the interactive chat, and `friday ask`.

use std::io::IsTerminal;

use anyhow::{Result, bail};
use friday_protocol::{ClientMessage, DaemonMessage};
use tokio::io::{AsyncBufReadExt, BufReader, Lines, Stdin};
use tokio::sync::mpsc;

use crate::args::ChatArgs;
use crate::link::{Link, Place, SOURCE, unexpected};
use crate::render::{dim, print_transcript, prompt, stands_in};

/// How much of a continued conversation to show first.
const RESUME_LINES: usize = 6;
/// What shells report for a program ended by Ctrl-C.
const INTERRUPTED: i32 = 130;

pub async fn chat(place: &Place, args: ChatArgs) -> Result<()> {
    let mut chat = Chat::open(place, args.local).await?;
    let conversation = match (args.conversation, args.resume) {
        (Some(given), _) => Some(given),
        (None, true) => Some(chat.latest().await?),
        (None, false) => None,
    };
    if let Some(given) = conversation {
        chat.resume(given).await?;
    }
    println!(
        "{} Type a message; /new starts over, /quit exits.",
        chat.describe().await?
    );
    loop {
        prompt("you> ");
        let line = tokio::select! {
            line = chat.input.next_line() => line?,
            _ = chat.interrupts.recv() => {
                println!();
                None
            }
        };
        let Some(line) = line else { return Ok(()) };
        match line.trim() {
            "" => continue,
            "/quit" | "/exit" => return Ok(()),
            "/new" => {
                chat.conversation = None;
                println!("Started a new conversation.");
            }
            text => {
                let said = match text {
                    "/retry" => chat.retry("/retry").await,
                    text => chat.say(text, "/retry").await,
                };
                if let Err(err) = said {
                    eprintln!("error: {err:#}");
                }
            }
        }
    }
}

pub async fn ask(place: &Place, question: &str, local: bool) -> Result<()> {
    if question.trim().is_empty() {
        bail!("usage: friday ask <question>");
    }
    Chat::open(place, local).await?.say(question, "`friday retry`").await
}

/// Carries on where a failed turn left off, in the latest conversation unless given another.
pub async fn retry(place: &Place, conversation: Option<String>) -> Result<()> {
    let mut chat = Chat::open(place, false).await?;
    chat.conversation = Some(match conversation {
        Some(given) => given,
        None => chat.latest().await?,
    });
    chat.retry("`friday retry`").await
}

struct Chat {
    link: Link,
    /// Lines from stdin, shared by the chat prompt and confirmation questions.
    input: Lines<BufReader<Stdin>>,
    /// A message each time the user presses Ctrl-C.
    interrupts: mpsc::UnboundedReceiver<()>,
    /// `None` until the first message creates one.
    conversation: Option<String>,
}

impl Chat {
    async fn open(place: &Place, local: bool) -> Result<Self> {
        let daemon = if local {
            None
        } else {
            Link::daemon(&place.socket).await?
        };
        let link = match daemon {
            Some(daemon) => daemon,
            None => {
                if !local {
                    eprintln!("{}", dim("fridayd isn't running; using an in-process agent."));
                }
                Link::local(place.config.as_deref())?
            }
        };
        Ok(Self {
            link,
            input: BufReader::new(tokio::io::stdin()).lines(),
            interrupts: interrupts(),
            conversation: None,
        })
    }

    async fn latest(&mut self) -> Result<String> {
        let latest = ClientMessage::ListConversations {
            limit: Some(1),
            search: None,
            include_archived: false,
        };
        match self.link.request(latest).await? {
            DaemonMessage::Conversations { items } => match items.into_iter().next() {
                Some(latest) => Ok(latest.id),
                None => bail!("there is no conversation to resume yet"),
            },
            other => unexpected(other),
        }
    }

    async fn resume(&mut self, conversation: String) -> Result<()> {
        match self
            .link
            .request(ClientMessage::GetConversation { conversation })
            .await?
        {
            DaemonMessage::Conversation {
                summary,
                transcript,
                unfinished,
                ..
            } => {
                print_transcript(&summary, &transcript, Some(RESUME_LINES));
                if unfinished.is_some() {
                    println!("{}", dim("  … not finished; /retry carries on"));
                }
                self.conversation = Some(summary.id);
                Ok(())
            }
            other => unexpected(other),
        }
    }

    async fn describe(&mut self) -> Result<String> {
        if !self.link.is_local() {
            return Ok("Friday (connected to fridayd).".into());
        }
        match self.link.request(ClientMessage::Status).await? {
            DaemonMessage::Status { provider, model, .. } => Ok(format!("Friday (local, {provider} / {model}).")),
            other => unexpected(other),
        }
    }

    /// The question here that Friday couldn't finish answering.
    async fn unfinished(&mut self) -> Result<Option<String>> {
        let Some(conversation) = self.conversation.clone() else {
            return Ok(None);
        };
        let get = ClientMessage::GetConversation { conversation };
        match self.link.request(get).await? {
            DaemonMessage::Conversation { unfinished, .. } => Ok(unfinished),
            other => unexpected(other),
        }
    }

    /// Sends the unfinished question again, which carries on from what's saved.
    async fn retry(&mut self, how: &str) -> Result<()> {
        let Some(question) = self.unfinished().await? else {
            bail!("there is nothing to carry on with in this conversation");
        };
        println!("{}", dim(&format!("Carrying on with: {question}")));
        self.say(&question, how).await
    }

    /// Runs a turn. If it fails halfway, the error also says `how` to carry on.
    async fn say(&mut self, text: &str, how: &str) -> Result<()> {
        let Err(err) = self.turn(text).await else {
            return Ok(());
        };
        match self.unfinished().await {
            Ok(Some(question)) if question == text.trim() => {
                bail!("{err:#}\nWhat Friday found so far is saved; {how} carries on from there.")
            }
            _ => Err(err),
        }
    }

    /// Says something and shows what happens until it's over. Three things can happen next at
    /// any moment: Friday says something, the user answers a question, or presses Ctrl-C.
    async fn turn(&mut self, text: &str) -> Result<()> {
        self.link
            .send(ClientMessage::Chat {
                conversation: self.conversation.clone(),
                text: text.into(),
                source: SOURCE.into(),
                key: None,
            })
            .await?;
        let mut speech = Speech::new(std::io::stdout().is_terminal());
        // The approval the user is being asked about.
        let mut asking: Option<String> = None;
        let mut stopping = false;
        loop {
            tokio::select! {
                message = self.link.next() => match message? {
                    DaemonMessage::TurnStarted { conversation } => self.conversation = Some(conversation),
                    DaemonMessage::TextDelta { text } => prompt(&speech.piece(&text)),
                    DaemonMessage::Text { text } => prompt(&speech.whole(&text)),
                    DaemonMessage::StandIn { model, instead_of } => {
                        println!("{}", dim(&format!("  · {}", stands_in(&model, &instead_of))));
                    }
                    DaemonMessage::ToolStarted { name, .. } => println!("{}", dim(&format!("  · {name}…"))),
                    DaemonMessage::ToolFinished { name, ok: false } => {
                        println!("{}", dim(&format!("  · {name} failed")));
                    }
                    DaemonMessage::ConfirmRequest {
                        approval,
                        tool,
                        input,
                        reason,
                    } => {
                        println!("Friday wants to run `{tool}` with {input}");
                        if let Some(reason) = reason {
                            println!("{}", dim(&reason));
                        }
                        prompt("Allow? [y/N] ");
                        asking = Some(approval);
                    }
                    DaemonMessage::ApprovalResolved { approval, approved, by } => {
                        // Still asking means someone else answered, so close the question.
                        if asking.take_if(|asked| *asked == approval).is_some()
                            && let (Some(approved), Some(by)) = (approved, by)
                        {
                            let answer = if approved { "Approved" } else { "Declined" };
                            println!("\n{}", dim(&format!("{answer} from another client ({by}).")));
                        }
                    }
                    DaemonMessage::Rejected { message } => println!("{}", dim(&message)),
                    DaemonMessage::Done { .. } => return Ok(()),
                    DaemonMessage::Cancelled => {
                        prompt(&speech.cut());
                        println!("{}", dim("Stopped. Nothing was saved."));
                        return Ok(());
                    }
                    DaemonMessage::Error { message } => {
                        prompt(&speech.cut());
                        bail!(message)
                    }
                    _ => {}
                },
                line = self.input.next_line(), if asking.is_some() => {
                    let answer = line?.unwrap_or_default().trim().to_lowercase();
                    if let Some(approval) = asking.take() {
                        self.link.send(ClientMessage::AnswerApproval {
                            approval,
                            approve: matches!(answer.as_str(), "y" | "yes"),
                            source: SOURCE.into(),
                        }).await?;
                    }
                }
                _ = self.interrupts.recv() => {
                    // A second Ctrl-C, or one before the turn has begun, leaves at once.
                    let Some(conversation) = self.conversation.clone().filter(|_| !stopping) else {
                        println!();
                        std::process::exit(INTERRUPTED);
                    };
                    stopping = true;
                    asking = None;
                    println!();
                    self.link.send(ClientMessage::CancelTurn { conversation }).await?;
                }
            }
        }
    }
}

/// From the first use on, Ctrl-C no longer ends the program; it arrives here instead.
fn interrupts() -> mpsc::UnboundedReceiver<()> {
    let (sender, receiver) = mpsc::unbounded_channel();
    tokio::spawn(async move { while tokio::signal::ctrl_c().await.is_ok() && sender.send(()).is_ok() {} });
    receiver
}

/// Lays out what Friday says: each method returns what to print. In a terminal the words
/// appear as they come. Piped to a file or a program, only whole blocks do.
struct Speech {
    live: bool,
    /// Printed, but not yet confirmed by a whole block.
    draft: String,
}

impl Speech {
    fn new(live: bool) -> Self {
        Self {
            live,
            draft: String::new(),
        }
    }

    fn piece(&mut self, text: &str) -> String {
        if !self.live {
            return String::new();
        }
        let begin = if self.draft.is_empty() { "friday> " } else { "" };
        self.draft.push_str(text);
        format!("{begin}{text}")
    }

    fn whole(&mut self, text: &str) -> String {
        match self.draft.strip_prefix(text) {
            // Already on screen. What's left, if anything, belongs to the next block.
            Some(rest) if !self.draft.is_empty() => {
                if rest.trim().is_empty() {
                    return self.cut();
                }
                self.draft = rest.to_string();
                String::new()
            }
            // Not what was printed (another model took over), or nothing was.
            _ => format!("{}friday> {text}\n", self.cut()),
        }
    }

    /// Ends the line if one was begun.
    fn cut(&mut self) -> String {
        let begun = !self.draft.is_empty();
        self.draft.clear();
        if begun { "\n".into() } else { String::new() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_words_are_not_repeated_by_the_whole_block() {
        let mut speech = Speech::new(true);
        assert_eq!(speech.piece("Good "), "friday> Good ");
        assert_eq!(speech.piece("morning. "), "morning. ");
        assert_eq!(speech.whole("Good morning. "), "\n");
        // The next block starts a line of its own, live or not.
        assert_eq!(speech.whole("All at once."), "friday> All at once.\n");
    }

    #[test]
    fn a_different_whole_block_replaces_the_draft() {
        let mut speech = Speech::new(true);
        speech.piece("I can't");
        assert_eq!(speech.whole("Sure."), "\nfriday> Sure.\n");
    }

    #[test]
    fn pipes_get_whole_blocks_only() {
        let mut speech = Speech::new(false);
        assert_eq!(speech.piece("Good "), "");
        assert_eq!(speech.whole("Good morning."), "friday> Good morning.\n");
        assert_eq!(speech.cut(), "");
    }
}
