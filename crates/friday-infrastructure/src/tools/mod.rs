//! Tools that work directly with this computer. Tools for Friday's own records are in
//! `friday-core`, because they go through the use cases.

mod builtin;

use std::path::PathBuf;

use friday_application::ports::ToolRegistry;

/// Registers the built-in tools. `data_dir` is where they keep files, such as notes.
pub fn register_builtins(registry: &mut ToolRegistry, data_dir: PathBuf) {
    registry.register(builtin::CurrentTime);
    registry.register(builtin::SystemInfo);
    registry.register(builtin::SaveNote::new(data_dir.join("notes.md")));
    registry.register(builtin::ReadNotes::new(data_dir.join("notes.md")));
}
