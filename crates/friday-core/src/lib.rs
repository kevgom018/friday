//! Friday's brain: configuration, LLM providers, tools and the agent loop.
//!
//! The daemon (`fridayd`) and the CLI (`friday`) are thin layers over this crate.

pub mod agent;
pub mod config;
pub mod ipc;
pub mod llm;
pub mod paths;
pub mod secrets;
pub mod store;
pub mod tools;

use std::sync::Arc;

use anyhow::Result;
pub use async_trait::async_trait;

pub use agent::{Agent, AgentEvent, AgentSettings, Session, TurnIo};
pub use config::Config;

pub use store::Store;

/// Opens the database in Friday's data folder (`paths::database_file()`).
pub fn open_store() -> Result<Arc<Store>> {
    Ok(Arc::new(Store::open(&paths::database_file()?)?))
}

/// Builds the agent described by `config`: its default provider, the built-in and work
/// tools, and `store` for saving conversations and the audit log.
pub fn build_agent(config: &Config, store: Arc<Store>) -> Result<Agent> {
    let provider = llm::build_provider(&config.default_provider, config.provider(&config.default_provider)?)?;
    let tools = tools::ToolRegistry::with_builtins(paths::data_dir()?).with_work_tools(store.clone());
    Ok(Agent::new(provider, tools, AgentSettings::from(&config.assistant)).with_store(store))
}
