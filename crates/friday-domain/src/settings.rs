//! **Settings**: which model Friday uses and how she behaves. The user owns them, in
//! `friday.toml`. Keys are never part of the settings: they're credentials, kept in the OS
//! keychain (docs/decisions/0005-secrets-in-os-keychain.md).

use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use url::{Host, Url};

use crate::backups::{BackupChanges, BackupSettings};
use crate::cloud::CloudSettings;
use crate::devices::{RemoteChanges, RemoteSettings};
use crate::integrations::{Account, IntegrationName};
use crate::planning::{Preferences, weekday};
use crate::schedule::short_name;
use crate::shared::Change;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    /// Key into `providers`.
    #[serde(default = "default_provider_name")]
    pub default_provider: String,
    /// The provider for conversations with private content in them, such as email. `None`
    /// uses the default one.
    #[serde(default)]
    pub private_provider: Option<String>,
    /// A provider on this computer that answers while the usual one can't be reached. Missing means that
    /// Friday waits for the internet.
    #[serde(default)]
    pub offline_provider: Option<String>,
    #[serde(default)]
    pub assistant: AssistantSettings,
    #[serde(default = "default_providers")]
    pub providers: BTreeMap<String, ProviderSettings>,
    #[serde(default)]
    pub search: SearchSettings,
    #[serde(default)]
    pub moodle: MoodleSettings,
    #[serde(default)]
    pub google: GoogleSettings,
    #[serde(default)]
    pub outlook: OutlookSettings,
    #[serde(default)]
    pub mail: MailAppSettings,
    #[serde(default)]
    pub planner: PlannerSettings,
    #[serde(default)]
    pub backup: BackupSettings,
    #[serde(default)]
    pub cloud: CloudSettings,
    #[serde(default)]
    pub remote: RemoteSettings,
    /// Other people's MCP servers the user wants to be able to connect.
    #[serde(default)]
    pub integrations: BTreeMap<IntegrationName, IntegrationSettings>,
}

/// The service Friday searches the web with
/// (docs/decisions/0020-separate-search-service.md).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct SearchSettings {
    pub kind: SearchKind,
    pub base_url: String,
    /// Read when no key is saved in the keychain.
    pub api_key_env: Option<String>,
}

/// Which Moodle site to read. Clients can't change it: the user's sign-in is sent there.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct MoodleSettings {
    pub url: String,
    /// A variable to read the token from, instead of the keychain.
    pub token_env: Option<String>,
}

/// Nothing here has to be set: the user signs in from a client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GoogleSettings {
    /// An environment variable with the sign-in, for computers without a keychain.
    pub sign_in_env: Option<String>,
    /// The same, for copying the plan to Google Calendar, which is a sign-in of its own.
    pub plan_sign_in_env: Option<String>,
    /// For Friday's own tests: a pretend Google on this computer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub test_server: Option<String>,
}

impl Default for GoogleSettings {
    fn default() -> Self {
        Self {
            sign_in_env: Some("GOOGLE_SIGN_IN".into()),
            plan_sign_in_env: Some("GOOGLE_PLAN_SIGN_IN".into()),
            test_server: None,
        }
    }
}

/// Which Outlook to read. The user signs in from a client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OutlookSettings {
    /// Who can sign in, as Microsoft calls it: an organization's domain, or `organizations` for
    /// any. The domain is needed when the client was registered for that organization alone.
    pub tenant: String,
    /// An environment variable with the sign-in, for computers without a keychain.
    pub sign_in_env: Option<String>,
    /// For Friday's own tests: a pretend Microsoft on this computer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub test_server: Option<String>,
}

/// Apple's Mail app on this Mac. Nothing here has to be set: the user chooses an account from a client.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MailAppSettings {
    /// For Friday's own tests: a program that answers in the place of `osascript`, and so of Mail.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub test_program: Option<String>,
}

impl Default for OutlookSettings {
    fn default() -> Self {
        Self {
            tenant: "organizations".into(),
            sign_in_env: Some("OUTLOOK_SIGN_IN".into()),
            test_server: None,
        }
    }
}

impl Default for MoodleSettings {
    fn default() -> Self {
        Self {
            url: "https://online.upr.edu".into(),
            token_env: Some("MOODLE_TOKEN".into()),
        }
    }
}

