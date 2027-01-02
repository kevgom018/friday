//! Which of a provider's **models** answers. Free models have a daily allowance each, so when the
//! first one's is used up, the next one the user listed takes over until it starts again
//! (docs/decisions/0036-the-next-model-at-the-daily-limit.md). And whether a provider can be **reached**, for
//! the model on this computer that stands in for it
//! (docs/decisions/0049-a-local-model-without-internet.md).

use chrono::TimeDelta;

use crate::Timestamp;

/// How long the usual provider is left alone after it couldn't be reached. Long enough that a turn with
/// many steps doesn't wait at each of them.
const PAUSE: TimeDelta = TimeDelta::minutes(1);

/// No connection to a provider, or one that broke before the reply was whole. A server that answers, if only
/// to refuse, was reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotReached(pub String);

impl std::fmt::Display for NotReached {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NotReached {}

/// A model on this computer answers in the place of another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StandIn {
    pub provider: String,
    pub model: String,
    /// The model that can't be reached.
    pub instead_of: String,
}

/// Whether a provider could be reached the last time.
#[derive(Debug, Default)]
pub struct Reach {
    lost_at: Option<Timestamp>,
}

impl Reach {
    pub fn is_lost(&self) -> bool {
        self.lost_at.is_some()
    }

    pub fn is_worth_a_try(&self, now: Timestamp) -> bool {
        // A clock that was set back doesn't make it wait longer.
        self.lost_at
            .is_none_or(|lost| now < lost || now.instant() - lost.instant() >= PAUSE)
    }

    pub fn lost(&mut self, now: Timestamp) {
        self.lost_at = Some(now);
    }

    pub fn found(&mut self) {
        self.lost_at = None;
    }
}

/// A model that can't be asked for the rest of the day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsedUp {
    pub model: String,
    /// When its allowance starts again.
    pub until: Timestamp,
}

/// One provider's models, in the order the user wants them.
#[derive(Debug, Clone)]
pub struct Lineup {
    first: String,
    others: Vec<String>,
    used_up: Vec<UsedUp>,
}

impl Lineup {
    /// A model that's listed twice counts once, where it's first.
    pub fn new(first: &str, others: &[String]) -> Self {
        let mut kept: Vec<String> = Vec::new();
        for model in others {
            if model != first && !kept.contains(model) {
                kept.push(model.clone());
            }
        }
        Self {
            first: first.into(),
            others: kept,
            used_up: Vec::new(),
        }
    }

    /// The first that isn't used up. When all are, the first one: its server knows best, since the
    /// user may have got a larger allowance.
    pub fn current(&self, now: Timestamp) -> &str {
        self.next(now).unwrap_or(&self.first)
    }

    fn next(&self, now: Timestamp) -> Option<&str> {
        let is_free = |model: &&String| !self.used_up(now).iter().any(|gone| gone.model == **model);
        self.all().find(is_free).map(String::as_str)
    }

    pub fn all(&self) -> impl Iterator<Item = &String> {
        std::iter::once(&self.first).chain(&self.others)
    }

    /// Those that have to wait, in the user's order.
    pub fn used_up(&self, now: Timestamp) -> Vec<UsedUp> {
        self.all()
            .filter_map(|model| {
                self.used_up
                    .iter()
                    .find(|gone| gone.model == *model && gone.until > now)
            })
            .cloned()
            .collect()
    }

    /// Its server said that the day's allowance is gone. Returns whether another model is left.
    pub fn use_up(&mut self, model: &str, until: Timestamp, now: Timestamp) -> bool {
        self.answered(model);
        self.used_up.push(UsedUp {
            model: model.into(),
            until,
        });
        self.next(now).is_some()
    }

    /// It works, whatever was known about it.
    pub fn answered(&mut self, model: &str) {
        self.used_up.retain(|gone| gone.model != model);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(time: &str) -> Timestamp {
        Timestamp::parse(&format!("2027-01-{time}:00Z")).unwrap()
    }

    #[test]
    fn the_next_model_takes_over_until_the_allowance_starts_again() {
        let mut models = Lineup::new("a", &["b".into(), "a".into(), "c".into(), "b".into()]);
        assert_eq!(models.all().collect::<Vec<_>>(), ["a", "b", "c"]);
        let (now, reset) = (at("11T20:00"), at("12T08:00"));
        assert_eq!(models.current(now), "a");
        assert!(models.use_up("a", reset, now));
        assert_eq!(models.current(now), "b");
        assert!(models.use_up("b", reset, now));
        assert_eq!(models.current(now), "c");
        let waiting: Vec<_> = models.used_up(now).into_iter().map(|gone| gone.model).collect();
        assert_eq!(waiting, ["a", "b"]);
        // A new day.
        assert_eq!(models.current(reset), "a");
        assert_eq!(models.used_up(reset), []);
    }

    #[test]
    fn when_all_are_used_up_the_first_is_still_asked() {
        let mut models = Lineup::new("a", &["b".into()]);
        let (now, reset) = (at("11T20:00"), at("12T08:00"));
        assert!(models.use_up("a", reset, now));
        assert!(!models.use_up("b", reset, now));
        assert_eq!(models.current(now), "a");
        // Used up again isn't used up twice.
        assert!(!models.use_up("a", reset, now));
        assert_eq!(models.used_up(now).len(), 2);
        models.answered("a");
        assert_eq!(models.used_up(now).len(), 1);
        assert_eq!(models.current(now), "a");
        // Without others there's nothing to go on with.
        assert!(!Lineup::new("a", &[]).use_up("a", reset, now));
    }
}
