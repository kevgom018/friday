//! Whether Friday can answer. The assistant needs a provider, which needs a key, which macOS
//! may have to ask about. So it loads separately, and its failing doesn't take down the rest:
//! chats, the work board and settings work without it.

use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};

use anyhow::Result;
use friday_application::agent::Agent;
use friday_application::ports::{KeySource, Models};
use friday_application::web::WebService;
use friday_domain::models::UsedUp;
use friday_domain::settings::ProviderSettings;
use friday_protocol::AssistantState;
use tokio::sync::{Mutex, MutexGuard};

use crate::Friday;

#[derive(Clone, Default)]
enum State {
    #[default]
    NotLoaded,
    Ready(Loaded),
    /// Why it can't run, for the user.
    Unavailable(String),
}

/// The assistant, and what loading it found out.
#[derive(Clone)]
pub struct Loaded {
    pub agent: Arc<Agent>,
    /// The same without the local one that stands in. What Friday does by herself can wait for them.
    pub usual_models: Models,
    pub web: Arc<WebService>,
    /// Where the key for searching the web was found.
    pub search_key: KeySource,
}

#[derive(Default)]
struct Current {
    state: State,
    /// Goes up when settings change, so a load that began before the change is thrown away.
    generation: u64,
}

#[derive(Default)]
pub struct Assistant {
    current: RwLock<Current>,
    /// Held while loading, so two requests don't both ask for the key.
    loading: Mutex<()>,
}

/// What `status` reports.
pub struct Status {
    pub state: AssistantState,
    pub problem: Option<String>,
    pub provider: String,
    /// The one that answers now.
    pub model: String,
    pub used_up: Vec<UsedUp>,
    /// The usual one, if it couldn't be reached the last time and a local one answers.
    pub unreachable: Option<String>,
    pub key: Option<KeySource>,
    pub search_key: Option<KeySource>,
}

impl Assistant {
    // A poisoned lock means another thread panicked while holding it. The value is still
    // whole, so use it.
    fn read(&self) -> RwLockReadGuard<'_, Current> {
        self.current.read().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn write(&self) -> RwLockWriteGuard<'_, Current> {
        self.current.write().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub async fn loading(&self) -> MutexGuard<'_, ()> {
        self.loading.lock().await
    }

    pub fn web(&self) -> Option<Arc<WebService>> {
        match &self.read().state {
            State::Ready(loaded) => Some(loaded.web.clone()),
            State::NotLoaded | State::Unavailable(_) => None,
        }
    }

    pub fn usual_models(&self) -> Option<Models> {
        match &self.read().state {
            State::Ready(loaded) => Some(loaded.usual_models.clone()),
            State::NotLoaded | State::Unavailable(_) => None,
        }
    }

    pub fn ready(&self) -> Option<Arc<Agent>> {
        match &self.read().state {
            State::Ready(loaded) => Some(loaded.agent.clone()),
            State::NotLoaded | State::Unavailable(_) => None,
        }
    }

    pub fn generation(&self) -> u64 {
        self.read().generation
    }

    /// Keeps a load's result, unless the settings changed since `generation`. Returns
    /// whether it did.
    pub fn set(&self, generation: u64, loaded: &Result<Loaded>) -> bool {
        let mut current = self.write();
        if current.generation != generation {
            return false;
        }
        current.state = match loaded {
            Ok(loaded) => State::Ready(loaded.clone()),
            Err(err) => State::Unavailable(format!("{err:#}")),
        };
        true
    }

    pub fn forget(&self) {
        let mut current = self.write();
        current.state = State::NotLoaded;
        current.generation += 1;
    }
}

impl Friday {
    /// Answers at once, whatever the assistant is doing.
    pub(crate) async fn status(&self) -> Status {
        let (state, problem, loaded) = match self.assistant.read().state.clone() {
            State::NotLoaded => (AssistantState::Loading, None, None),
            State::Unavailable(problem) => (AssistantState::NeedsSetup, Some(problem), None),
            State::Ready(loaded) => (AssistantState::Ready, None, Some(loaded)),
        };
        let mut status = Status {
            state,
            problem,
            provider: String::new(),
            model: String::new(),
            used_up: Vec::new(),
            unreachable: None,
            key: None,
            search_key: loaded.as_ref().map(|loaded| loaded.search_key),
        };
        let settings = self.settings.load().await;
        if let Some(loaded) = &loaded {
            let provider = &loaded.agent.models().usual;
            status.provider = provider.name().into();
            status.model = provider.model();
            status.used_up = provider.used_up();
            status.unreachable = provider.unreachable();
            status.key = Some(provider.key_source());
            // It loads without a key, since a local server may not want one.
            let expects_key = settings.as_ref().is_ok_and(|settings| {
                settings
                    .provider(&settings.default_provider)
                    .is_ok_and(ProviderSettings::expects_key)
            });
            if expects_key && provider.key_source() == KeySource::None {
                status.state = AssistantState::NeedsSetup;
                let usual = settings.map(|settings| settings.default_provider).unwrap_or_default();
                status.problem = Some(format!("no key is saved for `{usual}`"));
            }
        } else if let Ok(settings) = settings {
            status.model = settings
                .provider(&settings.default_provider)
                .map(|provider| provider.model().to_string())
                .unwrap_or_default();
            status.provider = settings.default_provider;
        }
        status
    }
}
