//! The one reader of `Cargo.toml` dependency tables every manifest guard
//! shares.
//!
//! Cargo lets a manifest say the same dependency in several shapes, and a
//! guard that reads only the common one passes the others green: the silent
//! pass a guard exists to prevent. So every shape is folded here into one
//! [`Dependency`], and [`crate::graph`] and [`crate::headless`] ask only that:
//!
//! - an inline entry, `quantick-engine = { path = "../engine" }`, however it is
//!   spaced and across as many lines as its brackets take;
//! - a dotted key, `serde.workspace = true`;
//! - a sub-table, `[dependencies.egui]` or
//!   `[target.'cfg(windows)'.dev-dependencies.foo]`, with its keys below;
//! - a rename, `alias = { package = "egui" }`: the crate is the `package`;
//! - workspace inheritance, `foo = { workspace = true }`, resolved through
//!   the root manifest's `[workspace.dependencies]`, which may carry the path,
//!   the rename and features of its own. An internal crate the root does not
//!   list is still known by its name, `quantick-<dir>`.
//!
//! A hand parser, because this crate has no dependencies. It is a line
//! reader, not TOML: it reads what this workspace writes, and where it is
//! approximate it errs towards reading an entry rather than dropping one.

use std::fs;
use std::path::Path;

/// The prefix every crate under `crates/` carries in its package name.
const INTERNAL_PREFIX: &str = "quantick-";

/// The dependency-table kinds, longest first so `dependencies` never matches
/// inside `dev-dependencies`.
const TABLE_KINDS: &[&str] = &["dev-dependencies", "build-dependencies", "dependencies"];

/// One dependency a manifest declares, whatever shape it was written in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Dependency {
    /// The table it sits in, as a header: `[dependencies]`,
    /// `[target.'cfg(windows)'.dev-dependencies]`. A sub-table's header is
    /// folded to its table's.
    pub(crate) table: String,
    /// The name the manifest gives it: the key, which a rename makes an alias.
    pub(crate) key: String,
    /// What the manifest writes for it, as one line: an inline value as
    /// written, or `{ k = v, ... }` gathered from dotted keys or a sub-table.
    pub(crate) value: String,
    /// The crate it really is: the `package` of a rename, the key otherwise.
    pub(crate) package: String,
    /// The directory under `crates/` it points at, if it is a sibling: the
    /// part of a `../` path after it, or the inherited one. A path that leaves
    /// `crates/` keeps its `../`, so a guard can report it rather than pass it.
    pub(crate) sibling: Option<String>,
    /// Every feature it turns on: its own list, and an inherited entry's.
    pub(crate) features: Vec<String>,
}

impl Dependency {
    /// Not a dev table: plain, build or target-specific.
    pub(crate) fn is_non_dev(&self) -> bool {
        !self.table.ends_with("dev-dependencies]")
    }

    /// A table the crate ships with: plain or target-specific, never dev or
    /// build. A crate a test links is not a crate production code consumes.
    pub(crate) fn is_production(&self) -> bool {
        self.is_non_dev() && !self.table.ends_with("build-dependencies]")
    }

    /// Whether it is `optional = true`. Read from the crate's own entry:
    /// cargo does not inherit `optional`.
    pub(crate) fn is_optional(&self) -> bool {
        flag_is_true(&self.value, "optional")
    }
}

/// Every dependency the manifest at `manifest` declares, in any table, with
/// workspace inheritance resolved against the root manifest under `root`.
pub(crate) fn read(root: &Path, manifest: &str) -> Vec<Dependency> {
    dependencies(manifest, &workspace_table(root))
}

/// The root manifest's `[workspace.dependencies]`, read with no inheritance:
/// the table every `workspace = true` entry resolves against. Empty when the
/// root manifest cannot be read, so an inheriting entry falls back on its name.
pub(crate) fn workspace_table(root: &Path) -> Vec<Dependency> {
    root_table(&fs::read_to_string(root.join("Cargo.toml")).unwrap_or_default())
}

/// [`workspace_table`] over the root manifest's text.
fn root_table(text: &str) -> Vec<Dependency> {
    dependencies(text, &[])
        .into_iter()
        .filter(|dependency| dependency.table == "[workspace.dependencies]")
        .map(|mut dependency| {
            // The root's paths are relative to the root, not to a crate.
            dependency.sibling = path_value(&dependency.value).map(|path| {
                path.trim_start_matches("./")
                    .strip_prefix("crates/")
                    .map_or_else(|| format!("../{path}"), str::to_owned)
            });
            dependency
        })
        .collect()
}

/// One dependency's table and key, with the `(attribute, value)` pairs read
/// for it so far; an inline value is one pair with no attribute.
type Gathered = (String, String, Vec<(String, String)>);