/// When and how the user likes to work, as they wrote it. [`PlannerSettings::preferences`] has
/// the checked version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PlannerSettings {
    /// `HH:MM-HH:MM`, or `off`.
    pub study_hours: String,
    /// Days that are different, such as `sat = "10:00-14:00"` or `sun = "off"`.
    pub days: BTreeMap<String, String>,
    pub longest_block_minutes: u32,
    pub shortest_block_minutes: u32,
    pub break_minutes: u32,
    pub daily_minutes: u32,
    /// How long before its deadline work should be done.
    pub buffer_hours: u32,
    /// Whether Friday asks the model by herself how to prepare for new exams, and how long new
    /// assignments take.
    pub suggest: bool,
}

impl Default for PlannerSettings {
    fn default() -> Self {
        Self {
            study_hours: "09:00-21:00".into(),
            days: BTreeMap::new(),
            longest_block_minutes: 90,
            shortest_block_minutes: 30,
            break_minutes: 15,
            daily_minutes: 180,
            buffer_hours: 24,
            suggest: true,
        }
    }
}

impl PlannerSettings {
    pub fn preferences(&self) -> Result<Preferences> {
        let minutes = [
            self.longest_block_minutes,
            self.shortest_block_minutes,
            self.break_minutes,
            self.daily_minutes,
        ];
        Preferences::new(&self.study_hours, &self.days, minutes, self.buffer_hours).context("[planner]")
    }

    fn edited(&self, changes: &PlannerChanges) -> Result<Self> {
        let mut planner = self.clone();
        if let Some(hours) = &changes.study_hours {
            planner.study_hours = hours.trim().to_string();
        }
        for (day, hours) in &changes.days {
            let day = short_name(weekday(day)?);
            // However it's written in the file.
            planner
                .days
                .retain(|known, _| weekday(known).ok().map(short_name) != Some(day));
            if !hours.trim().is_empty() {
                planner.days.insert(day.into(), hours.trim().to_string());
            }
        }
        for (field, change) in [
            (&mut planner.longest_block_minutes, changes.longest_block_minutes),
            (&mut planner.shortest_block_minutes, changes.shortest_block_minutes),
            (&mut planner.break_minutes, changes.break_minutes),
            (&mut planner.daily_minutes, changes.daily_minutes),
            (&mut planner.buffer_hours, changes.buffer_hours),
        ] {
            *field = change.unwrap_or(*field);
        }
        planner.suggest = changes.suggest.unwrap_or(planner.suggest);
        planner.preferences()?;
        Ok(planner)
    }
}

/// An edit to the [`PlannerSettings`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlannerChanges {
    pub study_hours: Option<String>,
    /// By weekday. Empty hours make the day like the others.
    pub days: BTreeMap<String, String>,
    pub longest_block_minutes: Option<u32>,
    pub shortest_block_minutes: Option<u32>,
    pub break_minutes: Option<u32>,
    pub daily_minutes: Option<u32>,
    pub buffer_hours: Option<u32>,
    pub suggest: Option<bool>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SearchKind {
    Tavily,
}

impl SearchKind {
    /// What its key is saved as.
    pub fn account(self) -> &'static str {
        match self {
            Self::Tavily => "tavily",
        }
    }
}

impl Default for SearchSettings {
    fn default() -> Self {
        Self {
            kind: SearchKind::Tavily,
            base_url: "https://api.tavily.com".into(),
            api_key_env: Some("TAVILY_API_KEY".into()),
        }
    }
}

/// What a key in the keychain is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyUse {
    Model,
    Search,
}

