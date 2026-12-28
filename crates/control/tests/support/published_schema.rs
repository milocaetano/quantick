//! Shared test-only released-document inventory, not a compatibility implementation.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{collections::BTreeMap, fs};

use quantick_control::{
    canonical::raw_digest,
    schema::{SchemaDirection, require_compatible_version},
};
use serde_json::Value;

#[path = "released_pack.rs"]
mod released_pack;
use released_pack::{PACK_FILE, read_pack, release_dir, unpack};

/// One retained release: its directory under `schemas/control/released`, the
/// digest of its pack, and which generator owns each document.
pub struct Release {
    pub directory: &'static str,
    /// `raw_digest` of the whole pack file. It freezes the inventory as well as
    /// the documents: editing, adding or deleting one changes the digest.
    pack_digest: &'static str,
    /// The documents the tag's `public_schema_documents()` names; the
    /// application owns every other one.
    core: &'static [&'static str],
    app: usize,
}

impl Release {
    /// Whether `pack` is, byte for byte, the frozen pack file.
    fn matches(&self, pack: &[u8]) -> bool {
        raw_digest(pack) == self.pack_digest
    }
}

/// Every schema document the `v0.1.0` tag published, at commit
/// `cf686b020e9b6d8c8897ef1e72dc7d866fde3b5c`.
pub const V0_1_0: Release = Release {
    directory: "v0.1.0",
    pack_digest: "sha256:0976e4fc262da3854d0bf8886f979658054507ca70570546566c958d3a22df20",
    core: &[
        "capability-descriptor-v1.schema.json",
        "control-error-v1.schema.json",
        "event-cursor-v1.schema.json",
        "handshake-reply-v1.schema.json",
        "handshake-request-v1.schema.json",
        "handshake-response-v1.schema.json",
        "instance-descriptor-v1.schema.json",
        "page-cursor-v1.schema.json",
        "request-envelope-v1.schema.json",
        "response-envelope-v1.schema.json",
    ],
    app: 403,
};

/// Every retained release; a generated set must stay compatible with each.
pub const RELEASES: [Release; 1] = [V0_1_0];

struct Document {
    file_name: String,
    owner: &'static str,
    version: u32,
}

pub struct ReleasedSchemas {
    documents: Vec<Document>,
    schemas: BTreeMap<String, Value>,
}

impl ReleasedSchemas {
    /// Every retained release, oldest first.
    pub fn all() -> Vec<Self> {
        RELEASES.iter().map(Self::load).collect()
    }

    pub fn load(release: &Release) -> Self {
        let pack = read_pack(release.directory);
        assert!(
            release.matches(pack.as_bytes()),
            "released {}/{PACK_FILE} changed; each line is one document, so `git diff` names it",
            release.directory
        );
        let mut documents = Vec::new();
        let mut schemas = BTreeMap::new();
        for (file_name, text) in unpack(&pack) {
            let version: u32 = file_name
                .strip_suffix(".schema.json")
                .and_then(|stem| stem.rsplit_once("-v"))
                .and_then(|(_, version)| version.parse().ok())
                .unwrap_or_else(|| panic!("no version in the name {file_name}"));
            assert!(version >= 1, "{file_name}");
            let owner = if release.core.contains(&file_name.as_str()) {
                "core"
            } else {
                "app"
            };
            schemas.insert(file_name.clone(), serde_json::from_str(&text).unwrap());
            documents.push(Document {
                file_name,
                owner,
                version,
            });
        }
        let actual_files = fs::read_dir(release_dir(release.directory))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(actual_files, [PACK_FILE], "released file inventory differs");
        for (owner, expected) in [("core", release.core.len()), ("app", release.app)] {
            assert_eq!(
                documents.iter().filter(|d| d.owner == owner).count(),
                expected,
                "released {} {owner} count",
                release.directory
            );
        }
        Self { documents, schemas }
    }

    pub fn schema(&self, name: &str) -> &Value {
        self.schemas.get(name).expect("known released schema")
    }

    pub fn check_generated(
        &self,
        owner: &str,
        generated: impl IntoIterator<Item = (String, Value)>,
    ) -> Result<(), String> {
        if !matches!(owner, "core" | "app") {
            return Err(format!("unknown schema owner: {owner}"));
        }
        let mut current = BTreeMap::new();
        for (name, schema) in generated {
            if current.insert(name.clone(), schema).is_some() {
                return Err(format!("duplicate generated schema: {name}"));
            }
        }
        // Check the complete retained set first. Iterating only today's
        // generated documents would silently accept a removed published route.
        for document in self.documents.iter().filter(|d| d.owner == owner) {
            if !current.contains_key(&document.file_name) {
                return Err(format!("missing published schema: {}", document.file_name));
            }
        }
        for document in self.documents.iter().filter(|d| d.owner == owner) {
            // The exact filename is the versioned identity. A newly published
            // successor cannot replace the retained document in this map.
            require_compatible_version(
                SchemaDirection::of_file_name(&document.file_name),
                document.version,
                self.schema(&document.file_name),
                document.version,
                &current[&document.file_name],
            )
            .map_err(|error| format!("{}: {error}", document.file_name))?;
        }
        Ok(())
    }
}

/// Exercise complete coverage without recompiling a deliberately broken catalog.
pub fn assert_each_removal_fails(
    released: &ReleasedSchemas,
    owner: &str,
    generated: &[(String, Value)],
) {
    assert!(released.check_generated(owner, []).is_err());
    for document in released.documents.iter().filter(|d| d.owner == owner) {
        let removed = &document.file_name;
        let remaining = generated
            .iter()
            .filter(|(name, _)| name != removed)
            .cloned();
        assert_eq!(
            released.check_generated(owner, remaining),
            Err(format!("missing published schema: {removed}"))
        );
    }
    // A successor can coexist with its predecessor, but cannot replace its
    // published route.
    let mut with_successor = generated.to_vec();
    let (original, successor) = released
        .documents
        .iter()
        .filter(|document| document.owner == owner)
        .map(|document| {
            let successor = document.file_name.replace(
                &format!("-v{}.schema.json", document.version),
                &format!("-v{}.schema.json", document.version + 1),
            );
            (&document.file_name, successor)
        })
        .find(|(_, successor)| generated.iter().all(|(name, _)| name != successor))
        .unwrap();
    let schema = generated
        .iter()
        .find(|(name, _)| name == original)
        .unwrap()
        .1
        .clone();
    with_successor.push((successor, schema));
    released
        .check_generated(owner, with_successor.clone())
        .unwrap();
    with_successor.retain(|(name, _)| name != original);
    assert_eq!(
        released.check_generated(owner, with_successor),
        Err(format!("missing published schema: {original}"))
    );
}

#[test]
fn one_changed_byte_or_a_missing_document_breaks_the_pinned_digest() {
    for release in &RELEASES {
        let pack = read_pack(release.directory);
        assert!(release.matches(pack.as_bytes()));
        for position in [0, pack.len() / 2, pack.len() - 1] {
            let mut edited = pack.clone().into_bytes();
            edited[position] ^= 1;
            assert!(!release.matches(&edited), "byte {position}");
        }
        let (_, without_first) = pack.split_once('\n').unwrap();
        assert!(!release.matches(without_first.as_bytes()));
    }
}
