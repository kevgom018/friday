//! A model on this computer that answers while the usual one can't be reached
//! (docs/decisions/0049-a-local-model-without-internet.md). Only for a failed connection, and only while
//! the user has seen nothing of the reply.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{Result, anyhow};
use async_trait::async_trait;
use friday_domain::models::{NotReached, Reach, StandIn, UsedUp};

use crate::ports::{ChatRequest, ChatResponse, Clock, KeySource, OnText, Provider};

/// A provider that looks like any other, and asks the local one when it has to.
pub struct WithStandIn {
    usual: Arc<dyn Provider>,
    local: Arc<dyn Provider>,
    clock: Arc<dyn Clock>,
    reach: Mutex<Reach>,
}

impl WithStandIn {
    pub fn new(usual: Arc<dyn Provider>, local: Arc<dyn Provider>, clock: Arc<dyn Clock>) -> Self {
        Self {
            usual,
            local,
            clock,
            reach: Mutex::default(),
        }
    }

    // A poisoned lock means another thread panicked while holding it. The value is still whole.
    fn reach(&self) -> MutexGuard<'_, Reach> {
        self.reach.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn current(&self) -> &dyn Provider {
        match self.reach().is_lost() {
            true => self.local.as_ref(),
            false => self.usual.as_ref(),
        }
    }

    async fn ask_local(&self, request: ChatRequest<'_>, on_text: OnText<'_>) -> Result<ChatResponse> {
        let (usual, local) = (self.usual.model(), self.local.model());
        if let Some(tell) = request.on_stand_in {
            tell(StandIn {
                provider: self.local.name().into(),
                model: local.clone(),
                instead_of: usual.clone(),
            });
        }
        // Without the original error's type: the usual model may well accept what this one turned down.
        self.local
            .chat_streaming(request, on_text)
            .await
            .map_err(|err| match err.is::<NotReached>() {
                true => anyhow!(
                    "`{usual}` can't be reached, and neither can `{local}` on this computer. Check the internet \
                     connection, or start the local model's server, such as Ollama"
                ),
                false => anyhow!("`{usual}` can't be reached, and `{local}` on this computer couldn't answer: {err:#}"),
            })
    }
}

#[async_trait]
impl Provider for WithStandIn {
    fn name(&self) -> &str {
        self.current().name()
    }

    fn model(&self) -> String {
        self.current().model()
    }

    fn used_up(&self) -> Vec<UsedUp> {
        self.usual.used_up()
    }

    fn key_source(&self) -> KeySource {
        self.usual.key_source()
    }

    fn unreachable(&self) -> Option<String> {
        let is_lost = self.reach().is_lost();
        is_lost.then(|| self.usual.model())
    }

    async fn chat(&self, request: ChatRequest<'_>) -> Result<ChatResponse> {
        self.chat_streaming(request, &|_| {}).await
    }

