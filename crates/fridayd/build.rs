//! Puts the web app for paired phones inside `fridayd`, if it was built (web/README.md). So one program
//! is all there is to install, and the page is always the one that belongs to it.

use std::error::Error;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::{env, fs};

fn main() -> Result<(), Box<dyn Error>> {
    let web = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?).join("web");
    // The folder around it is always there, so building it later is noticed.
    println!("cargo::rerun-if-changed={}", web.display());
    let app = web.join("app");
    let mut files = Vec::new();
    if app.is_dir() {
        list(&app, &mut files)?;
    }
    files.sort();
    let mut table = String::from("&[\n");
    for file in &files {
        let address = file.strip_prefix(&app)?.to_str().ok_or("a file's name isn't UTF-8")?;
        writeln!(table, "    ({:?}, include_bytes!({file:?})),", format!("/{address}"))?;
    }
    table.push(']');
    fs::write(Path::new(&env::var("OUT_DIR")?).join("web.rs"), table)?;
    Ok(())
}

fn list(folder: &Path, files: &mut Vec<PathBuf>) -> Result<(), Box<dyn Error>> {
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        match path.is_dir() {
            true => list(&path, files)?,
            false => files.push(path),
        }
    }
    Ok(())
}