/// Every dependency `text` declares, in any table, each `(table, key)` once;
/// `workspace` is the root table a `workspace = true` entry inherits from.
pub(crate) fn dependencies(text: &str, workspace: &[Dependency]) -> Vec<Dependency> {
    // (table, key, attributes), in the order first seen. An inline value is
    // one attribute with no name.
    let mut gathered: Vec<Gathered> = Vec::new();
    for (header, key, value) in raw_entries(text, |header| split_header(header).is_some()) {
        let Some((table, sub_key)) = split_header(&header) else {
            continue;
        };
        let (key, attribute) = match sub_key {
            Some(sub_key) => (sub_key, Some(unquote(&key).to_owned())),
            None => match key.split_once('.') {
                Some((name, attribute)) => (
                    unquote(name).to_owned(),
                    Some(unquote(attribute).to_owned()),
                ),
                None => (unquote(&key).to_owned(), None),
            },
        };
        let attribute = (attribute.unwrap_or_default(), value);
        match gathered
            .iter_mut()
            .find(|(t, k, _)| *t == table && *k == key)
        {
            Some((_, _, attributes)) => attributes.push(attribute),
            None => gathered.push((table, key, vec![attribute])),
        }
    }
    gathered
        .into_iter()
        .map(|(table, key, attributes)| {
            let value = match attributes.as_slice() {
                [(name, value)] if name.is_empty() => value.clone(),
                _ => {
                    let pairs: Vec<String> = attributes
                        .iter()
                        .map(|(name, value)| format!("{name} = {value}"))
                        .collect();
                    format!("{{ {} }}", pairs.join(", "))
                }
            };
            resolve(table, key, value, workspace)
        })
        .collect()
}

/// A dependency with its crate, sibling and features worked out.
fn resolve(table: String, key: String, value: String, workspace: &[Dependency]) -> Dependency {
    let mut features: Vec<String> = features_listed(&value)
        .into_iter()
        .map(str::to_owned)
        .collect();
    let inherits = flag_is_true(&value, "workspace");
    let inherited = if inherits {
        workspace.iter().find(|root| root.key == key)
    } else {
        None
    };
    let (package, sibling) = if inherits {
        let package = inherited.map_or_else(|| key.clone(), |root| root.package.clone());
        let sibling = match inherited.and_then(|root| root.sibling.clone()) {
            Some(sibling) => Some(sibling),
            None => package.strip_prefix(INTERNAL_PREFIX).map(str::to_owned),
        };
        (package, sibling)
    } else {
        let package = quoted_value(&value, "package").unwrap_or_else(|| key.clone());
        let sibling =
            path_value(&value).and_then(|path| path.strip_prefix("../").map(str::to_owned));
        (package, sibling)
    };
    if let Some(root) = inherited {
        features.extend(root.features.iter().cloned());
    }
    Dependency {
        table,
        key,
        value,
        package,
        sibling,
        features,
    }
}

/// A dependency-table header split into the table it belongs to and, for a
/// sub-table, the dependency it names: `[dependencies.egui]` is
/// `([dependencies], egui)`. `None` for a header that is no dependency table.
///
/// TOML allows whitespace around a key's dots, so `[dependencies . foo]` is
/// read as `[dependencies.foo]`. And whatever the matching below makes of a
/// header, one whose text ends in `dependencies]` is a dependency table: the
/// test the guards used before this parser, kept as a floor.
fn split_header(header: &str) -> Option<(String, Option<String>)> {
    let header = strip_comment(header).trim();
    split_normalised(header).or_else(|| {
        (header.ends_with("dependencies]") && !header.starts_with("[["))
            .then(|| (header.to_owned(), None))
    })
}

/// [`split_header`] over a header with its dots' whitespace removed.
fn split_normalised(header: &str) -> Option<(String, Option<String>)> {
    let inner = header.strip_prefix('[')?.strip_suffix(']')?.trim();
    if inner.starts_with('[') {
        return None;
    }
    let inner = split_outside_quotes(inner, '.')
        .iter()
        .map(|segment| segment.trim())
        .collect::<Vec<_>>()
        .join(".");
    let inner = inner.as_str();
    for kind in TABLE_KINDS {
        if inner == *kind || inner.ends_with(&format!(".{kind}")) {
            return Some((format!("[{inner}]"), None));
        }
    }
    // A sub-table: the last `<kind>.` that starts a segment ends the table.
    let at = TABLE_KINDS
        .iter()
        .flat_map(|kind| {
            inner
                .match_indices(&format!("{kind}."))
                .filter(|(at, _)| *at == 0 || inner[..*at].ends_with('.'))
                .map(|(at, matched)| at + matched.len())
                .collect::<Vec<_>>()
        })
        .max()?;
    let table = &inner[..at - 1];
    let key = unquote(&inner[at..]).to_owned();
    (!key.is_empty()).then(|| (format!("[{table}]"), Some(key)))
}

