//! Grep guard for the repository's one language. `CLAUDE.md` states the rule and owns its scope:
//! everything written into a tracked file is English.
//!
//! Detection is by **word**, not by accented character: an accented-letter scan would fire on a
//! person's name such as `López de Prado` and on data under test such as `{"é": "naïve"}`. The
//! guard looks for Portuguese vocabulary, in both its accented and unaccented spellings.
//!
//! Words are compared after two normalisations:
//!
//! 1. **Unicode-aware lowercasing**, so `PREÇO` is caught as `preço` is.
//! 2. **Splitting on `_` and on camelCase humps**, so `preco_medio` and `precoMedio` are both
//!    caught.
//!
//! What predates the rule is grandfathered in `ALLOWED`, listed so the debt stays visible and
//! cannot grow.

use std::fs;
use std::path::Path;

use crate::Finding;
use crate::walk::{self, Links, Missed};

/// Portuguese vocabulary distinctive enough to be safe as whole words in an English codebase, in
/// both spellings a keyboard produces. Deliberately short: a word that could plausibly turn up
/// inside English prose or an identifier — `para`, `com`, `no`, `da` — is left out. It catches the
/// common case; reading the prose is still the code-review's job.
const KEYWORDS: &[&str] = &[
    "não", "nao", "então", "entao", "também", "tambem", "porque", "você", "voce", "isso", "aqui",
    "quando", "arquivo", "pasta", "senha", "usuário", "usuario", "preço", "preco", "tela", "erro",
    "botão", "botao", "janela", "altura", "largura", "gráfico", "grafico", "precisa", "mensagem",
    "tamanho", "linha", "barra",
];

// `índice` is deliberately not listed: B3 names its own contracts *mini índice* (WIN) and *mini
// dólar* (WDO), so the word is a proper noun in this domain.

/// Directories scanned, relative to the workspace root: product code, the scripts shipped with it,
/// the prose that documents it, and the operating instructions agents read. Ignored local mission
/// state is out of scope.
const SCANNED_DIRS: &[&str] = &["crates", "docs", ".claude/skills", ".claude/hooks"];

/// Extensions worth scanning inside those directories. `.txt` covers the guard manifest and raise
/// files under `crates/guards/`, whose comments are the signed justifications.
const SCANNED_EXTS: &[&str] = &["rs", "md", "html", "toml", "txt"];

/// Paths that already carried non-English prose when the rule began, grandfathered because the rule
/// grades the lines a diff authors. Translating any of them is welcome as its own change.
const ALLOWED: &[&str] = &[
    // This guard itself: its word list and test fixtures are the mechanism, not prose.
    "crates/guards/src/language.rs",
    "crates/guards/src/language_tests.rs",
    // The trader's own bug report, quoted verbatim in `input_ui_tests.rs`: exempt under the
    // quotation rule.
    "crates/ui-egui/src/app/tests/drawings_tests.rs",
    "crates/ui-egui/src/app/tests/input_ui_tests.rs",
    // Holds no listed word today.
    "crates/drawings/src/tools/fib.rs",
];

/// Split an identifier or sentence into comparable words: on anything that is
/// not alphanumeric, and again at each camelCase hump. `preco_medio`,
/// `precoMedio` and `preco medio` all yield `preco`.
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

/// Whether a workspace-relative path is one this guard reads. The single owner of that question,
/// called by the walker and by [`check_file`], so the suite and the edit-time hook cannot disagree
/// about what is in scope.
fn in_scope(relative: &str) -> bool {
    SCANNED_DIRS
        .iter()
        .any(|dir| relative.starts_with(&format!("{dir}/")))
        && !relative.split('/').any(|part| part == "target")
        && relative
            .rsplit_once('.')
            .is_some_and(|(_, ext)| SCANNED_EXTS.contains(&ext))
}

/// The per-file half of the scan, shared with [`check_file`] so the
/// whole-repo run and the edit-time hook read the same file the same way.
fn inspect(root: &Path, relative: &str) -> Vec<Finding> {
    if ALLOWED.contains(&relative) {
        return Vec::new();
    }
    // A file outside `crates/` that does not decode has no other guard to
    // name it, so this one does.
    let text = match fs::read_to_string(root.join(relative)) {
        Ok(text) => text,
        Err(e) => return vec![Missed::unread(relative, &e).finding()],
    };
    let mut findings = Vec::new();
    for (line_no, line) in text.lines().enumerate() {
        if let Some(word) = words(line)
            .into_iter()
            .find(|w| KEYWORDS.contains(&w.as_str()))
        {
            findings.push(Finding::new(
                format!(
                    "{relative}:{}: `{word}` — this repo writes in English",
                    line_no + 1
                ),
                REMEDY,
            ));
        }
    }
    findings
}

/// What the guard asks for beyond the list of violations.
pub const REMEDY: &str = "See the English rule in CLAUDE.md; if the foreign text is the data — a \
                          localisation resource, a fixture reproducing a real system's string, an \
                          attributed quotation — say so in a comment and add the path to ALLOWED \
                          in crates/guards/src/language.rs.";

/// Every non-English word found in a scanned file.
pub fn check(root: &Path) -> Vec<Finding> {
    let mut findings = Vec::new();
    for dir in SCANNED_DIRS {
        let listing = walk::files(root, dir, Links::Follow, &walk::outside_target, &in_scope);
        findings.extend(listing.missed.iter().map(Missed::finding));
        for relative in &listing.files {
            findings.extend(inspect(root, relative));
        }
    }
    findings
}

/// The same check for one file. A path outside the scanned directories, or
/// with an extension the guard does not read, reports nothing.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    if !in_scope(relative) || walk::absent(root, relative) {
        return Vec::new();
    }
    inspect(root, relative)
}

#[cfg(test)]
#[path = "language_tests.rs"]
mod language_tests;
