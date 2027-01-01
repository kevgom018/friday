//! Friday's use cases: everything a client, or the model through a tool, can ask for. Each
//! service covers one bounded context and works only with the domain model and *ports*, the
//! traits in [`ports`] and the domain's repositories that `friday-infrastructure` implements.

pub mod advice;
pub mod agent;
pub mod approvals;
pub mod audit;
pub mod backups;
pub mod cloud;
pub mod conversations;
pub mod devices;
pub mod imports;
pub mod integrations;
pub mod mail;
pub mod notifications;
pub mod planning;
pub mod ports;
pub mod refresh;
pub mod schedule;
pub mod sent;
pub mod settings;
pub mod stand_in;
pub mod time;
pub mod titles;
pub mod turns;
pub mod web;
pub mod work;

#[cfg(test)]
mod testing;

use anyhow::{Result, bail};

/// Picks the record a full id or unique prefix refers to. `matches` holds up to two ids.
fn unique<T: Copy>(kind: &str, given: &str, matches: &[T]) -> Result<T> {
    match matches {
        [id] => Ok(*id),
        [] => bail!("no {kind} matches `{given}`"),
        _ => bail!("`{given}` matches more than one {kind}; give more of the id"),
    }
}

fn prefix(kind: &str, given: &str) -> Result<String> {
    let prefix = given.trim().to_lowercase();
    if prefix.is_empty() {
        bail!("no {kind} id given");
    }
    Ok(prefix)
}
