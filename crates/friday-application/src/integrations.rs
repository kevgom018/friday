//! Use cases for integrations: connect, disconnect, refresh, and see how each is doing. An
//! integration that's missing, slow or broken shows a problem here and stops nothing else.
//!
//! There are two kinds: other people's programs, listed in the settings, and the user's
//! accounts, which are always listed. What an account has is copied into Friday's records when
//! it's connected, when the user refreshes it, and on a timer.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use friday_domain::events::DomainEvent;
use friday_domain::integrations::{
    Account, FoundMailAccount, Integration, IntegrationName, IntegrationRepository, IntegrationState, MailAccount,
};
use friday_domain::settings::SettingsRepository;
use tokio::sync::watch;

use crate::imports::{Copied, ImportService};
use crate::ports::{
    AccountItems, Clock, EventPublisher, IntegrationHost, IntegrationKind, Mailbox, Opened, Tool, ToolRegistry,
};
use crate::time::wait_by_the_clock;

/// How often to read the accounts again.
const RENEW_EVERY: Duration = Duration::from_secs(30 * 60);
/// How soon after a failure, such as starting before the network is up. It doubles each time, up
/// to the usual.
const RETRY_AFTER: Duration = Duration::from_secs(2 * 60);

/// What connected integrations offer right now: tools, and the accounts' mailboxes.
#[derive(Default)]
pub struct Toolbox {
    tools: RwLock<BTreeMap<IntegrationName, Vec<Arc<dyn Tool>>>>,
    mailboxes: Mutex<HashMap<Account, Arc<dyn Mailbox>>>,
    /// How each account that's connected is doing, whether it has a mailbox or not.
    connected: Mutex<HashMap<Account, Integration>>,
}

impl Toolbox {
    pub fn set(&self, name: &IntegrationName, tools: Vec<Arc<dyn Tool>>) {
        let mut all = self.tools.write().unwrap_or_else(PoisonError::into_inner);
        all.insert(name.clone(), tools);
    }

    pub fn set_mailbox(&self, account: Account, mailbox: Arc<dyn Mailbox>) {
        let mut all = self.mailboxes.lock().unwrap_or_else(PoisonError::into_inner);
        all.insert(account, mailbox);
    }

    pub fn mailboxes(&self) -> Vec<(Account, Arc<dyn Mailbox>)> {
        let all = self.mailboxes.lock().unwrap_or_else(PoisonError::into_inner);
        all.iter()
            .map(|(account, mailbox)| (*account, mailbox.clone()))
            .collect()
    }

    /// Remembers how an account is doing now.
    pub fn note(&self, integration: &Integration) {
        let Some(account) = Account::of(&integration.name) else {
            return;
        };
        let mut all = self.connected.lock().unwrap_or_else(PoisonError::into_inner);
        match integration.connected {
            true => all.insert(account, integration.clone()),
            false => all.remove(&account),
        };
    }

    /// An account, if it's connected.
    pub fn connected(&self, account: Account) -> Option<Integration> {
        let all = self.connected.lock().unwrap_or_else(PoisonError::into_inner);
        all.get(&account).cloned()
    }

    pub fn remove(&self, name: &IntegrationName) {
        let mut all = self.tools.write().unwrap_or_else(PoisonError::into_inner);
        all.remove(name);
        if let Some(account) = Account::of(name) {
            let mut mailboxes = self.mailboxes.lock().unwrap_or_else(PoisonError::into_inner);
            mailboxes.remove(&account);
        }
    }

    pub fn count(&self, name: &IntegrationName) -> usize {
        let all = self.tools.read().unwrap_or_else(PoisonError::into_inner);
        all.get(name).map_or(0, Vec::len)
    }

    /// Friday's own tools plus these.
    pub fn added_to(&self, own: &ToolRegistry) -> ToolRegistry {
        let mut registry = own.clone();
        let all = self.tools.read().unwrap_or_else(PoisonError::into_inner);
        for tool in all.values().flatten() {
            registry.add(tool.clone());
        }
        registry
    }
}

/// An account in the Mail app, and whether it's the one that Friday reads.
#[derive(Debug, Clone, PartialEq)]
pub struct MailAccountView {
    pub account: FoundMailAccount,
    /// What the user said about the one they chose.
    pub chosen: Option<MailAccount>,
}

