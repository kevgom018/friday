//! Friday's adapters: the code that talks to SQLite, model providers, MCP servers, the OS keychain,
//! `friday.toml` and files. It implements the ports of `friday-application` and the
//! repositories of `friday-domain`; nothing in those crates knows it exists.

pub mod accounts;
pub mod backups;
pub mod cloud;
pub mod devices;
mod files;
pub mod launch;
pub mod llm;
pub mod mcp;
pub mod paths;
pub mod push;
pub mod secrets;
pub mod settings;
pub mod sqlite;
pub mod tools;
pub mod web;
