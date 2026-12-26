//! Test-only reader of a frozen release's packed schemas: one line per
//! document, holding its original file name and its schema. Generators always
//! published two-space pretty JSON with a trailing newline, so rendering a
//! line that way gives back the published bytes. `published_schema.rs` pins the
//! digest of the whole pack.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use serde::Deserialize;
use serde_json::Value;

pub const PACK_FILE: &str = "schemas.jsonl";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Line {
    file_name: String,
    schema: Value,
}

/// A retained release's directory. Every consuming crate sits immediately
/// beneath `crates/`.
pub fn release_dir(directory: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../schemas/control/released")
        .join(directory)
}

/// The packed lines of a retained release, still packed.
pub fn read_pack(directory: &str) -> String {
    fs::read_to_string(release_dir(directory).join(PACK_FILE))
        .unwrap_or_else(|error| panic!("read released {directory} schemas: {error}"))
}

/// Each packed document's published text, by its original file name.
pub fn unpack(pack: &str) -> BTreeMap<String, String> {
    let mut texts = BTreeMap::new();
    for line in pack.lines() {
        let Line { file_name, schema } = serde_json::from_str(line).unwrap();
        let text = format!("{}\n", serde_json::to_string_pretty(&schema).unwrap());
        assert!(
            texts.insert(file_name.clone(), text).is_none(),
            "duplicate released identity: {file_name}"
        );
    }
    texts
}