/// An integration, and how many tools it offers now.
#[derive(Debug, Clone, PartialEq)]
pub struct IntegrationView {
    pub integration: Integration,
    pub tools: usize,
}

pub struct IntegrationService {
    repository: Arc<dyn IntegrationRepository>,
    settings: Arc<dyn SettingsRepository>,
    host: Arc<dyn IntegrationHost>,
    toolbox: Arc<Toolbox>,
    imports: ImportService,
    events: Arc<dyn EventPublisher>,
    clock: Arc<dyn Clock>,
    /// Where to read the items of the accounts that are open.
    items: Mutex<HashMap<Account, Arc<dyn AccountItems>>>,
    /// Held while one integration changes, so two clients can't connect and disconnect it at
    /// once. One lock each: a slow server only holds up itself.
    changing: Mutex<HashMap<IntegrationName, Arc<tokio::sync::Mutex<()>>>>,
    started: AtomicBool,
    /// Whether the ones that were connected have been opened (or failed to).
    ready: watch::Sender<bool>,
}

impl IntegrationService {
    pub fn new(
        repository: Arc<dyn IntegrationRepository>,
        settings: Arc<dyn SettingsRepository>,
        host: Arc<dyn IntegrationHost>,
        toolbox: Arc<Toolbox>,
        imports: ImportService,
        events: Arc<dyn EventPublisher>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            repository,
            settings,
            host,
            toolbox,
            imports,
            events,
            clock,
            items: Mutex::default(),
            changing: Mutex::default(),
            started: AtomicBool::new(false),
            ready: watch::Sender::new(false),
        }
    }

    /// The accounts that this computer can have, then every integration in the settings, by name.
    pub async fn list(&self) -> Result<Vec<IntegrationView>> {
        let settings = self.settings.load().await?;
        let mut saved = self.saved().await?;
        let mut accounts = Vec::new();
        for account in Account::ALL {
            if self.host.offers(*account).await {
                accounts.push(account.integration());
            }
        }
        Ok(accounts
            .iter()
            .chain(settings.integrations.keys())
            .map(|name| {
                let integration = saved.remove(name).unwrap_or_else(|| Integration::new(name.clone()));
                self.view(integration)
            })
            .collect())
    }

    /// Starts it, asks what it offers and copies its items. If that fails, it isn't connected.
    pub async fn connect(&self, given: &str) -> Result<IntegrationView> {
        let (name, kind) = self.configured(given).await?;
        let _changing = self.change(&name).await;
        let integration = self.find(&name).await?;
        self.open_first(integration, &kind).await
    }

    async fn open_first(&self, mut integration: Integration, kind: &IntegrationKind) -> Result<IntegrationView> {
        let name = integration.name.clone();
        let (tools, problem) = match self.host.open(&name, kind).await {
            Ok(opened) => {
                let problem = self.copy(&mut integration, opened.items.clone()).await.err();
                (Some(opened), problem)
            }
            Err(err) => (None, Some(err)),
        };
        if let Some(err) = problem {
            if integration.connected {
                integration.failed(&format!("{err:#}"))?;
                self.keep(integration, tools).await?;
            } else {
                self.host.close(&name).await;
            }
            return Err(err.context(format!("could not connect `{name}`")));
        }
        integration.connect(self.clock.now());
        self.keep(integration, tools).await
    }

    /// The accounts in the Mail app, for the user to choose one. macOS may ask them first whether Friday
    /// may use it.
    pub async fn mail_accounts(&self) -> Result<Vec<MailAccountView>> {
        self.expect_offered(Account::Mail).await?;
        let found = self.host.mail_accounts().await?;
        let chosen = self.find(&Account::Mail.integration()).await?.mail_account.clone();
        Ok(found
            .into_iter()
            .map(|account| MailAccountView {
                chosen: chosen.clone().filter(|chosen| chosen.id == account.id),
                account,
            })
            .collect())
    }

    /// Reads this account of the Mail app from now on, and no other, and connects it. `is_outlook` says
    /// that it's what the user calls their Outlook mail.
    pub async fn choose_mail_account(&self, id: &str, is_outlook: bool) -> Result<IntegrationView> {
        self.expect_offered(Account::Mail).await?;
        let found = self.host.mail_accounts().await?;
        let found = found.into_iter().find(|account| account.id == id);
        let found = found.context("Mail doesn't have that account any more; look at the list again")?;
        let name = Account::Mail.integration();
        let _changing = self.change(&name).await;
        let mut integration = self.find(&name).await?;
        integration.choose_mail_account(MailAccount {
            id: found.id,
            name: found.name,
            is_outlook,
        });
        // If the new one can't be opened, the old one mustn't go on being read.
        self.toolbox.remove(&name);
        self.open_first(integration, &IntegrationKind::MailApp(id.to_string()))
            .await
    }

    async fn expect_offered(&self, account: Account) -> Result<()> {
        if !self.host.offers(account).await {
            bail!("`{account}` reads Apple's Mail app, which only a Mac has");
        }
        Ok(())
    }

    /// What disconnecting it would delete, for the user to know before they do it. `None` for one
    /// whose copies stay.
    pub async fn before_disconnecting(&self, given: &str) -> Result<Option<Copied>> {
        match Account::of(&IntegrationName::new(given)?) {
            Some(account) if account.is_forgotten_when_disconnected() => Ok(Some(self.imports.copied(account).await?)),
            _ => Ok(None),
        }
    }

    /// Stops it and forgets its tools, and for an account how to sign in. What was copied from it
    /// stays, unless the account [doesn't allow that](Account::is_forgotten_when_disconnected). Works
    /// even if it's no longer in the settings.
    pub async fn disconnect(&self, given: &str) -> Result<IntegrationView> {
        let name = IntegrationName::new(given)?;
        if !self.saved().await?.contains_key(&name) {
            self.configured(given).await?;
        }
        let _changing = self.change(&name).await;
        let mut integration = self.find(&name).await?;
        self.toolbox.remove(&name);
        self.host.close(&name).await;
        integration.disconnect();
        let view = self.keep(integration, None).await?;
        if let Some(account) = Account::of(&name) {
            self.items().remove(&account);
            if account.is_forgotten_when_disconnected() {
                self.imports.forget(account).await?;
            }
            self.host
                .sign_out(account)
                .await
                .with_context(|| format!("`{name}` is disconnected, but its sign-in is still saved"))?;
        }
        Ok(view)
    }

    /// Starts it again and copies its items. A failure is saved and returned as part of the
    /// integration.
    pub async fn refresh(&self, given: &str) -> Result<IntegrationView> {
        let (name, kind) = self.configured(given).await?;
        let _changing = self.change(&name).await;
        let integration = self.find(&name).await?;
        integration.expect_connected()?;
        self.reopen(integration, &kind).await
    }

    /// What starting Friday does with one that was connected. One that's only read when somebody asks is
    /// left alone: looking at it could open a program in front of the user.
    async fn resume(&self, given: &str) -> Result<IntegrationView> {
        if Account::of(&IntegrationName::new(given)?).is_none_or(Account::is_copied) {
            return self.refresh(given).await;
        }
        let (name, kind) = self.configured(given).await?;
        let _changing = self.change(&name).await;
        let integration = self.find(&name).await?;
        integration.expect_connected()?;
        match self.host.open(&name, &kind).await {
            Ok(opened) => self.keep(integration, Some(opened)).await,
            Err(err) => self.outcome(integration, None, Err(err)).await,
        }
    }

    /// Reads only these calendars of an account from now on, and copies what's in them at once. What
    /// came from the others goes.
    pub async fn choose_calendars(&self, given: &str, ids: &[String]) -> Result<IntegrationView> {
        let (name, kind) = self.configured(given).await?;
        let _changing = self.change(&name).await;
        let mut integration = self.find(&name).await?;
        integration.choose_calendars(ids)?;
        // The choice counts even if the account can't be read right now.
        self.repository.save(&integration).await?;
        let items = Account::of(&name).and_then(|account| self.items().get(&account).cloned());
        match items {
            Some(items) => {
                let copied = self.copy(&mut integration, Some(items)).await;
                self.outcome(integration, None, copied).await
            }
            None => self.reopen(integration, &kind).await,
        }
    }

    async fn reopen(&self, mut integration: Integration, kind: &IntegrationKind) -> Result<IntegrationView> {
        match self.host.open(&integration.name, kind).await {
            Ok(opened) => {
                let copied = self.copy(&mut integration, opened.items.clone()).await;
                self.outcome(integration, Some(opened), copied).await
            }
            // Its tools stay: calling one starts it again, or says what's wrong.
            Err(err) => self.outcome(integration, None, Err(err)).await,
        }
    }

    /// Copies an account's items again, without stopping what a turn may be using.
    async fn renew(&self, account: Account) -> Result<IntegrationView> {
        let name = account.integration();
        let items = self.items().get(&account).cloned();
        let Some(items) = items else {
            return self.refresh(name.as_str()).await;
        };
        let _changing = self.change(&name).await;
        let mut integration = self.find(&name).await?;
        integration.expect_connected()?;
        let copied = self.copy(&mut integration, Some(items)).await;
        self.outcome(integration, None, copied).await
    }

    async fn outcome(
        &self,
        mut integration: Integration,
        opened: Option<Opened>,
        result: Result<()>,
    ) -> Result<IntegrationView> {
        match result {
            Ok(()) => integration.refreshed(self.clock.now())?,
            Err(err) => integration.failed(&format!("{err:#}"))?,
        }
        self.keep(integration, opened).await
    }

    /// Copies what an account has now. The others have nothing to copy.
    async fn copy(&self, integration: &mut Integration, items: Option<Arc<dyn AccountItems>>) -> Result<()> {
        match items {
            Some(items) => self.imports.import(integration, items.as_ref()).await,
            None => Ok(()),
        }
    }

    /// Opens the ones that were connected, in the background, and then keeps the accounts up to
    /// date. Only the first call does it.
    pub fn start(self: &Arc<Self>) {
        if self.started.swap(true, Ordering::SeqCst) {
            return;
        }
        let service = self.clone();
        tokio::spawn(async move {
            if let Err(err) = service.open_connected().await {
                tracing::warn!("could not start the integrations: {err:#}");
            }
            service.ready.send_replace(true);
            service.keep_up_to_date().await;
        });
    }

    /// Never ends. Between rounds it only sleeps (NFR-1).
    async fn keep_up_to_date(&self) {
        let mut wait = RETRY_AFTER;
        loop {
            let until_next = if self.any_failing().await { wait } else { RENEW_EVERY };
            wait_by_the_clock(self.clock.as_ref(), until_next).await;
            let mut all_well = true;
            for account in Account::ALL.iter().filter(|account| account.is_copied()) {
                let connected = self
                    .find(&account.integration())
                    .await
                    .is_ok_and(|found| found.connected);
                if !connected {
                    continue;
                }
                match self.renew(*account).await {
                    Ok(view) => all_well &= view.integration.state() != IntegrationState::Failing,
                    Err(err) => {
                        all_well = false;
                        tracing::warn!("could not refresh `{account}`: {err:#}");
                    }
                }
            }
            wait = match all_well {
                true => RETRY_AFTER,
                false => (wait * 2).min(RENEW_EVERY),
            };
        }
    }

    async fn any_failing(&self) -> bool {
        let saved = self.saved().await.unwrap_or_default();
        let failing = |account: &Account| {
            let found = saved.get(&account.integration());
            found.is_some_and(|found| found.state() == IntegrationState::Failing)
        };
        // The others aren't tried again until somebody asks.
        Account::ALL.iter().filter(|account| account.is_copied()).any(failing)
    }

    /// Waits for [`start`](Self::start) to finish, but no longer than `patience`.
    pub async fn ready(self: &Arc<Self>, patience: Duration) {
        self.start();
        let mut ready = self.ready.subscribe();
        let _ = tokio::time::timeout(patience, ready.wait_for(|ready| *ready)).await;
    }

    async fn open_connected(self: &Arc<Self>) -> Result<()> {
        let mut opening = tokio::task::JoinSet::new();
        for view in self.list().await? {
            if view.integration.connected {
                let service = self.clone();
                opening.spawn(async move {
                    let name = &view.integration.name;
                    match service.resume(name.as_str()).await {
                        Ok(view) if view.integration.state() == IntegrationState::Failing => {
                            tracing::warn!("the `{name}` integration didn't start; see `friday integrations`");
                        }
                        Ok(_) => {}
                        Err(err) => tracing::warn!("could not refresh `{name}`: {err:#}"),
                    }
                });
            }
        }
        while opening.join_next().await.is_some() {}
        Ok(())
    }

    async fn saved(&self) -> Result<BTreeMap<IntegrationName, Integration>> {
        let saved = self.repository.list().await?;
        Ok(saved.into_iter().map(|one| (one.name.clone(), one)).collect())
    }

    async fn find(&self, name: &IntegrationName) -> Result<Integration> {
        let saved = self.saved().await?.remove(name);
        Ok(saved.unwrap_or_else(|| Integration::new(name.clone())))
    }

    async fn configured(&self, given: &str) -> Result<(IntegrationName, IntegrationKind)> {
        let name = IntegrationName::new(given)?;
        match Account::of(&name) {
            Some(Account::Mail) => {
                self.expect_offered(Account::Mail).await?;
                let chosen = self.find(&name).await?.mail_account.clone();
                let chosen = chosen.context(
                    "choose which account in Mail Friday may read: `friday integrations connect mail`, or in the \
                     app's Settings → Connections",
                )?;
                return Ok((name, IntegrationKind::MailApp(chosen.id)));
            }
            Some(account) => return Ok((name, IntegrationKind::Account(account))),
            None => {}
        }
        let mut settings = self.settings.load().await?;
        let found = settings
            .integrations
            .remove(&name)
            .with_context(|| format!("no integration named `{name}`; add [integrations.{name}] to friday.toml"))?;
        Ok((name, IntegrationKind::Program(found)))
    }

    fn items(&self) -> MutexGuard<'_, HashMap<Account, Arc<dyn AccountItems>>> {
        self.items.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn change(&self, name: &IntegrationName) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = {
            let mut all = self.changing.lock().unwrap_or_else(PoisonError::into_inner);
            all.entry(name.clone()).or_default().clone()
        };
        lock.lock_owned().await
    }

    /// Saves it and tells everyone.
    async fn keep(&self, integration: Integration, opened: Option<Opened>) -> Result<IntegrationView> {
        self.repository.save(&integration).await?;
        self.toolbox.note(&integration);
        if let Some(opened) = opened {
            self.toolbox.set(&integration.name, opened.tools);
            if let Some(account) = Account::of(&integration.name) {
                if let Some(items) = opened.items {
                    self.items().insert(account, items);
                }
                if let Some(mailbox) = opened.mailbox {
                    self.toolbox.set_mailbox(account, mailbox);
                }
            }
        }
        let view = self.view(integration);
        self.events.publish(DomainEvent::IntegrationChanged {
            integration: view.integration.clone(),
            tools: view.tools,
        });
        Ok(view)
    }

    fn view(&self, integration: Integration) -> IntegrationView {
        IntegrationView {
            tools: self.toolbox.count(&integration.name),
            integration,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use async_trait::async_trait;
    use friday_domain::Title;
    use friday_domain::settings::{IntegrationSettings, Settings, SettingsChanges};
    use friday_domain::work::{
        Arrange, DueDate, Edit, ImportWindow, ImportedTask, Reconcile, Task, TaskId, TaskImport, TaskRepository,
    };

    use crate::ports::{FoundItems, SystemClock};
    use crate::testing::{Echo, NoCalendar, NoEvents, NoPlan};

    #[derive(Default)]
    struct MemoryTasks(Mutex<Vec<Task>>);

    #[async_trait]
    impl TaskRepository for MemoryTasks {
        async fn add(&self, _task: &Task) -> Result<()> {
            unimplemented!()
        }
        async fn find(&self, _id: TaskId) -> Result<Option<Task>> {
            unimplemented!()
        }
        async fn ids_starting_with(&self, _prefix: &str) -> Result<Vec<TaskId>> {
            unimplemented!()
        }
        async fn list(&self, _include_closed: bool) -> Result<Vec<Task>> {
            unimplemented!()
        }
        async fn update(&self, _id: TaskId, _edit: Edit<'_, Task>) -> Result<Option<Task>> {
            unimplemented!()
        }
        async fn import(&self, _source: &str, reconcile: Reconcile<'_, Task>) -> Result<usize> {
            let mut all = self.0.lock().unwrap();
            let changed = reconcile(all.clone());
            let count = changed.len();
            for task in changed {
                all.retain(|old| old.id != task.id);
                all.push(task);
            }
            Ok(count)
        }
        async fn arrange(&self, _arrange: Arrange<'_>) -> Result<()> {
            unimplemented!()
        }
    }

    /// One assignment due today, unless reading it fails.
    #[derive(Default)]
    struct Course {
        expired: AtomicBool,
    }

    #[async_trait]
    impl AccountItems for Course {
        async fn fetch(&self, window: ImportWindow, _calendars: Option<&[String]>) -> Result<FoundItems> {
            if self.expired.load(Ordering::SeqCst) {
                bail!("sign in again");
            }
            let essay = ImportedTask {
                external_id: "assign:1".into(),
                title: Title::new("Essay").unwrap(),
                due: Some(DueDate::Day(window.from)),
                description: None,
                link: None,
                submitted: None,
            };
            Ok(FoundItems {
                tasks: TaskImport {
                    tasks: vec![essay],
                    ..Default::default()
                },
                ..Default::default()
            })
        }
    }

    #[derive(Default)]
    struct MemoryIntegrations(Mutex<BTreeMap<IntegrationName, Integration>>);

    #[async_trait]
    impl IntegrationRepository for MemoryIntegrations {
        async fn list(&self) -> Result<Vec<Integration>> {
            Ok(self.0.lock().unwrap().values().cloned().collect())
        }
        async fn save(&self, integration: &Integration) -> Result<()> {
            let mut all = self.0.lock().unwrap();
            all.insert(integration.name.clone(), integration.clone());
            Ok(())
        }
    }

    /// `friday.toml` with these integrations in it.
    struct Listed(Vec<&'static str>);

    #[async_trait]
    impl SettingsRepository for Listed {
        async fn load(&self) -> Result<Settings> {
            let one = IntegrationSettings {
                command: "server".into(),
                args: vec![],
                trusted: false,
            };
            Ok(Settings {
                integrations: self.0.iter().map(|name| (named(name), one.clone())).collect(),
                ..Default::default()
            })
        }
        async fn edit(&self, _changes: &SettingsChanges) -> Result<Settings> {
            unimplemented!()
        }
        async fn create_example(&self) -> Result<bool> {
            unimplemented!()
        }
        fn location(&self) -> String {
            unimplemented!()
        }
        fn exists(&self) -> bool {
            true
        }
    }

    /// Offers one tool per server, except that `broken` ones fail and `stuck` never answers.
    #[derive(Default)]
    struct FakeHost {
        broken: AtomicBool,
        /// Not on a Mac.
        is_elsewhere: AtomicBool,
        course: Arc<Course>,
        log: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl IntegrationHost for FakeHost {
        async fn open(&self, name: &IntegrationName, kind: &IntegrationKind) -> Result<Opened> {
            self.log.lock().unwrap().push(format!("open {name}"));
            if name.as_str() == "stuck" {
                std::future::pending::<()>().await;
            }
            if self.broken.load(Ordering::SeqCst) {
                bail!("it's broken");
            }
            Ok(Opened {
                tools: vec![Arc::new(Echo {
                    confirm: false,
                    private: Default::default(),
                })],
                items: match kind {
                    IntegrationKind::Account(_) | IntegrationKind::MailApp(_) => Some(self.course.clone()),
                    IntegrationKind::Program(_) => None,
                },
                mailbox: None,
            })
        }
        async fn close(&self, name: &IntegrationName) {
            self.log.lock().unwrap().push(format!("close {name}"));
        }
        async fn sign_out(&self, account: Account) -> Result<()> {
            self.log.lock().unwrap().push(format!("sign out {account}"));
            Ok(())
        }
        async fn offers(&self, account: Account) -> bool {
            account != Account::Mail || !self.is_elsewhere.load(Ordering::SeqCst)
        }
        async fn mail_accounts(&self) -> Result<Vec<FoundMailAccount>> {
            self.log.lock().unwrap().push("ask Mail".into());
            let account = |id: &str| FoundMailAccount {
                id: id.into(),
                name: id.to_uppercase(),
                may_be_outlook: id == "school",
            };
            Ok(vec![account("school"), account("home")])
        }
    }

    fn named(name: &str) -> IntegrationName {
        IntegrationName::new(name).unwrap()
    }

    struct World {
        service: Arc<IntegrationService>,
        repository: Arc<MemoryIntegrations>,
        host: Arc<FakeHost>,
        toolbox: Arc<Toolbox>,
        tasks: Arc<MemoryTasks>,
    }

    impl World {
        fn new(listed: &[&'static str]) -> Self {
            Self::after(Arc::default(), listed)
        }

        /// Friday started again, with what was saved before.
        fn after(repository: Arc<MemoryIntegrations>, listed: &[&'static str]) -> Self {
            let (host, toolbox) = (Arc::new(FakeHost::default()), Arc::new(Toolbox::default()));
            let tasks = Arc::new(MemoryTasks::default());
            let service = IntegrationService::new(
                repository.clone(),
                Arc::new(Listed(listed.to_vec())),
                host.clone(),
                toolbox.clone(),
                ImportService::new(
                    tasks.clone(),
                    Arc::new(NoCalendar),
                    Arc::new(NoPlan),
                    Arc::new(NoEvents),
                    Arc::new(SystemClock),
                ),
                Arc::new(NoEvents),
                Arc::new(SystemClock),
            );
            Self {
                service: Arc::new(service),
                repository,
                host,
                toolbox,
                tasks,
            }
        }

        /// How one that isn't an account is doing, by its place in the settings.
        async fn listed(&self, index: usize) -> Integration {
            let all = self.service.list().await.unwrap();
            all[Account::ALL.len() + index].integration.clone()
        }

        fn log(&self) -> Vec<String> {
            self.host.log.lock().unwrap().clone()
        }
    }

    #[tokio::test]
    async fn nothing_starts_until_the_user_connects_it() {
        let world = World::new(&["weather"]);
        world.service.ready(Duration::from_secs(5)).await;
        assert_eq!(world.listed(0).await.state(), IntegrationState::Disconnected);
        assert!(world.log().is_empty());

        assert_eq!(world.service.connect("weather").await.unwrap().tools, 1);
        assert_eq!(world.toolbox.added_to(&ToolRegistry::new()).specs().len(), 1);

        world.service.disconnect("weather").await.unwrap();
        assert!(world.toolbox.added_to(&ToolRegistry::new()).specs().is_empty());
        assert_eq!(world.log(), ["open weather", "close weather"]);
    }

    #[tokio::test]
    async fn a_failed_refresh_is_kept_and_a_failed_connect_is_not() {
        let world = World::new(&["weather", "news"]);
        world.service.connect("weather").await.unwrap();
        world.host.broken.store(true, Ordering::SeqCst);

        let failing = world.service.refresh("weather").await.unwrap();
        assert_eq!(failing.integration.state(), IntegrationState::Failing);
        assert_eq!(failing.integration.problem.as_deref(), Some("it's broken"));
        assert!(failing.integration.last_refresh.is_some());

        let err = world.service.connect("news").await.unwrap_err();
        assert_eq!(format!("{err:#}"), "could not connect `news`: it's broken");
        assert_eq!(world.listed(0).await.state(), IntegrationState::Disconnected);

        let err = world.service.refresh("news").await.unwrap_err();
        assert!(err.to_string().contains("friday integrations connect news"), "{err}");
        let err = world.service.connect("other").await.unwrap_err();
        assert!(err.to_string().contains("[integrations.other]"), "{err}");
    }

    #[tokio::test]
    async fn after_a_restart_connected_ones_open_and_a_stuck_one_holds_up_nothing() {
        let before = World::new(&["weather", "idle"]);
        before.service.connect("weather").await.unwrap();
        // As if it had worked once.
        let mut stuck = Integration::new(named("stuck"));
        stuck.connect(SystemClock.now());
        before.repository.save(&stuck).await.unwrap();

        let after = World::after(before.repository, &["weather", "idle", "stuck"]);
        let began = std::time::Instant::now();
        after.service.ready(Duration::from_millis(200)).await;
        assert!(began.elapsed() < Duration::from_secs(5));
        assert_eq!(after.toolbox.count(&named("weather")), 1);
        let mut log = after.log();
        log.sort();
        assert_eq!(log, ["open stuck", "open weather"]);
    }

    #[tokio::test]
    async fn an_account_is_copied_when_connected_and_again_without_stopping_it() {
        let world = World::new(&[]);
        let moodle = &world.service.list().await.unwrap()[0];
        assert_eq!(moodle.integration.name.as_str(), "moodle");
        assert_eq!(moodle.integration.state(), IntegrationState::Disconnected);

        world.service.connect("moodle").await.unwrap();
        world.service.renew(Account::Moodle).await.unwrap();
        assert_eq!(world.tasks.0.lock().unwrap().len(), 1);
        assert_eq!(world.log(), ["open moodle"], "it wasn't started again");

        world.host.course.expired.store(true, Ordering::SeqCst);
        let failing = world.service.renew(Account::Moodle).await.unwrap();
        assert_eq!(failing.integration.problem.as_deref(), Some("sign in again"));
        assert!(world.service.any_failing().await);

        world.service.disconnect("moodle").await.unwrap();
        assert_eq!(world.log(), ["open moodle", "close moodle", "sign out moodle"]);
        assert!(world.service.renew(Account::Moodle).await.is_err());
        assert_eq!(world.tasks.0.lock().unwrap().len(), 1, "what was copied stays");
    }

    #[tokio::test]
    async fn the_user_chooses_one_account_in_mail_and_nothing_looks_at_it_by_itself() {
        let world = World::new(&[]);
        let err = world.service.connect("mail").await.unwrap_err().to_string();
        assert!(err.contains("choose which account"), "{err}");
        assert!(world.log().is_empty(), "nothing was opened: {:?}", world.log());

        let found = world.service.mail_accounts().await.unwrap();
        assert!(found.iter().all(|one| one.chosen.is_none()) && found[0].account.may_be_outlook);
        assert!(world.service.choose_mail_account("other", true).await.is_err());
        let view = world.service.choose_mail_account("school", true).await.unwrap();
        assert_eq!(view.integration.state(), IntegrationState::Connected);
        let chosen = view.integration.mail_account.clone().unwrap();
        assert_eq!((chosen.name.as_str(), chosen.is_outlook), ("SCHOOL", true));
        let found = world.service.mail_accounts().await.unwrap();
        assert_eq!(found[0].chosen, Some(chosen));
        assert_eq!(found[1].chosen, None);

        // After a restart it's ready, and it wasn't read.
        world.host.course.expired.store(true, Ordering::SeqCst);
        let after = World::after(world.repository.clone(), &[]);
        after.host.course.expired.store(true, Ordering::SeqCst);
        after.service.ready(Duration::from_secs(5)).await;
        assert_eq!(after.log(), ["open mail"]);
        assert_eq!(
            after.service.find(&named("mail")).await.unwrap().state(),
            IntegrationState::Connected
        );
        // A refresh that the user asks for does look.
        let failing = after.service.refresh("mail").await.unwrap();
        assert_eq!(failing.integration.state(), IntegrationState::Failing);
        assert!(!after.service.any_failing().await, "so it isn't tried again and again");

        let view = after.service.disconnect("mail").await.unwrap();
        assert_eq!(view.integration.mail_account, None);
        assert!(after.toolbox.connected(Account::Mail).is_none());
    }

    #[tokio::test]
    async fn without_a_mail_app_it_is_not_offered() {
        let world = World::new(&[]);
        world.host.is_elsewhere.store(true, Ordering::SeqCst);
        let all = world.service.list().await.unwrap();
        assert!(all.iter().all(|view| view.integration.name.as_str() != "mail"));
        for refused in [
            world.service.connect("mail").await.err(),
            world.service.mail_accounts().await.err(),
            world.service.choose_mail_account("school", true).await.err(),
        ] {
            assert!(refused.unwrap().to_string().contains("only a Mac"));
        }
        assert!(world.log().is_empty());
    }

    #[tokio::test]
    async fn an_account_that_cannot_be_read_is_not_connected() {
        let world = World::new(&[]);
        world.host.course.expired.store(true, Ordering::SeqCst);
        let err = world.service.connect("moodle").await.unwrap_err();
        assert_eq!(format!("{err:#}"), "could not connect `moodle`: sign in again");
        let moodle = &world.service.list().await.unwrap()[0];
        assert_eq!(moodle.integration.state(), IntegrationState::Disconnected);
        assert_eq!(world.log(), ["open moodle", "close moodle"]);
    }

    #[tokio::test]
    async fn one_that_left_the_settings_can_still_be_disconnected() {
        let before = World::new(&["weather"]);
        before.service.connect("weather").await.unwrap();
        let after = World::after(before.repository, &[]);
        after.service.ready(Duration::from_secs(5)).await;
        assert!(after.log().is_empty(), "it isn't listed, so it isn't started");
        let view = after.service.disconnect("weather").await.unwrap();
        assert_eq!(view.integration.state(), IntegrationState::Disconnected);
    }
}
