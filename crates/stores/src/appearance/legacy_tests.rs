use super::{DARK_HASHES, LIGHT_HASHES, current_source, fnv1a};
use crate::appearance::{AppearanceStore, Builtin, load};
use crate::scratch::ScratchDir;
use quantick_appearance::{DARK, LIGHT, ResolvedTheme, Token};

/// The two historical blobs kept as evidence; the others live only as hashes
/// in `legacy.rs`, with the commit each came from.
const LIGHT_BLOB: &str = include_str!("legacy-light-d4a42dc1.toml");
const DARK_BLOB: &str = include_str!("legacy-dark-f32407a0.toml");

#[test]
fn kept_blobs_hash_into_their_tables_and_any_one_byte_edit_does_not() {
    for (blob, table, current) in [
        (LIGHT_BLOB, &LIGHT_HASHES[..], LIGHT),
        (DARK_BLOB, &DARK_HASHES[..], DARK),
    ] {
        assert!(table.contains(&fnv1a(blob.as_bytes())));
        for source in [blob.to_owned(), blob.replace('\n', "\r\n")] {
            assert_eq!(current_source(&source), Some(current));
        }
        let mut edited = blob.as_bytes().to_vec();
        edited[blob.len() / 2] ^= 1;
        let edited = String::from_utf8(edited).unwrap();
        assert_eq!(current_source(&edited), None);
        assert_eq!(current_source(&format!("{blob} ")), None);
    }
    let mut all = [&LIGHT_HASHES[..], &DARK_HASHES[..]].concat();
    all.sort_unstable();
    all.dedup();
    assert_eq!(
        all.len(),
        LIGHT_HASHES.len() + DARK_HASHES.len(),
        "hashes are distinct"
    );
}

/// Whoever changes a bundled theme is told here to append its hash, so a
/// copy saved from the bundle before keeps following the bundle.
#[test]
fn each_table_ends_on_the_bundle_as_it_is_now() {
    for (name, table, bundle) in [
        ("LIGHT_HASHES", &LIGHT_HASHES[..], LIGHT),
        ("DARK_HASHES", &DARK_HASHES[..], DARK),
    ] {
        let now = fnv1a(bundle.replace("\r\n", "\n").as_bytes());
        assert_eq!(
            table.last(),
            Some(&now),
            "the bundled theme changed: append {now:#018x} to {name} and remove nothing"
        );
    }
}

#[test]
fn historical_dark_choice_retains_builtin_identity_and_loads_current_dark() {
    for source in [DARK_BLOB.to_owned(), DARK_BLOB.replace('\n', "\r\n")] {
        let scratch = ScratchDir::new("legacy-dark-choice");
        let path = scratch.join("appearance.toml");
        let choice_path = scratch.join("appearance.toml.choice.toml");
        std::fs::write(&choice_path, &source).unwrap();
        let store = AppearanceStore::open(path.clone());
        assert_eq!(store.builtin(), Some(Builtin::Dark));
        assert_eq!(store.source(), Some(quantick_appearance::DARK));
        let current = ResolvedTheme::parse(quantick_appearance::DARK).unwrap();
        assert_eq!(store.resolved(), &current);
        assert_eq!(std::fs::read_to_string(&choice_path).unwrap(), source);
        let custom = format!("# Authored copy\n{source}");
        std::fs::write(&choice_path, &custom).unwrap();
        let store = AppearanceStore::open(path.clone());
        assert_eq!(store.builtin(), None);
        assert_eq!(store.source(), Some(custom.as_str()));
        std::fs::remove_file(&choice_path).unwrap();
        std::fs::write(&path, &source).unwrap();
        let store = AppearanceStore::open(path);
        assert_eq!(store.builtin(), None);
        assert_eq!(store.source(), Some(source.as_str()));
    }
}

