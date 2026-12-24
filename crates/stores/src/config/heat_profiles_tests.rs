use crate::StoreError;
use crate::config::AppConfig;
use quantick_orderflow::heat_profile::{BLUISH_HEAT_PROFILE, HeatColours};
use quantick_orderflow::{HeatProfile, HeatRamp as _};

/// Two feeds; `profiles` lands in the first one's table, where a
/// `[heat_profiles.<name>]` header also may start.
fn config(profiles: &str) -> Result<AppConfig, StoreError> {
    let config: AppConfig = toml::from_str(&format!(
        r#"
default_feed = "spot"
default_symbol = "AAAUSDT"
[[feeds]]
id = "spot"
name = "Spot"
provider = "binance"
symbols = ["AAAUSDT", "BBBUSDT"]
{profiles}
[[feeds]]
id = "b3"
name = "B3"
provider = "metatrader"
symbols = ["WINZ26", "WING27"]
"#
    ))
    .map_err(StoreError::parse)?;
    config.validate()?;
    Ok(config)
}

/// An asset reads the profile its feed picks for it; every other asset,
/// and every asset on a feed that picks none, reads the default.
#[test]
fn an_asset_reads_the_profile_its_config_picks() {
    let config = config(r#"symbol_heat_profiles = { "AAAUSDT" = "classic" }"#).unwrap();
    let classic = HeatColours::Classic.profile();
    assert_eq!(config.heat_profile("spot", "AAAUSDT"), classic);
    assert_eq!(config.heat_profile("spot", "BBBUSDT"), BLUISH_HEAT_PROFILE);
    assert_eq!(config.heat_profile("b3", "WINZ26"), BLUISH_HEAT_PROFILE);
    // A recording of the asset replayed on another feed keeps its look.
    for feed in ["b3", "replay"] {
        assert_eq!(config.heat_profile(feed, "AAAUSDT"), classic);
    }
    assert_eq!(config.heat_profile("replay", "CCC"), HeatProfile::default());
}

/// A name no profile holds, as the removed colourful look's `default`, reads
/// bluish and refuses nothing else in the file.
#[test]
fn an_unknown_profile_reads_bluish_and_keeps_the_rest_of_the_config() {
    let config =
        config(r#"symbol_heat_profiles = { "AAAUSDT" = "default", "BBBUSDT" = "classic" }"#)
            .unwrap();
    assert_eq!(config.heat_profile("spot", "AAAUSDT"), BLUISH_HEAT_PROFILE);
    assert_eq!(
        config.heat_profile("spot", "BBBUSDT"),
        HeatColours::Classic.profile()
    );
}

/// A built-in name defined again, or a key matching no offered symbol, is
/// refused at load.
#[test]
fn a_taken_name_or_a_key_matching_nothing_is_refused() {
    for (profiles, refusal) in [
        (
            "[heat_profiles.default]\nband_cuts = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.85, 0.9, 0.92, 0.94, 0.96, 0.98, 0.99]",
            "built in",
        ),
        (
            r#"symbol_heat_profiles = { "ZZZ*" = "calm" }"#,
            "matches none",
        ),
    ] {
        let error = config(profiles).unwrap_err().to_string();
        assert!(error.contains(refusal), "{error}");
    }
}

/// Every asset the shipped config offers opens bluish, B3's included.
#[test]
fn the_shipped_config_reads_every_asset_bluish() {
    let shipped: AppConfig = crate::config::embedded();
    shipped.validate().unwrap();
    for (feed, symbol) in [
        ("binance", "BTCUSDT"),
        ("binance-futures", "BTCUSDT.p"),
        ("binance", "ETHUSDT"),
        ("metatrader-b3", "WINZ26"),
        ("metatrader-b3", "WDOZ26"),
        ("cedro", "WINZ26"),
    ] {
        let profile = shipped.heat_profile(feed, symbol);
        assert_eq!(profile, BLUISH_HEAT_PROFILE, "{feed} {symbol}");
    }
}

/// A profile the config defines (its band cuts and its ramp) is one an
/// asset picks by name, like a built-in one.
#[test]
fn a_profile_the_config_defines_is_picked_by_name() {
    let config = config(
        r##"symbol_heat_profiles = { "AAAUSDT" = "quiet" }

[heat_profiles.quiet]
band_cuts = [0.5, 0.8, 0.9, 0.93, 0.95, 0.96, 0.97, 0.975, 0.98, 0.985, 0.99, 0.992, 0.994, 0.996, 0.998]
once_per_level = true
rank_rows = true
ramp = ["#000000", "#101010", "#202020", "#303030", "#404040", "#505050", "#606060", "#707070", "#FFFFFF"]
"##,
    )
    .unwrap();
    let quiet = config.heat_profile("spot", "AAAUSDT");
    assert_eq!(quiet.band_ranks.share(0), 0.5);
    assert_eq!(quiet.band_ranks.share(14), 0.998);
    assert!(quiet.once_per_level && quiet.rank_rows);
    assert_eq!(quiet.ramp_rgb(1.0, false), Some([0xFF; 3]));
    assert_eq!(
        config.heat_profile_names(),
        ["calm", "default", "classic", "black_and_white", "quiet"]
    );
    assert_eq!(config.heat_profile("spot", "BBBUSDT"), BLUISH_HEAT_PROFILE);
}

/// A defined profile whose cuts fall or whose ramp is not nine colours is
/// refused as the config is read.
#[test]
fn a_defined_profile_with_falling_cuts_or_a_bad_colour_is_refused() {
    for (table, refusal) in [
        (
            "band_cuts = [0.5, 0.4, 0.9, 0.93, 0.95, 0.96, 0.97, 0.975, 0.98, 0.985, 0.99, 0.992, 0.994, 0.996, 0.998]",
            "band cut 2 is not above band cut 1",
        ),
        (
            "band_cuts = [0.5, 0.8, 0.9, 0.93, 0.95, 0.96, 0.97, 0.975, 0.98, 0.985, 0.99, 0.992, 0.994, 0.996, 0.998]\nramp = [\"#000000\", \"#101010\", \"#202020\", \"#303030\", \"#404040\", \"#505050\", \"#606060\", \"#707070\", \"white\"]",
            "'white'",
        ),
    ] {
        let error = config(&format!("[heat_profiles.quiet]\n{table}"))
            .unwrap_err()
            .to_string();
        assert!(error.contains(refusal), "{error}");
    }
}

/// Every malformed ramp colour is refused by name; a good one reads the same
/// in either case.
#[test]
fn a_ramp_colour_is_a_hash_and_six_hex_digits() {
    let ramp_ending = |colour: &str| {
        config(&format!(
            r##"symbol_heat_profiles = {{ "AAAUSDT" = "quiet" }}

[heat_profiles.quiet]
band_cuts = [0.5, 0.8, 0.9, 0.93, 0.95, 0.96, 0.97, 0.975, 0.98, 0.985, 0.99, 0.992, 0.994, 0.996, 0.998]
ramp = ["#000000", "#101010", "#202020", "#303030", "#404040", "#505050", "#606060", "#707070", "{colour}"]
"##
        ))
    };
    for bad in [
        "#+1+2+3", "#zz3031", "#d6303", "#d630311", "d63031", "#d63é1",
    ] {
        let error = ramp_ending(bad).unwrap_err().to_string();
        let refusal = format!("the ramp colour '{bad}', which is not #RRGGBB");
        assert!(error.contains(&refusal), "{error}");
    }
    for good in ["#AB12EF", "#ab12ef"] {
        let quiet = ramp_ending(good).unwrap().heat_profile("spot", "AAAUSDT");
        assert_eq!(
            quiet.ramp_rgb(1.0, false),
            Some([0xAB, 0x12, 0xEF]),
            "{good}"
        );
    }
}

/// A profile a file defined before a built-in took its name is still the one
/// that file's assets read in.
#[test]
fn a_file_keeps_its_own_profile_under_a_later_built_in_name() {
    let config = config(
        r#"symbol_heat_profiles = { "AAAUSDT" = "classic" }

[heat_profiles.classic]
band_cuts = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.85, 0.9, 0.92, 0.94, 0.96, 0.98, 0.99]"#,
    )
    .unwrap();
    let own = config.heat_profile("spot", "AAAUSDT");
    assert_eq!(own.band_ranks.share(0), 0.1);
    let names = config.heat_profile_names();
    assert_eq!(names.iter().filter(|name| **name == "classic").count(), 1);
}
