//! Reading the user's mail. A use case of its own rather than part of a chat, so that a timer can
//! also call it one day. Mail is read when it's asked for, and never stored.
//!
//! What signs in to accounts is hidden by [`Email`] itself (`friday_domain::mail`).

use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use async_trait::async_trait;
use friday_domain::integrations::Account;
use friday_domain::mail::{Email, MailQuery};

use crate::integrations::Toolbox;

/// One account's mail. It can only be read.
#[async_trait]
pub trait Mailbox: Send + Sync {
    /// The newest that match, with their first words.
    async fn find(&self, query: &MailQuery) -> Result<Matches>;
    /// One email with all its text.
    async fn read(&self, id: &str) -> Result<Email>;
}

/// What one account answers.
#[derive(Debug, Default)]
pub struct Matches {
    pub mail: Vec<Email>,
    pub held_back: Option<HeldBack>,
    /// There can be more that match: there were too many to look through.
    pub stopped_early: bool,
}

/// Emails that match, and that the account doesn't let Friday read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldBack {
    /// It doesn't always count them all.
    pub at_least: usize,
    /// In words, such as "a suspicious sender".
    pub why: Vec<String>,
}

impl Matches {
    /// What the user should know, so that the answer doesn't look complete when it isn't.
    fn notes(&self) -> Vec<String> {
        let mut notes = Vec::new();
        if let Some(HeldBack { at_least, why }) = &self.held_back {
            let because = match why.is_empty() {
                true => String::new(),
                false => format!(" ({})", why.join(", ")),
            };
            notes.push(format!(
                "at least {at_least} more matched that Friday isn't allowed to read{because}; the user can look in \
                 their mail"
            ));
        }
        if self.stopped_early {
            notes.push("not everything was looked through; dates or other words would narrow it down".into());
        }
        notes
    }
}

#[derive(Debug, Default)]
pub struct FoundMail {
    /// Newest first.
    pub mail: Vec<(Account, Email)>,
    /// The accounts that couldn't be searched, and why.
    pub problems: Vec<(Account, String)>,
    /// What's missing from the accounts that were.
    pub notes: Vec<(Account, String)>,
}

pub struct MailService {
    toolbox: Arc<Toolbox>,
}

impl MailService {
    pub fn new(toolbox: Arc<Toolbox>) -> Self {
        Self { toolbox }
    }

    /// Looks in one account, or in all that are connected. One that fails doesn't hide what the
    /// others found.
    pub async fn find(&self, account: Option<Account>, query: &MailQuery) -> Result<FoundMail> {
        let mut found = FoundMail::default();
        for (account, mailbox) in self.mailboxes(account)? {
            match mailbox.find(query).await {
                Ok(matches) => {
                    let notes = matches.notes().into_iter().map(|note| (account, note));
                    found.notes.extend(notes);
                    found
                        .mail
                        .extend(matches.mail.into_iter().map(|email| (account, email)));
                }
                Err(err) => found.problems.push((account, format!("{err:#}"))),
            }
        }
        found.mail.sort_by_key(|(_, email)| std::cmp::Reverse(email.at));
        found.mail.truncate(query.most());
        match (found.mail.is_empty(), found.problems.first()) {
            (true, Some((account, problem))) => bail!("couldn't search {account}: {problem}"),
            _ => Ok(found),
        }
    }

    pub async fn read(&self, account: Account, id: &str) -> Result<Email> {
        let (_, mailbox) = self.mailboxes(Some(account))?.remove(0);
        let email = mailbox.read(id).await;
        email.with_context(|| format!("couldn't read that email from {account}"))
    }

    /// At least one.
    fn mailboxes(&self, wanted: Option<Account>) -> Result<Vec<(Account, Arc<dyn Mailbox>)>> {
        let mut open = self.toolbox.mailboxes();
        open.retain(|(account, _)| wanted.is_none_or(|wanted| wanted == *account));
        if open.is_empty() {
            let which = match wanted {
                Some(account) => account.to_string(),
                None => "google".into(),
            };
            return Err(anyhow!(
                "no mail is connected; the user can connect it in Settings → Connections, or with \
                 `friday integrations connect {which}`"
            ));
        }
        Ok(open)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use friday_domain::Timestamp;
    use friday_domain::mail::ReceivedEmail;

    struct Pretend(Result<&'static str, &'static str>);

    #[async_trait]
    impl Mailbox for Pretend {
        async fn find(&self, _query: &MailQuery) -> Result<Matches> {
            let subject = self.0.map_err(|err| anyhow!(err))?;
            let email = |day: u32| {
                Email::new(ReceivedEmail {
                    id: day.to_string(),
                    from: "someone".into(),
                    to: "me".into(),
                    subject: format!("{subject} {day}"),
                    at: Timestamp::parse(&format!("2027-01-0{day}T00:00:00Z")).unwrap(),
                    unread: false,
                    text: String::new(),
                    link: None,
                })
            };
            Ok(Matches {
                mail: vec![email(1), email(3)],
                held_back: Some(HeldBack {
                    at_least: 2,
                    why: vec!["encrypted".into()],
                }),
                stopped_early: subject == "many",
            })
        }
        async fn read(&self, _id: &str) -> Result<Email> {
            bail!("no such email")
        }
    }

    fn query(most: usize) -> MailQuery {
        MailQuery::new("", None, Some(most)).unwrap()
    }

    #[tokio::test]
    async fn finds_the_newest_first_and_says_what_is_missing() {
        let toolbox = Arc::new(Toolbox::default());
        let service = MailService::new(toolbox.clone());
        let nothing = service.find(None, &query(5)).await.unwrap_err().to_string();
        assert!(nothing.contains("friday integrations connect google"), "{nothing}");

        toolbox.set_mailbox(Account::Google, Arc::new(Pretend(Ok("hello"))));
        let found = service.find(None, &query(5)).await.unwrap();
        let ids: Vec<_> = found.mail.iter().map(|(_, email)| email.id.as_str()).collect();
        assert_eq!(ids, ["3", "1"]);
        assert_eq!(service.find(None, &query(1)).await.unwrap().mail.len(), 1);
        let [(Account::Google, note)] = &found.notes[..] else {
            panic!("{:?}", found.notes);
        };
        assert!(
            note.contains("at least 2 more") && note.contains("(encrypted)"),
            "{note}"
        );
        let err = service.read(Account::Google, "9").await.unwrap_err();
        assert!(format!("{err:#}").contains("no such email"));

        toolbox.set_mailbox(Account::Google, Arc::new(Pretend(Ok("many"))));
        assert_eq!(service.find(None, &query(5)).await.unwrap().notes.len(), 2);

        toolbox.set_mailbox(Account::Google, Arc::new(Pretend(Err("signed out"))));
        let failed = service.find(None, &query(5)).await.unwrap_err().to_string();
        assert!(failed.contains("signed out"), "{failed}");

        toolbox.remove(&Account::Google.integration());
        assert!(service.find(None, &query(5)).await.is_err());
    }
}
