//! Value objects every context uses. A value object can only hold a valid value: once you
//! have a `Title`, you never need to check again that it isn't empty.

use std::fmt;

use anyhow::{Context, Result, bail};
use chrono::{DateTime, SecondsFormat, SubsecRound, Utc};

/// An instant in UTC, to the second. Written as RFC 3339 (`2026-12-28T04:25:45Z`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(DateTime<Utc>);

impl Timestamp {
    pub fn new(instant: DateTime<Utc>) -> Self {
        Self(instant.trunc_subsecs(0))
    }

    pub fn parse(text: &str) -> Result<Self> {
        let instant = DateTime::parse_from_rfc3339(text).with_context(|| format!("`{text}` is not a timestamp"))?;
        Ok(Self::new(instant.with_timezone(&Utc)))
    }

    pub fn instant(self) -> DateTime<Utc> {
        self.0
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.to_rfc3339_opts(SecondsFormat::Secs, true))
    }
}

/// A non-empty title, without surrounding spaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Title(String);

impl Title {
    pub fn new(text: &str) -> Result<Self> {
        let text = text.trim();
        if text.is_empty() {
            bail!("a title is required");
        }
        Ok(Self(text.to_string()))
    }

    /// As long as a title gets when a model or a web page wrote it.
    pub const LONGEST_LINE: usize = 120;

    /// What a model or a web page wrote, as a short title on one line, without control characters.
    pub fn one_line(text: &str) -> Option<Self> {
        let words: Vec<_> = text
            .split(|c: char| c.is_whitespace() || c.is_control())
            .filter(|word| !word.is_empty())
            .collect();
        let line: String = words.join(" ").chars().take(Self::LONGEST_LINE).collect();
        Self::new(line.trim_end()).ok()
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Title {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Which client something came from: `cli`, `app`, `voice`, later a paired device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientSource(String);

impl ClientSource {
    pub fn new(name: impl Into<String>) -> Self {
        Self(name.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ClientSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// What an edit does to an optional field.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Change<T> {
    #[default]
    Keep,
    Clear,
    Set(T),
}

impl<T> Change<T> {
    pub fn apply(self, current: &mut Option<T>) {
        match self {
            Self::Keep => {}
            Self::Clear => *current = None,
            Self::Set(value) => *current = Some(value),
        }
    }
}

/// Declares a typed id. A `TaskId` can't be passed where a `GoalId` is expected, which a
/// plain `String` would allow.
macro_rules! typed_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(uuid::Uuid);

        impl $name {
            /// A new random id. Random ids keep short prefixes unique (docs/data-model.md).
            #[allow(clippy::new_without_default)] // a default that differs every time would surprise
            pub fn new() -> Self {
                Self(uuid::Uuid::new_v4())
            }

            pub fn parse(text: &str) -> anyhow::Result<Self> {
                match uuid::Uuid::parse_str(text.trim()) {
                    Ok(id) => Ok(Self(id)),
                    Err(_) => anyhow::bail!("`{text}` is not an id"),
                }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                self.0.fmt(f)
            }
        }
    };
}
pub(crate) use typed_id;

/// Declares an enum with a fixed snake_case name per variant, used in the database and shown
/// to people.
macro_rules! named_enum {
    ($(#[$meta:meta])* $name:ident { $($(#[$vmeta:meta])* $variant:ident = $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name { $($(#[$vmeta])* $variant),+ }

        impl $name {
            pub const ALL: &[Self] = &[$(Self::$variant),+];

            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }

            pub fn parse(text: &str) -> anyhow::Result<Self> {
                match text {
                    $($text => Ok(Self::$variant),)+
                    _ => anyhow::bail!("unknown value `{text}`; use one of: {}", [$($text),+].join(", ")),
                }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}
pub(crate) use named_enum;

/// Gives an aggregate its read-only state: `restore` for repositories, field access for
/// everyone, and no way to change a field from outside.
macro_rules! aggregate {
    ($name:ident, $state:ident) => {
        impl $name {
            /// Rebuilds a saved aggregate. Only repositories should call this.
            pub fn restore(state: $state) -> Self {
                Self { state }
            }
        }

        impl std::ops::Deref for $name {
            type Target = $state;
            fn deref(&self) -> &$state {
                &self.state
            }
        }
    };
}
pub(crate) use aggregate;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_round_trip_to_the_second() {
        let time = Timestamp::parse("2026-12-28T04:25:45.678Z").unwrap();
        assert_eq!(time.to_string(), "2026-12-28T04:25:45Z");
        assert_eq!(Timestamp::parse(&time.to_string()).unwrap(), time);
        assert!(Timestamp::parse("yesterday").is_err());
    }

    #[test]
    fn titles_are_trimmed_and_never_empty() {
        assert_eq!(Title::new("  Read ").unwrap().as_str(), "Read");
        assert!(Title::new("  ").is_err());
    }
}