    async fn chat_streaming(&self, request: ChatRequest<'_>, on_text: OnText<'_>) -> Result<ChatResponse> {
        if !self.reach().is_worth_a_try(self.clock.now()) {
            return self.ask_local(request, on_text).await;
        }
        let has_spoken = AtomicBool::new(false);
        let listen = |piece: &str| {
            has_spoken.store(true, Ordering::SeqCst);
            on_text(piece);
        };
        match self.usual.chat_streaming(request, &listen).await {
            Err(err) if err.is::<NotReached>() => {
                self.reach().lost(self.clock.now());
                if has_spoken.load(Ordering::SeqCst) {
                    // Another model would say it all again. Asking again carries on from before this reply.
                    return Err(err);
                }
                tracing::info!("{err:#}; asking the model on this computer");
                self.ask_local(request, on_text).await
            }
            // Any other answer, also a refusal, came from the server.
            other => {
                self.reach().found();
                other
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeDelta;
    use friday_domain::Timestamp;
    use friday_domain::assistant::TurnedDown;
    use friday_domain::messages::text_of;

    use super::*;
    use crate::testing::say;

    struct Scripted {
        name: &'static str,
        /// What it says before it fails.
        begins: &'static str,
        fails: Mutex<Option<fn() -> anyhow::Error>>,
        asked: Mutex<usize>,
    }

    impl Scripted {
        fn new(name: &'static str, fails: Option<fn() -> anyhow::Error>) -> Arc<Self> {
            Arc::new(Self {
                name,
                begins: "",
                fails: Mutex::new(fails),
                asked: Mutex::default(),
            })
        }
        fn asked(&self) -> usize {
            *self.asked.lock().unwrap()
        }
    }

    #[async_trait]
    impl Provider for Scripted {
        fn name(&self) -> &str {
            self.name
        }
        fn model(&self) -> String {
            format!("{}-1", self.name)
        }
        async fn chat(&self, request: ChatRequest<'_>) -> Result<ChatResponse> {
            self.chat_streaming(request, &|_| {}).await
        }
        async fn chat_streaming(&self, _: ChatRequest<'_>, on_text: OnText<'_>) -> Result<ChatResponse> {
            *self.asked.lock().unwrap() += 1;
            if !self.begins.is_empty() {
                on_text(self.begins);
            }
            match *self.fails.lock().unwrap() {
                Some(fail) => Err(fail()),
                None => Ok(say(self.name)),
            }
        }
    }

    struct Hands(Mutex<Timestamp>);

    impl Clock for Hands {
        fn now(&self) -> Timestamp {
            *self.0.lock().unwrap()
        }
    }

    impl Hands {
        fn new() -> Arc<Self> {
            Arc::new(Self(Mutex::new(Timestamp::parse("2027-01-11T20:00:00Z").unwrap())))
        }
        fn wait(&self, seconds: i64) {
            let mut now = self.0.lock().unwrap();
            *now = Timestamp::new(now.instant() + TimeDelta::seconds(seconds));
        }
    }

    fn request<'a>() -> ChatRequest<'a> {
        ChatRequest {
            system: "",
            messages: &[],
            tools: &[],
            max_tokens: 10,
            on_stand_in: None,
        }
    }

    const AWAY: fn() -> anyhow::Error = || NotReached("no line".into()).into();

    #[tokio::test]
    async fn the_local_model_answers_until_the_usual_one_is_back() {
        let (usual, local, clock) = (
            Scripted::new("usual", Some(AWAY)),
            Scripted::new("local", None),
            Hands::new(),
        );
        let both = WithStandIn::new(usual.clone(), local.clone(), clock.clone());
        assert_eq!((both.model().as_str(), both.unreachable()), ("usual-1", None));
        let told = Mutex::new(Vec::new());
        let tell = |stand_in: StandIn| told.lock().unwrap().push(stand_in.instead_of);
        let asking = ChatRequest {
            on_stand_in: Some(&tell),
            ..request()
        };
        let said = both.chat(asking).await.unwrap();
        assert_eq!(text_of(&said.content), "local");
        assert_eq!(*told.lock().unwrap(), ["usual-1"]);
        assert_eq!((both.name(), both.unreachable().as_deref()), ("local", Some("usual-1")));
        // For a moment nobody waits for the usual one again.
        clock.wait(30);
        both.chat(request()).await.unwrap();
        assert_eq!((usual.asked(), local.asked()), (1, 2));
        clock.wait(31);
        *usual.fails.lock().unwrap() = None;
        let said = both.chat(request()).await.unwrap();
        assert_eq!(text_of(&said.content), "usual");
        assert_eq!((both.name(), both.unreachable()), ("usual", None));
        assert_eq!((usual.asked(), local.asked()), (2, 2));
    }

    #[tokio::test]
    async fn only_a_failed_connection_counts() {
        let fails: [fn() -> anyhow::Error; 2] = [|| anyhow!("busy"), || TurnedDown("no such model".into()).into()];
        for fail in fails {
            let (usual, local) = (Scripted::new("usual", Some(fail)), Scripted::new("local", None));
            let both = WithStandIn::new(usual, local.clone(), Hands::new());
            assert!(both.chat(request()).await.is_err());
            assert_eq!((local.asked(), both.unreachable()), (0, None));
        }
    }

    #[tokio::test]
    async fn words_that_were_shown_are_never_said_again() {
        let usual = Arc::new(Scripted {
            begins: "It's due on ",
            ..Arc::into_inner(Scripted::new("usual", Some(AWAY))).unwrap()
        });
        let local = Scripted::new("local", None);
        let both = WithStandIn::new(usual, local.clone(), Hands::new());
        assert!(both.chat(request()).await.is_err());
        assert_eq!(local.asked(), 0);
        // Asking again goes straight to the local one.
        both.chat(request()).await.unwrap();
        assert_eq!(local.asked(), 1);
    }

    /// A turn keeps what it got done unless the request itself was turned down, and only the usual model can
    /// say that.
    #[tokio::test]
    async fn what_went_wrong_with_the_local_one_is_said_plainly() {
        type Fail = fn() -> anyhow::Error;
        let fails: [(Fail, &str); 2] = [
            (AWAY, "neither can `local-1` on this computer"),
            (|| TurnedDown("it can't use tools".into()).into(), "it can't use tools"),
        ];
        for (fail, says) in fails {
            let both = WithStandIn::new(
                Scripted::new("usual", Some(AWAY)),
                Scripted::new("local", Some(fail)),
                Hands::new(),
            );
            let err = both.chat(request()).await.unwrap_err();
            assert!(err.to_string().contains(says), "{err}");
            assert!(!err.is::<TurnedDown>() && !err.is::<NotReached>());
        }
    }
}
