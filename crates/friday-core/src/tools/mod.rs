//! Tools are the things Friday can do. Each one describes itself to the model with a
//! JSON Schema and runs when the model calls it.
//!
//! Integrations (calendar, email, Moodle) arrive in Phase 4, as MCP servers registered here.
//! See docs/development.md, "Adding a tool".

mod builtin;
mod work;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use serde_json::Value;

use crate::llm::ToolSpec;
use crate::store::Store;

#[async_trait]
pub trait Tool: Send + Sync {
    fn spec(&self) -> ToolSpec;

    /// Whether Friday must ask the user before running it. Say yes for anything
    /// that sends, deletes, books, pays or writes outside Friday's own notes.
    fn needs_confirmation(&self) -> bool {
        false
    }

    /// Runs the tool. The returned text goes back to the model.
    async fn call(&self, input: Value) -> Result<String>;
}

/// The tools the agent offers the model. Kept sorted by name, so the tool list
/// is the same on every request (that keeps prompt caching effective).
#[derive(Clone, Default)]
pub struct ToolRegistry {
    tools: BTreeMap<String, Arc<dyn Tool>>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// The built-in tools. `data_dir` is where they keep files, such as notes.
    pub fn with_builtins(data_dir: PathBuf) -> Self {
        let mut registry = Self::new();
        registry.register(builtin::CurrentTime);
        registry.register(builtin::SystemInfo);
        registry.register(builtin::SaveNote::new(data_dir.join("notes.md")));
        registry.register(builtin::ReadNotes::new(data_dir.join("notes.md")));
        registry
    }

    /// Adds the work-board and schedule tools, which read and write `store`.
    pub fn with_work_tools(mut self, store: Arc<Store>) -> Self {
        self.register(work::ListWork::new(store.clone()));
        self.register(work::SaveTask::new(store.clone()));
        self.register(work::SaveGoal::new(store.clone()));
        self.register(work::ListSchedule::new(store.clone()));
        self.register(work::SaveEvent::new(store.clone()));
        self.register(work::SaveRoutine::new(store));
        self
    }

    pub fn register(&mut self, tool: impl Tool + 'static) {
        let tool: Arc<dyn Tool> = Arc::new(tool);
        self.tools.insert(tool.spec().name, tool);
    }

    pub fn get(&self, name: &str) -> Option<Arc<dyn Tool>> {
        self.tools.get(name).cloned()
    }

    pub fn specs(&self) -> Vec<ToolSpec> {
        self.tools.values().map(|tool| tool.spec()).collect()
    }
}
