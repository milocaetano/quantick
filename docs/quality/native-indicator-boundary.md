# Native indicator boundary

The `extension_boundary` guard (`crates/guards/src/extension_boundary.rs`) holds two things, both written in the `[extension-boundary]` section of `crates/guards/manifest.txt`:

- **Shapes.** One `!shape` line each for `QuantickApp`, `ChartState`, `IndicatorRegistry` and `IndicatorHost`: visibility, field names and types in order, and the exact method signatures of the trait.
- **Caps.** The declaration and implementation lines of `QuantickApp` and `ChartState`, each on its own: one shrinking does not make room for the other. Lines are counted once per root and file, so nested spans are not charged twice and moving a block to another file keeps its charge.

The first measurement, file by file, is in this page's history: `git show 3cbb9af2f:docs/quality/native-indicator-boundary.md`. Tests: `crates/guards/tests/extension_boundary.rs`.

## Supported formatted-source grammar

The dependency-free scanner walks all `.rs` files under `crates/ui-egui/src` and `crates/chart/src` (where `ChartState` lives), including ordinary unregistered sibling files and inline modules. It omits `tests/` and `target/` directories, and reuses `size::production_flags` exactly for top-level `#[cfg(test)]` items. It first lexes the complete file and checks that classifier markers/exclusion ends occur at valid lexical boundaries, so a marker or column-zero brace inside string data cannot silently suppress production scope. Indented test helpers stay conservatively counted as in the existing classifier.

Lexing supports UTF-8, LF/CRLF, whitespace, line comments, nested block comments, ordinary/byte/C strings, raw strings with matching hash delimiters, character/byte-character literals, lifetime/label identifiers, and balanced parentheses, brackets and braces. Strings remain single tokens; comments and inter-token whitespace disappear from the shape. Delimiter and unterminated lexical input errors name the source path/line. This is not a full Rust expression/type checker.

Protected declarations are named brace structs and the named IndicatorHost trait. All four are non-generic. Visibility tokens (including restricted `pub(...)`) are normalized. Named field types use balanced token groups and generic angle brackets, with trailing commas; attributed/conditional protected fields and attributed protected declarations are unsupported diagnostics. Host members are ordinary semicolon-terminated method signatures, without attributes/default bodies. A missing, duplicate, tuple/unit or unsupported target is an error, never an empty contract.

Protected implementation items accept canonical root names or qualified paths ending in them, with optional leading `::`, for inherent implementations or non-generic path-named trait implementations. Whitespace and line breaks in these headers are immaterial. Generics, where clauses, references/associated self types, unsafe/default modifiers, attributes and other protected headers outside that subset receive an unsupported-scope diagnostic. `impl Trait` whose nearest enclosing delimiter is a parenthesis/bracket, or immediately follows a return arrow, is not an implementation item. An intervening brace block restores item context: explicit root implementations inside a parenthesized const expression or an array's const length are counted. Ordinary implementation braces are scanned, including nested explicit items, and the per-root union avoids double counting.

Direct root-renaming `use` aliases (including grouped imports) and type aliases involving a root are rejected. Current callback aliases remain supported as `fn(...) -> ...` and `Box<dyn Fn(...) -> ... + ...>`; they name callable values rather than the root. There is no recursive alias graph or type-resolution claim.

Macro token trees containing a protected identifier receive an unsupported protected-scope diagnostic, rather than being counted as if already expanded. Unrelated declaration macros and protected names inside literal data remain allowed. Production `include!` and explicit path-attributed modules receive unsupported-source-layout diagnostics because the canonical directory walk cannot certify the imported scope. Explicit out-of-line production `mod tests;` and `mod target;` declarations (including raw identifiers and visibility modifiers) also receive a diagnostic because they may import a skipped directory. Top-level `#[cfg(test)]` declarations retain the existing exclusion; inline modules remain scanned, including root implementations inside them. Source symlinks are unsupported. This is intentionally a canonical source-layout scanner, not a macro expander or filesystem module resolver.

Unreadable directories/files, invalid UTF-8, missing/duplicate baseline records, malformed counts and unsupported source forms are findings. The budget parser reuses `ratchet::Policy`. Each root cap is written with a little room, takes no raise file, and nothing asks for it to follow the source down. The GUARDS entry drives whole checks, app-source/baseline `check_file`, CLI checks and ordinary workspace tests. Existing size, cycle, context, graph, language and other guard policies/baselines are unchanged.

## Known limits

This guard is not complete semantic coupling analysis. It does not expand macros or procedural derives, resolve synthesized protected names, follow indirect helper authority, count root-carrying free functions, or reject net-neutral rewrites inside a root's existing line budget. A helper called from a tiny root method can grow outside the root total. These are documented limits, not negative tests advertised as rejected cases. Same-leaf-name protected declarations are rejected as ambiguous duplicates rather than semantically resolved.

The baseline is a reviewed source contract, not tamper-proof policy. Explicit contract/cap amendments remain visible review changes.