/// How to start an MCP server. Clients can't change this: it names a program to run.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)] // a misspelled `trusted` must not go unnoticed
pub struct IntegrationSettings {
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Whether to believe the server when it says that a tool only reads. Otherwise Friday
    /// asks before every call.
    #[serde(default)]
    pub trusted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AssistantSettings {
    pub name: String,
    pub user_name: Option<String>,
    pub persona: Option<String>,
    pub max_tokens: u32,
    pub max_steps: usize,
    pub history_messages: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProviderSettings {
    /// Claude through the official Anthropic SDK.
    Anthropic {
        #[serde(default = "default_claude_model")]
        model: String,
        /// `low` | `medium` | `high` | `xhigh` | `max`; `None` uses the API default.
        #[serde(default = "default_effort")]
        effort: Option<String>,
        /// Server-side refusal fallbacks.
        #[serde(default = "yes")]
        fallbacks: bool,
    },
    /// Anything that speaks the OpenAI chat-completions API: Ollama, vLLM, OpenAI, LM Studio...
    OpenaiCompatible {
        base_url: String,
        model: String,
        /// Take over, in this order, when the daily allowance of the one before is used up.
        #[serde(default)]
        fallback_models: Vec<String>,
        #[serde(default)]
        api_key_env: Option<String>,
        /// Sent as `reasoning_effort`. `"none"` turns off thinking on models such as qwen3,
        /// which otherwise think silently for a long time before answering.
        #[serde(default)]
        reasoning_effort: Option<String>,
    },
}

impl Default for AssistantSettings {
    fn default() -> Self {
        Self {
            name: "Friday".into(),
            user_name: None,
            persona: None,
            max_tokens: 16_000,
            max_steps: 12,
            history_messages: 200,
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            default_provider: default_provider_name(),
            private_provider: None,
            offline_provider: None,
            assistant: AssistantSettings::default(),
            providers: default_providers(),
            search: SearchSettings::default(),
            moodle: MoodleSettings::default(),
            google: GoogleSettings::default(),
            outlook: OutlookSettings::default(),
            mail: MailAppSettings::default(),
            planner: PlannerSettings::default(),
            backup: BackupSettings::default(),
            cloud: CloudSettings::default(),
            remote: RemoteSettings::default(),
            integrations: BTreeMap::new(),
        }
    }
}

impl Settings {
    pub fn provider(&self, name: &str) -> Result<&ProviderSettings> {
        match self.providers.get(name) {
            Some(provider) => Ok(provider),
            None => bail!(
                "no provider named `{name}` (configured: {})",
                self.providers.keys().cloned().collect::<Vec<_>>().join(", ")
            ),
        }
    }
}

impl Settings {
    /// Whether they make sense together.
    pub fn check(&self) -> Result<()> {
        self.provider(&self.default_provider)?;
        if let Some(name) = &self.private_provider {
            self.provider(name).context("private_provider")?;
        }
        self.check_offline_provider().context("offline_provider")?;
        self.planner.preferences()?;
        self.backup.check().context("[backup]")?;
        self.cloud.check().context("[cloud]")?;
        self.remote.check().context("[remote]")?;
        if let Some(account) = self.integrations.keys().find_map(Account::of) {
            bail!("[integrations.{account}] has the name of an account Friday reads by herself; give it another name");
        }
        Ok(())
    }

    /// It gets private content too, which may never leave this computer that way.
    fn check_offline_provider(&self) -> Result<()> {
        let Some(name) = &self.offline_provider else {
            return Ok(());
        };
        let provider = self.provider(name)?;
        if !provider.is_here() {
            bail!("`{name}` isn't on this computer: its `base_url` has to be at localhost or 127.0.0.1");
        }
        let others = provider.fallback_models().unwrap_or_default();
        let models = others.iter().map(String::as_str).chain([provider.model()]);
        if let Some(model) = models.into_iter().find(|model| is_cloud_model(model)) {
            bail!("`{model}` runs in Ollama's cloud, not on this computer; choose one that you have downloaded");
        }
        Ok(())
    }

    /// The keys Friday can use, by the name they're saved under.
    pub fn keys(&self) -> Vec<(String, KeyUse)> {
        let models = self.providers.keys().map(|name| (name.clone(), KeyUse::Model));
        let search = (self.search.kind.account().to_string(), KeyUse::Search);
        models.chain([search]).collect()
    }
}

/// Ollama offers models of its own servers under the address of this computer, named `gemma4:cloud` or
/// `gpt-oss:120b-cloud`. The adapter also asks Ollama, for those that were given another name.
fn is_cloud_model(model: &str) -> bool {
    let tag = model.trim().rsplit_once(':').map(|(_, tag)| tag);
    tag.is_some_and(|tag| tag == "cloud" || tag.ends_with("-cloud"))
}

impl ProviderSettings {
    /// Whether its server is on this computer, so that nothing leaves it.
    pub fn is_here(&self) -> bool {
        let Self::OpenaiCompatible { base_url, .. } = self else {
            return false;
        };
        let Ok(url) = Url::parse(base_url) else { return false };
        matches!(url.scheme(), "http" | "https")
            && match url.host() {
                Some(Host::Domain(name)) => name == "localhost",
                Some(Host::Ipv4(address)) => address.is_loopback(),
                Some(Host::Ipv6(address)) => address.is_loopback(),
                None => false,
            }
    }

    pub fn model(&self) -> &str {
        match self {
            Self::Anthropic { model, .. } | Self::OpenaiCompatible { model, .. } => model,
        }
    }

    /// The models that take over at the daily limit. `None` for a provider that has no such list.
    pub fn fallback_models(&self) -> Option<&[String]> {
        match self {
            Self::Anthropic { .. } => None,
            Self::OpenaiCompatible { fallback_models, .. } => Some(fallback_models),
        }
    }

    /// Whether it can't work without a key. Local servers usually can; one whose settings
    /// name a variable for the key can't. Claude reports missing credentials itself.
    pub fn expects_key(&self) -> bool {
        matches!(
            self,
            Self::OpenaiCompatible {
                api_key_env: Some(_),
                ..
            }
        )
    }
}

fn default_provider_name() -> String {
    "gemini".into()
}

fn default_claude_model() -> String {
    "claude-opus-5-5".into()
}

fn default_effort() -> Option<String> {
    Some("medium".into())
}

fn yes() -> bool {
    true
}

fn default_providers() -> BTreeMap<String, ProviderSettings> {
    BTreeMap::from([
        (
            "gemini".into(),
            ProviderSettings::OpenaiCompatible {
                base_url: "https://generativelanguage.googleapis.com/v1beta/openai".into(),
                model: "gemini-helium".into(),
                fallback_models: vec!["gemini-4-hydrogen".into(), "gemini-3.8-flash".into()],
                api_key_env: Some("GEMINI_API_KEY".into()),
                reasoning_effort: None,
            },
        ),
        (
            "claude".into(),
            ProviderSettings::Anthropic {
                model: default_claude_model(),
                effort: default_effort(),
                fallbacks: true,
            },
        ),
    ])
}

/// An edit from a client. A provider's address is deliberately not here: changing it could
/// send the user's key to another server, so that takes editing the file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SettingsChanges {
    pub default_provider: Option<String>,
    pub private_provider: Change<String>,
    pub offline_provider: Change<String>,
    /// New models, by provider.
    pub models: BTreeMap<String, String>,
    /// New lists of the models that take over at the daily limit, by provider.
    pub fallback_models: BTreeMap<String, Vec<String>>,
    pub assistant_name: Option<String>,
    pub user_name: Change<String>,
    pub persona: Change<String>,
    pub planner: PlannerChanges,
    pub backup: BackupChanges,
    pub remote: RemoteChanges,
}

impl Settings {
    /// Applies an edit, or explains what's wrong with it and changes nothing.
    pub fn edited(&self, changes: &SettingsChanges) -> Result<Self> {
        let mut settings = self.clone();
        for (provider, model) in &changes.models {
            let model = model.trim();
            if model.is_empty() {
                bail!("the model for `{provider}` is empty");
            }
            self.provider(provider)?;
            if let Some(ProviderSettings::Anthropic { model: current, .. })
            | Some(ProviderSettings::OpenaiCompatible { model: current, .. }) = settings.providers.get_mut(provider)
            {
                *current = model.to_string();
            }
        }
        for (provider, models) in &changes.fallback_models {
            self.provider(provider)?;
            let Some(ProviderSettings::OpenaiCompatible {
                fallback_models: current,
                ..
            }) = settings.providers.get_mut(provider)
            else {
                bail!("`{provider}` can't switch models at a daily limit; Gemini and other OpenAI-compatible ones can");
            };
            let models = models.iter().map(|model| model.trim());
            *current = models.filter(|model| !model.is_empty()).map(str::to_string).collect();
        }
        if let Some(name) = &changes.default_provider {
            self.provider(name)?;
            settings.default_provider = name.clone();
        }
        if let Change::Set(name) = &changes.private_provider {
            self.provider(name)?;
        }
        changes.private_provider.clone().apply(&mut settings.private_provider);
        changes.offline_provider.clone().apply(&mut settings.offline_provider);
        // Also when only the model of that provider changed.
        settings.check_offline_provider()?;
        if let Some(name) = &changes.assistant_name {
            if name.trim().is_empty() {
                bail!("the assistant needs a name");
            }
            settings.assistant.name = name.trim().to_string();
        }
        changes.user_name.clone().apply(&mut settings.assistant.user_name);
        changes.persona.clone().apply(&mut settings.assistant.persona);
        settings.planner = self.planner.edited(&changes.planner)?;
        settings.backup = self.backup.edited(&changes.backup)?;
        settings.remote = self.remote.edited(&changes.remote)?;
        Ok(settings)
    }
}

/// Where the settings are kept, such as `friday.toml`.
#[async_trait]
pub trait SettingsRepository: Send + Sync {
    /// Missing settings give the defaults.
    async fn load(&self) -> Result<Settings>;
    /// Saves an edit, keeping everything else the user wrote (comments included).
    async fn edit(&self, changes: &SettingsChanges) -> Result<Settings>;
    /// Writes an annotated example unless settings exist. Returns whether it did.
    async fn create_example(&self) -> Result<bool>;
    /// Where they are, for the user.
    fn location(&self) -> String;
    fn exists(&self) -> bool;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_are_checked_as_a_whole() {
        let settings = Settings::default();
        let edited = settings
            .edited(&SettingsChanges {
                default_provider: Some("claude".into()),
                models: BTreeMap::from([("claude".into(), " claude-x ".into())]),
                user_name: Change::Set("boss".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(edited.default_provider, "claude");
        assert_eq!(edited.provider("claude").unwrap().model(), "claude-x");
        assert_eq!(edited.assistant.user_name.as_deref(), Some("boss"));
        let listed = |provider: &str| SettingsChanges {
            fallback_models: BTreeMap::from([(provider.into(), vec![" b ".into(), "".into()])]),
            ..Default::default()
        };
        let edited = settings.edited(&listed("gemini")).unwrap();
        assert_eq!(edited.provider("gemini").unwrap().fallback_models().unwrap(), ["b"]);
        assert!(settings.edited(&listed("claude")).is_err());
        for bad in [
            SettingsChanges {
                default_provider: Some("nope".into()),
                ..Default::default()
            },
            SettingsChanges {
                models: BTreeMap::from([("nope".into(), "x".into())]),
                ..Default::default()
            },
            SettingsChanges {
                private_provider: Change::Set("nope".into()),
                ..Default::default()
            },
            SettingsChanges {
                assistant_name: Some(" ".into()),
                ..Default::default()
            },
            SettingsChanges {
                planner: PlannerChanges {
                    daily_minutes: Some(10),
                    ..Default::default()
                },
                ..Default::default()
            },
        ] {
            assert!(settings.edited(&bad).is_err());
        }
    }

    /// What the offline provider gets may be private, so nothing that looks local but isn't may pass.
    #[test]
    fn only_a_model_on_this_computer_stands_in() {
        let with = |base_url: &str, model: &str| {
            let mut settings = Settings::default();
            let local = ProviderSettings::OpenaiCompatible {
                base_url: base_url.into(),
                model: model.into(),
                fallback_models: vec![],
                api_key_env: None,
                reasoning_effort: None,
            };
            settings.providers.insert("local".into(), local);
            settings.edited(&SettingsChanges {
                offline_provider: Change::Set("local".into()),
                ..Default::default()
            })
        };
        for here in [
            "http://localhost:11434/v1",
            "http://LOCALHOST/v1",
            "http://127.0.0.1:8000/v1",
            "http://[::1]:8000/v1",
        ] {
            assert!(with(here, "qwen3:8b").is_ok(), "{here}");
        }
        for elsewhere in [
            "http://gpu-box.local:8000/v1",
            "http://192.168.1.5:11434/v1",
            "http://0.0.0.0:11434/v1",
            "http://localhost.example.com/v1",
            "http://localhost@example.com/v1",
            "http://127.0.0.1@example.com/v1",
            "https://ollama.com/v1",
            "localhost:11434",
            "",
        ] {
            assert!(with(elsewhere, "qwen3:8b").is_err(), "{elsewhere}");
        }
        for model in ["gemma4:cloud", "gpt-oss:120b-cloud"] {
            assert!(with("http://localhost:11434/v1", model).is_err(), "{model}");
        }
        let chosen = with("http://localhost:11434/v1", "qwen3:8b").unwrap();
        let to_cloud = SettingsChanges {
            models: BTreeMap::from([("local".into(), "gemma4:cloud".into())]),
            ..Default::default()
        };
        assert!(chosen.edited(&to_cloud).is_err(), "not later either");
        for name in ["claude", "gemini", "nope"] {
            let change = SettingsChanges {
                offline_provider: Change::Set(name.into()),
                ..Default::default()
            };
            assert!(Settings::default().edited(&change).is_err(), "{name}");
        }
    }

    #[test]
    fn a_day_can_be_made_different_and_like_the_others_again() {
        let mut planner = PlannerSettings::default();
        planner.days.insert("Saturday".into(), "off".into());
        let change = |hours: &str| PlannerChanges {
            days: BTreeMap::from([("sat".into(), hours.into())]),
            ..Default::default()
        };
        let edited = planner.edited(&change("10:00-14:00")).unwrap();
        assert_eq!(edited.days, BTreeMap::from([("sat".into(), "10:00-14:00".into())]));
        assert!(edited.edited(&change("")).unwrap().days.is_empty());
    }
}