/// `text` split at every `separator` outside a quoted string.
fn split_outside_quotes(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut quote: Option<char> = None;
    let mut start = 0;
    for (at, c) in text.char_indices() {
        match quote {
            Some(open) if c == open => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == separator => {
                parts.push(&text[start..at]);
                start = at + c.len_utf8();
            }
            None => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

/// A line without its trailing `#` comment: the text before the first `#`
/// outside a quoted string. So `{ path = "../engine" } # not workspace = true`
/// says nothing about inheritance.
fn strip_comment(line: &str) -> &str {
    split_outside_quotes(line, '#')
        .first()
        .copied()
        .unwrap_or(line)
}

/// A key or header segment without its surrounding quotes.
fn unquote(name: &str) -> &str {
    let name = name.trim();
    name.strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .or_else(|| {
            name.strip_prefix('\'')
                .and_then(|rest| rest.strip_suffix('\''))
        })
        .unwrap_or(name)
}

/// Whether every bracket a value opened has been closed.
///
/// Counting characters is enough here and would not be in general: it would
/// miscount a bracket inside a quoted string. No dependency value in this
/// workspace contains one, and a guard that over-reports a manifest is a guard
/// somebody will read — it fails loudly rather than passing quietly, which is
/// the direction an approximation is allowed to be wrong in.
fn brackets_balance(value: &str) -> bool {
    let opened = value.chars().filter(|c| *c == '{' || *c == '[').count();
    let closed = value.chars().filter(|c| *c == '}' || *c == ']').count();
    opened == closed
}

/// Every `key = value` line in the sections `section` accepts, as
/// `(header, key, value)`, with a value spanning several lines joined into
/// one.
///
/// Reading a manifest a physical line at a time is what an earlier version of
/// the graph guard did, and it let two things through. A perfectly valid
/// `rust_decimal="1"` has no spaces around its `=` and was skipped outright,
/// and an inline table written across lines hid everything below its first one.
/// Both are exactly the shape the guards exist to catch, so this splits on the
/// first `=` wherever it falls and keeps taking lines until the brackets close.
fn raw_entries(text: &str, section: impl Fn(&str) -> bool) -> Vec<(String, String, String)> {
    let mut entries = Vec::new();
    let mut header: Option<String> = None;
    let mut unclosed: Option<(String, String, String)> = None;

    for line in text.lines() {
        let trimmed = strip_comment(line).trim();

        // A value still waiting for its closing bracket swallows this line,
        // less its comment, rather than letting it be read as a new key.
        if let Some((at, key, value)) = unclosed.take() {
            let value = format!("{value} {trimmed}");
            if brackets_balance(&value) {
                entries.push((at, key, value));
            } else {
                unclosed = Some((at, key, value));
            }
            continue;
        }

        if trimmed.starts_with('[') {
            header = section(trimmed).then(|| trimmed.to_owned());
            continue;
        }
        let Some(at) = &header else {
            continue;
        };
        if trimmed.is_empty() {
            continue;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            continue;
        };
        let entry = (at.clone(), key.trim().to_owned(), value.trim().to_owned());
        if brackets_balance(&entry.2) {
            entries.push(entry);
        } else {
            unclosed = Some(entry);
        }
    }
    // A manifest whose last entry never closed is malformed; report what was
    // read rather than dropping it, so a guard can say so.
    entries.extend(unclosed);
    entries
}

/// Every `key = value` in the sections `section` accepts, as `(key, value)`:
/// how a guard reads a table that holds no dependencies, such as
/// `[features]`.
pub(crate) fn entries_in(text: &str, section: impl Fn(&str) -> bool) -> Vec<(String, String)> {
    raw_entries(text, section)
        .into_iter()
        .map(|(_, key, value)| (key, value))
        .collect()
}

/// What follows `key =` in a value, spaced or not, at the first place the key
/// is followed by an `=`.
fn after_key<'a>(value: &'a str, key: &str) -> Option<&'a str> {
    value
        .split(key)
        .skip(1)
        .find_map(|after| after.trim_start().strip_prefix('=').map(str::trim_start))
}

/// Whether a value sets `key = true`, spaced or not.
fn flag_is_true(value: &str, key: &str) -> bool {
    value.split(key).skip(1).any(|after| {
        after
            .trim_start()
            .strip_prefix('=')
            .is_some_and(|after_equals| after_equals.trim_start().starts_with("true"))
    })
}

/// The quoted string a value gives `key`, spaced or not.
fn quoted_value(value: &str, key: &str) -> Option<String> {
    let inside = after_key(value, key)?.strip_prefix('"')?;
    Some(inside.split('"').next()?.to_owned())
}

/// The `path` a value gives, as written.
fn path_value(value: &str) -> Option<String> {
    quoted_value(value, "path")
}

/// The quoted names in a value's `features = [...]` list. The list is the
/// first `features` followed by `= [`, so a `default-features = false` before
/// it cannot hide it.
pub(crate) fn features_listed(value: &str) -> Vec<&str> {
    let Some(list) = value.split("features").skip(1).find_map(|after| {
        after
            .trim_start()
            .strip_prefix('=')
            .and_then(|rest| rest.trim_start().strip_prefix('['))
            .and_then(|rest| rest.split(']').next())
    }) else {
        return Vec::new();
    };
    list.split('"').skip(1).step_by(2).collect()
}

#[cfg(test)]
#[path = "manifest_tests.rs"]
mod manifest_tests;