#[test]
fn historical_builtin_choices_load_current_light_without_rewriting_files() {
    let dark = ResolvedTheme::default();
    for source in [LIGHT_BLOB.to_owned(), LIGHT_BLOB.replace('\n', "\r\n")] {
        let scratch = ScratchDir::new("legacy-light-choice");
        let path = scratch.join("appearance.toml");
        let choice_path = scratch.join("appearance.toml.choice.toml");
        let authored = "version=1\nname='Authored'\n";
        std::fs::write(&path, authored).unwrap();
        std::fs::write(&choice_path, &source).unwrap();
        for _ in 0..2 {
            let store = AppearanceStore::open(path.clone());
            assert_eq!(store.builtin(), Some(Builtin::Light));
            assert_eq!(store.source(), Some(LIGHT));
            assert_eq!(store.resolved(), &ResolvedTheme::parse(LIGHT).unwrap());
            assert_eq!(
                store.resolved().color(Token::ChartGrid).to_array(),
                [186, 187, 187, 255]
            );
            assert!(store.durable());
            assert!(!store.load_failed());
            assert_eq!(
                store.resolved().bookmap().color(Token::Canvas),
                ResolvedTheme::parse(LIGHT)
                    .unwrap()
                    .bookmap()
                    .color(Token::Canvas)
            );
            assert_eq!(
                store.resolved().bookmap().candle_fill_opacity,
                dark.candle_fill_opacity
            );
            assert_eq!(store.resolved().bookmap().orderflow, dark.orderflow);
            assert_ne!(
                store.resolved().color(Token::Canvas),
                dark.color(Token::Canvas)
            );
            assert_eq!(std::fs::read_to_string(&choice_path).unwrap(), source);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), authored);
        }
        let mut store = AppearanceStore::open(path.clone());
        store.apply_builtin(Builtin::Light, true).unwrap();
        assert_eq!(std::fs::read_to_string(&choice_path).unwrap(), LIGHT);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), authored);
    }
}

#[test]
fn authored_historical_sources_and_modified_choices_remain_exact() {
    let known = LIGHT_BLOB;
    let scratch = ScratchDir::new("legacy-light-authored");
    let path = scratch.join("appearance.toml");
    std::fs::write(&path, known).unwrap();
    let store = AppearanceStore::open(path.clone());
    assert_eq!(store.source(), Some(known));
    assert_eq!(store.builtin(), None);
    assert_eq!(load(&path).unwrap().source(), Some(known));
    let choice_path = scratch.join("appearance.toml.choice.toml");
    for custom in [
        format!("# Authored copy\n{known}"),
        known.replacen("name = \"Light\"", "name = \"Custom\"", 1),
        known.replacen("canvas =", "canvas  =", 1),
        known.replacen("#FFFFFF", "#FAFAFA", 1),
        known.trim_end().to_owned(),
    ] {
        assert_ne!(custom, known);
        std::fs::write(&choice_path, &custom).unwrap();
        let store = AppearanceStore::open(path.clone());
        assert!(!store.load_failed());
        assert_eq!(store.source(), Some(custom.as_str()));
        assert_eq!(store.builtin(), None);
        assert_eq!(std::fs::read_to_string(&choice_path).unwrap(), custom);
    }
}

/// An authored Light file older than the strip, brand and replay tokens keeps
/// Light for all three: the strip from its own inset, the others from Light.
#[test]
fn authored_light_before_the_strip_tokens_resolves_light_values() {
    let known = LIGHT_BLOB;
    assert!(!known.contains("tab_strip") && !known.contains("brand"));
    let scratch = ScratchDir::new("legacy-light-strip-tokens");
    let path = scratch.join("appearance.toml");
    std::fs::write(&path, known).unwrap();
    let store = AppearanceStore::open(path);
    assert_eq!(store.builtin(), None);
    let (resolved, light) = (store.resolved(), ResolvedTheme::parse(LIGHT).unwrap());
    let dark = ResolvedTheme::default();
    assert_eq!(
        resolved.color(Token::TabStrip).to_array(),
        [0xE6, 0xE6, 0xE6, 255],
        "the file's own inset"
    );
    for token in [Token::Brand, Token::ReplayInk] {
        assert_eq!(resolved.color(token), light.color(token), "{}", token.key());
        assert_ne!(resolved.color(token), dark.color(token), "{}", token.key());
    }
}

#[test]
fn historical_choice_loads_with_writes_refused_and_invalid_choice_stays_untouched() {
    use quantick_workspace::write_refusal::{WritesRefused, refuse_writes_on_this_thread};
    let scratch = ScratchDir::new("legacy-light-refused");
    let path = scratch.join("appearance.toml");
    let choice_path = scratch.join("appearance.toml.choice.toml");
    std::fs::write(&choice_path, LIGHT_BLOB).unwrap();
    refuse_writes_on_this_thread(Some(WritesRefused {
        hooks: vec!["QUANTICK_UNKNOWN_TEST".into()],
    }));
    let mut store = AppearanceStore::open(path.clone());
    let failed_save = store.apply_builtin(Builtin::Light, true);
    refuse_writes_on_this_thread(None);
    assert_eq!(store.builtin(), Some(Builtin::Light));
    assert_eq!(store.source(), Some(LIGHT));
    assert!(failed_save.is_err());
    assert_eq!(std::fs::read_to_string(&choice_path).unwrap(), LIGHT_BLOB);
    let invalid = "version = 99\nname = 'Light'\n";
    std::fs::write(&choice_path, invalid).unwrap();
    assert!(AppearanceStore::open(path).load_failed());
    assert_eq!(std::fs::read_to_string(choice_path).unwrap(), invalid);
}
