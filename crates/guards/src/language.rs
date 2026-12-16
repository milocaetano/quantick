//! Grep guard for the repository's one language.
//!
//! `CLAUDE.md` states the rule and owns its scope: everything written into a tracked file is English. The compiler cannot see a Portuguese comment, so it is enforced here, as [`crate::encoding`] enforces an encoding.
//!
//! Detection is by **word**, not by accented character, so a person's name (`López de Prado`) or UTF-8 test data is not a violation. The guard looks for Portuguese vocabulary in both accented and unaccented spellings.
//!
//! Words are compared after two normalisations:
//!
//! 1. **Unicode-aware lowercasing**; `grep -i` does not fold `PREÇO`.
//! 2. **Splitting on `_` and camelCase humps**, so `preco_medio` and `precoMedio` are both caught.
//!
//! What predates the rule is grandfathered in `ALLOWED`, listed so the debt stays visible and cannot grow.

use std::fs;
use std::path::Path;

use crate::Finding;

/// Portuguese vocabulary distinctive enough to be safe as whole words; deliberately short so the guard does not cry wolf.
const KEYWORDS: &[&str] = &[
    "não", "nao", "então", "entao", "também", "tambem", "porque", "você", "voce", "isso", "aqui",
    "quando", "arquivo", "pasta", "senha", "usuário", "usuario", "preço", "preco", "tela", "erro",
    "botão", "botao", "janela", "altura", "largura", "gráfico", "grafico", "precisa", "mensagem",
    "tamanho", "linha", "barra",
];

// Not listed: `índice`, a proper noun here (B3's *mini índice*).

/// Directories scanned, relative to the workspace root: product code, scripts, docs and agent instructions.
const SCANNED_DIRS: &[&str] = &["crates", "docs", ".claude/skills", ".claude/hooks"];

/// Extensions worth scanning; `.txt` covers the signed rationale in `crates/guards/size-baseline.txt`.
const SCANNED_EXTS: &[&str] = &["rs", "pine", "md", "html", "toml", "txt"];

/// Paths that already carried non-English prose when this guard was written, listed so the debt stays visible and bounded.
const ALLOWED: &[&str] = &[
    // This guard itself: its word list and fixtures are the mechanism, not prose.
    "crates/guards/src/language.rs",
    "crates/guards/src/language_tests.rs",
    // Doc comments quoting the trader's own bug reports verbatim (exempt as quotations).
    "crates/ui-egui/src/app/tests/drawings_tests.rs",
    "crates/ui-egui/src/app/tests/input_ui_tests.rs",
    // The Fib quotation.
    "crates/drawings/src/tools/fib.rs",
];

/// Split an identifier or sentence into comparable words: on non-alphanumerics and at each camelCase hump.
pub fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut prev_lower = false;
    for ch in line.chars() {
        if ch.is_alphanumeric() {
            if prev_lower && ch.is_uppercase() && !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
            current.extend(ch.to_lowercase());
            prev_lower = ch.is_lowercase();
        } else {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
            prev_lower = false;
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

fn scan(dir: &Path, root: &Path, violations: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.expect("dir entry is readable").path();
        if path.is_dir() {
            // `target/` holds vendored sources, not this repository's writing.
            if path.file_name().is_some_and(|n| n == "target") {
                continue;
            }
            scan(&path, root, violations);
            continue;
        }
        let relative = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        if !in_scope(&relative) {
            continue;
        }
        inspect(&path, &relative, violations);
    }
}

/// Whether a workspace-relative path is one this guard reads; the single owner of that question, shared with [`check_file`] so the suite and the hook agree.
fn in_scope(relative: &str) -> bool {
    SCANNED_DIRS
        .iter()
        .any(|dir| relative.starts_with(&format!("{dir}/")))
        && !relative.split('/').any(|part| part == "target")
        && relative
            .rsplit_once('.')
            .is_some_and(|(_, ext)| SCANNED_EXTS.contains(&ext))
}

/// The per-file half of the scan, shared with [`check_file`].
fn inspect(path: &Path, relative: &str, violations: &mut Vec<String>) {
    if ALLOWED.contains(&relative) {
        return;
    }
    let Ok(text) = fs::read_to_string(path) else {
        return;
    };
    for (line_no, line) in text.lines().enumerate() {
        if let Some(word) = words(line)
            .into_iter()
            .find(|w| KEYWORDS.contains(&w.as_str()))
        {
            violations.push(format!(
                "{relative}:{}: `{word}` — this repo writes in English",
                line_no + 1
            ));
        }
    }
}

/// What the guard asks for beyond the list of violations.
pub const REMEDY: &str = "See the English rule in CLAUDE.md; if the foreign text is the data — a \
                          localisation resource, a fixture reproducing a real system's string, an \
                          attributed quotation — say so in a comment and add the path to ALLOWED \
                          in crates/guards/src/language.rs.";

/// Every non-English word found in a scanned file.
pub fn check(root: &Path) -> Vec<Finding> {
    let mut violations = Vec::new();
    for dir in SCANNED_DIRS {
        scan(&root.join(dir), root, &mut violations);
    }
    // Every finding has one remedy, so the mapping is a wrap.
    violations
        .into_iter()
        .map(|v| Finding::new(v, REMEDY))
        .collect()
}

/// The same check for one file. A path outside the scanned directories, or
/// with an extension the guard does not read, reports nothing.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    if !in_scope(relative) {
        return Vec::new();
    }
    let mut violations = Vec::new();
    inspect(&root.join(relative), relative, &mut violations);
    // Every finding has one remedy, so the mapping is a wrap.
    violations
        .into_iter()
        .map(|v| Finding::new(v, REMEDY))
        .collect()
}

#[cfg(test)]
#[path = "language_tests.rs"]
mod language_tests;
