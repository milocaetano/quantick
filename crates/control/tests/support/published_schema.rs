//! Shared test-only released-document inventory, not a compatibility implementation.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{collections::BTreeMap, fs};

use quantick_control::{
    canonical::raw_digest,
    schema::{SchemaDirection, require_compatible_version},
};
use serde::Deserialize;
use serde_json::Value;

#[path = "released_pack.rs"]
mod released_pack;
use released_pack::{PACK_FILE, read_pack, release_dir, unpack};

/// One retained release: its directory under `schemas/control/released`, where
/// its documents came from, and how many each generator owns.
pub struct Release {
    pub directory: &'static str,
    source_tag: Option<&'static str>,
    source_commit: &'static str,
    // Freeze the inventory as well as its files: deleting a manifest row must
    // not turn a formerly published schema into an untested document.
    manifest_digest: &'static str,
    core: usize,
    app: usize,
}

/// The original main baseline.
pub const MAIN_BASELINE: Release = Release {
    directory: "v1",
    source_tag: None,
    source_commit: "a808b2d87b36d73041027e4d20c053544b454a96",
    manifest_digest: "sha256:fff12d5cc40eb0219ae336693b7aaea2e3f52695964d5da3a99b71c04ee87079",
    core: 10,
    app: 46,
};

/// Every schema document the `v0.1.0` tag published.
pub const V0_1_0: Release = Release {
    directory: "v0.1.0",
    source_tag: Some("v0.1.0"),
    source_commit: "cf686b020e9b6d8c8897ef1e72dc7d866fde3b5c",
    manifest_digest: "sha256:5945559131f00a735e13683c91226659304a7b8f37ced6ef1e99d7019fbd124d",
    core: 10,
    app: 403,
};

/// Every retained release; a generated set must stay compatible with each.
pub const RELEASES: [Release; 2] = [MAIN_BASELINE, V0_1_0];

#[derive(Deserialize)]
struct Manifest {
    #[serde(default)]
    source_tag: Option<String>,
    source_commit: String,
    source_repository: String,
    documents: Vec<Document>,
}

#[derive(Deserialize)]
struct Document {
    file_name: String,
    owner: String,
    version: u32,
    source_path: String,
    sha256: String,
}

impl Document {
    /// Whether `text` is, byte for byte, what the release published.
    fn matches(&self, text: &str) -> bool {
        raw_digest(text.as_bytes()) == self.sha256
    }
}

pub struct ReleasedSchemas {
    manifest: Manifest,
    schemas: BTreeMap<String, Value>,
}

impl ReleasedSchemas {
    /// Every retained release, oldest first.
    pub fn all() -> Vec<Self> {
        RELEASES.iter().map(Self::load).collect()
    }

    pub fn load(release: &Release) -> Self {
        let root = release_dir(release.directory);
        let bytes = fs::read(root.join("manifest.json")).unwrap_or_else(|error| {
            panic!("read released {} manifest: {error}", release.directory)
        });
        assert_eq!(
            raw_digest(&bytes),
            release.manifest_digest,
            "released {} inventory changed",
            release.directory
        );
        let manifest: Manifest = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(manifest.source_tag.as_deref(), release.source_tag);
        assert_eq!(manifest.source_commit, release.source_commit);
        assert_eq!(
            manifest.source_repository,
            "https://github.com/milocaetano/quantick"
        );
        let texts = unpack(&read_pack(release.directory));
        let mut schemas = BTreeMap::new();
        for document in &manifest.documents {
            assert!(matches!(document.owner.as_str(), "core" | "app"));
            assert!(document.version >= 1);
            assert!(
                document
                    .file_name
                    .ends_with(&format!("-v{}.schema.json", document.version)),
                "version {} is not named by {}",
                document.version,
                document.file_name
            );
            assert_eq!(
                document.source_path,
                format!("schemas/control/{}", document.file_name)
            );
            let text = texts
                .get(&document.file_name)
                .unwrap_or_else(|| panic!("missing released {}", document.file_name));
            assert!(
                document.matches(text),
                "released bytes changed: {}",
                document.file_name
            );
            assert!(
                schemas
                    .insert(
                        document.file_name.clone(),
                        serde_json::from_str(text).unwrap()
                    )
                    .is_none(),
                "duplicate released identity: {}",
                document.file_name
            );
        }
        assert!(
            texts.keys().eq(schemas.keys()),
            "released {} packs a schema its manifest does not list",
            release.directory
        );
        let mut actual_files = fs::read_dir(root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect::<Vec<_>>();
        actual_files.sort();
        assert_eq!(
            actual_files,
            ["manifest.json", PACK_FILE],
            "released file inventory differs"
        );
        for (owner, expected) in [("core", release.core), ("app", release.app)] {
            assert_eq!(
                manifest
                    .documents
                    .iter()
                    .filter(|d| d.owner == owner)
                    .count(),
                expected,
                "released {} {owner} count",
                release.directory
            );
        }
        Self { manifest, schemas }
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
        for document in self.manifest.documents.iter().filter(|d| d.owner == owner) {
            if !current.contains_key(&document.file_name) {
                return Err(format!("missing published schema: {}", document.file_name));
            }
        }
        for document in self.manifest.documents.iter().filter(|d| d.owner == owner) {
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
    for document in released
        .manifest
        .documents
        .iter()
        .filter(|d| d.owner == owner)
    {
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
        .manifest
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
fn every_unpacked_schema_matches_its_manifest_hash_and_an_edited_one_does_not() {
    for release in &RELEASES {
        let released = ReleasedSchemas::load(release);
        let pack = read_pack(release.directory);
        assert_eq!(pack.lines().count(), released.manifest.documents.len());
        for (document, line) in released.manifest.documents.iter().zip(pack.lines()) {
            let name = &document.file_name;
            assert!(document.matches(&unpack(line)[name]), "{name}");
            let edited = line.replacen(r#""schema":{"#, r#""schema":{"edited":true,"#, 1);
            assert_ne!(edited, line, "{name}");
            assert!(!document.matches(&unpack(&edited)[name]), "{name}");
        }
    }
}
