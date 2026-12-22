use super::*;
use quantick_engine::Side;

const OLD_FILE: &str = include_str!("../tests/fixtures/strategy-bank-v1.toml");

fn scratch(name: &str) -> PathBuf {
    let path = crate::scratch::thread_dir("strategy-bank").join(format!("{name}.toml"));
    let _ = std::fs::remove_file(&path);
    path
}

/// The fixture is what the store wrote before it moved here: it loads, and a
/// save writes it back byte for byte.
#[test]
fn a_file_the_old_store_wrote_loads_and_saves_back_unchanged() {
    let path = scratch("old-file");
    std::fs::write(&path, OLD_FILE).unwrap();
    let mut bank = StrategyBank::load_from(&path);
    assert_eq!(
        bank.names().collect::<Vec<_>>(),
        ["BF compra", "sell alarm"]
    );
    let row = bank.get("BF compra").expect("loaded").clone();
    bank.save("BF compra", row).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), OLD_FILE);
}

#[test]
fn saved_presets_reload_in_name_order() {
    let path = scratch("roundtrip");
    let mut bank = StrategyBank::load_from(&path);
    assert_eq!(bank.names().count(), 0);
    let sell = StoredPreset::starting_point(Side::Sell);
    bank.save("sell", sell.clone()).unwrap();
    bank.save(" buy ", StoredPreset::starting_point(Side::Buy))
        .unwrap();
    let reloaded = StrategyBank::load_from(&path);
    let rows = reloaded.rows();
    let names: Vec<&str> = rows.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["buy", "sell"], "trimmed, in name order");
    assert_eq!(reloaded.get("sell"), Some(&sell));
}

/// A newer build's file opens empty and is never written over.
#[test]
fn a_future_version_file_is_kept_and_not_overwritten() {
    let path = scratch("future");
    let future = "version = 99\n[presets.x]\ntrigger = \"force_bar\"\n";
    std::fs::write(&path, future).unwrap();
    let mut bank = StrategyBank::load_from(&path);
    assert_eq!(bank.names().count(), 0, "a future file reads as empty");
    let refused = bank.save("new", StoredPreset::starting_point(Side::Buy));
    assert!(refused.is_err(), "writes to it stay refused");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), future);
}

/// Loading migrates the vintage body key in memory; the next save writes only
/// the current key, so the warning does not repeat on every launch.
#[test]
fn a_loaded_vintage_preset_saves_without_its_old_key() {
    let path = scratch("vintage-resave");
    std::fs::write(
        &path,
        "version = 1\n\
         [presets.Vintage]\n\
         trigger = \"force_bar\"\n\
         side = \"sell\"\n\
         quantity = \"1\"\n\
         window = 20\n\
         min_factor = \"2\"\n\
         max_factor = \"4.5\"\n\
         min_body = \"100\"\n\
         tp_mult = \"1.0\"\n\
         sl_mult = \"1.2\"\n\
         rearm = \"one_shot\"\n",
    )
    .unwrap();
    let mut bank = StrategyBank::load_from(&path);
    bank.save("Other", StoredPreset::starting_point(Side::Buy))
        .unwrap();
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(!written.contains("min_body"), "{written}");
    let preset = StrategyBank::load_from(&path)
        .get("Vintage")
        .expect("still there")
        .clone();
    assert_eq!(preset.min_range, "100");
    assert!(preset.min_body.is_none());
}
