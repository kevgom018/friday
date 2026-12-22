//! Friday's brain: configuration, LLM providers, tools and the agent loop.
//!
//! The daemon (`fridayd`) and the CLI (`friday`) are thin layers over this crate.

pub mod agent;
pub mod config;
pub mod ipc;
pub mod llm;
pub mod paths;
pub mod secrets;
pub mod tools;

use anyhow::Result;
pub use async_trait::async_trait;

pub use agent::{Agent, AgentEvent, AgentSettings, Session, TurnIo};
pub use config::Config;

/// Builds the agent described by `config`: its default provider plus the built-in tools.
pub fn build_agent(config: &Config) -> Result<Agent> {
    let provider = llm::build_provider(&config.default_provider, config.provider(&config.default_provider)?)?;
    let tools = tools::ToolRegistry::with_builtins(paths::data_dir()?);
    Ok(Agent::new(provider, tools, AgentSettings::from(&config.assistant)))
}
