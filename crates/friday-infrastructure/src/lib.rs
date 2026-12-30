//! Friday's adapters: the code that talks to SQLite, model providers, the OS keychain,
//! `friday.toml` and files. It implements the ports of `friday-application` and the
//! repositories of `friday-domain`; nothing in those crates knows it exists.

pub mod launch;
pub mod llm;
pub mod paths;
pub mod secrets;
pub mod settings;
pub mod sqlite;
pub mod tools;
