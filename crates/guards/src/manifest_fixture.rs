//! Writes a manifest section into a scratch tree. Tests only.

use std::path::Path;
use std::{fs, io};

/// Create or replace one `[section]` of `file` under `root`, keeping the others.
pub fn write_section(root: &Path, file: &str, section: &str, body: &str) -> io::Result<()> {
    let path = root.join(file);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let header = format!("[{section}]");
    let mut out = String::new();
    let mut replaced = false;
    for line in fs::read_to_string(&path).unwrap_or_default().lines() {
        if line.starts_with('[') {
            replaced = line == header;
        }
        if !replaced {
            out.push_str(line);
            out.push('\n');
        }
    }
    out.push_str(&format!("{header}\n{body}"));
    if !out.ends_with('\n') {
        out.push('\n');
    }
    fs::write(path, out)
}
