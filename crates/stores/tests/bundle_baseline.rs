//! Literal pre-extraction oracles for observable read/notice order.
//!
//! The first oracle reads a log, and tracing caches a callsite's interest
//! process-wide: while its subscriber is the only one alive, a callsite first
//! reached on another test's thread is cached as "never" against that
//! thread's empty dispatcher. So the oracle reads only callsites no other test
//! reaches: the bundle's unknown-section notice and [`validate_logged`].
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable
)]

mod scratch {
    quantick_test_support::scratch!();
}

use quantick_stores::StoreError;
use quantick_stores::bundle::*;
use quantick_stores::home::CockpitStore;
use std::cell::RefCell;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

fn path(_: &str) -> PathBuf {
    panic!("fixture resolves its own paths")
}
fn validate(text: &str) -> Result<(), StoreError> {
    if text.contains("reject") {
        Err(StoreError::invalid("literal refusal"))
    } else {
        Ok(())
    }
}
/// The order oracle's validator; no other test may reach its log line.
fn validate_logged(text: &str) -> Result<(), StoreError> {
    tracing::info!("validator reached");
    validate(text)
}
fn store(key: &'static str) -> CockpitStore {
    validated_store(key, validate)
}
fn validated_store(
    key: &'static str,
    validate: fn(&str) -> Result<(), StoreError>,
) -> CockpitStore {
    CockpitStore {
        key,
        file: key,
        path,
        validate,
        in_bundle: true,
        local_keys: &["machine"],
    }
}
#[derive(Clone, Default)]
struct Buffer(Arc<Mutex<Vec<u8>>>);
impl Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn baseline_unknown_notices_precede_validation_error_but_not_version_error() {
    for version in [1, 99] {
        let buffer = Buffer::default();
        let writer = buffer.clone();
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        let text = format!(
            "version = {version}\n[sections.z_future]\nx = 1\n[sections.a_future]\nx = 1\n[sections.known]\nreject = true\n"
        );
        let bundle: Bundle = toml::from_str(&text).unwrap();
        let stores = [validated_store("known", validate_logged)];
        let error = tracing::subscriber::with_default(subscriber, || {
            apply(&bundle, &stores, &|_| {
                panic!("validation must prevent all path resolution")
            })
        })
        .unwrap_err();
        let log = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
        if version == 1 {
            assert_eq!(
                error.to_string(),
                "section \"known\" is not valid: literal refusal"
            );
            let a = log.find("section=a_future").unwrap();
            let z = log.find("section=z_future").unwrap();
            let validation = log.find("validator reached").unwrap();
            assert!(a < z && z < validation, "{log}");
        } else {
            assert_eq!(
                error.to_string(),
                "workspace file version 99 (this build reads 1)"
            );
            assert!(log.is_empty(), "{log}");
        }
    }
}

#[test]
fn baseline_capture_stops_before_later_paths_and_never_validates_export() {
    let dir = crate::scratch::ScratchDir::new("bundle-incremental");
    let stores = [store("first"), store("later")];
    std::fs::write(dir.join("first"), "broken = [").unwrap();
    let calls = RefCell::new(Vec::new());
    let error = capture("literal", &stores, &|store| {
        calls.borrow_mut().push(store.key);
        assert_eq!(store.key, "first");
        dir.join(store.file)
    })
    .unwrap_err();
    assert!(
        error
            .to_string()
            .starts_with(&format!("{} is not readable:", dir.join("first").display()))
    );
    assert_eq!(*calls.borrow(), ["first"]);
    std::fs::remove_file(dir.join("first")).unwrap();
    std::fs::write(dir.join("later"), "reject = true\nmachine = \"local\"\n").unwrap();
    calls.borrow_mut().clear();
    let bundle = capture("literal", &stores, &|store| {
        calls.borrow_mut().push(store.key);
        dir.join(store.file)
    })
    .unwrap();
    assert_eq!(*calls.borrow(), ["first", "later"]);
    assert_eq!(bundle.len(), 1);
    assert_eq!(
        bundle.sections["later"].get("reject").unwrap().as_bool(),
        Some(true)
    );
    assert!(bundle.sections["later"].get("machine").is_none());
}

#[test]
fn baseline_local_parse_failure_and_absent_key_preserve_incoming_local_value() {
    let dir = crate::scratch::ScratchDir::new("bundle-local-fallback");
    let stores = [store("known")];
    let bundle: Bundle = toml::from_str(
        "version = 1\n[sections.known]\nshape = \"round\"\nmachine = \"incoming\"\n",
    )
    .unwrap();
    for current in ["broken = [", "shape = \"square\"\n"] {
        std::fs::write(dir.join("known"), current).unwrap();
        apply(&bundle, &stores, &|store| dir.join(store.file)).unwrap();
        let held: toml::Value =
            toml::from_str(&std::fs::read_to_string(dir.join("known")).unwrap()).unwrap();
        assert_eq!(held["machine"].as_str(), Some("incoming"));
        assert_eq!(held["shape"].as_str(), Some("round"));
    }
}
