use super::*;

/// A preset file of this test's own. `thread_dir` rather than a
/// `ScratchFile`, because a `PresetStore` outlives the expression that
/// built it and keeps writing to the path.
fn scratch_path(name: &str) -> PathBuf {
    crate::scratch::thread_dir("preset-test").join(format!("{name}.toml"))
}

fn sample_value(marker: &str) -> toml::Value {
    toml::Value::Table(
        [(String::from("marker"), toml::Value::String(marker.into()))]
            .into_iter()
            .collect(),
    )
}

#[test]
fn custom_presets_survive_a_restart_via_the_versioned_file() {
    let path = scratch_path("roundtrip");
    {
        let mut store = PresetStore::load_from(&path);
        assert!(store.save_custom_preset("fib-retracement", "mine", sample_value("a"), false));
        store.set_default_preset("fib-retracement", Some("mine".into()));
    }
    // A fresh load — the "restart".
    let store = PresetStore::load_from(&path);
    assert_eq!(store.custom_preset_names("fib-retracement"), ["mine"]);
    assert_eq!(
        store.load_custom_preset("fib-retracement", "mine"),
        Some(sample_value("a"))
    );
    assert_eq!(
        store.default_preset("fib-retracement"),
        Some("mine".to_owned())
    );
    let _ = std::fs::remove_file(&path);
}

#[test]
fn overwriting_needs_explicit_consent() {
    let path = scratch_path("overwrite");
    let mut store = PresetStore::load_from(&path);
    assert!(store.save_custom_preset("fib-retracement", "mine", sample_value("a"), false));
    assert!(
        !store.save_custom_preset("fib-retracement", "mine", sample_value("b"), false),
        "an existing name is not silently replaced"
    );
    assert_eq!(
        store.load_custom_preset("fib-retracement", "mine"),
        Some(sample_value("a"))
    );
    assert!(store.save_custom_preset("fib-retracement", "mine", sample_value("b"), true));
    assert_eq!(
        store.load_custom_preset("fib-retracement", "mine"),
        Some(sample_value("b"))
    );
    let _ = std::fs::remove_file(&path);
}

#[test]
fn deleting_the_default_preset_returns_to_the_builtin_start() {
    let path = scratch_path("delete-default");
    let mut store = PresetStore::load_from(&path);
    store.save_custom_preset("fib-extension", "targets+", sample_value("x"), false);
    store.set_default_preset("fib-extension", Some("targets+".into()));
    store.delete_custom_preset("fib-extension", "targets+");
    assert_eq!(store.default_preset("fib-extension"), None);
    assert!(store.custom_preset_names("fib-extension").is_empty());
    let _ = std::fs::remove_file(&path);
}

/// The chore this removes is the one the trader actually complained
/// about: a Fib whose levels, per-level colours and labels had to be
/// rebuilt every session, because the only thing that survived a restart
/// was the outline colour.
#[test]
fn a_default_configuration_survives_a_restart() {
    let path = scratch_path("default-config");
    let mine = sample_value("my-levels");
    {
        let mut store = PresetStore::load_from(&path);
        assert_eq!(store.default_config("fib-retracement", Ground::Light), None);
        store.set_default_config("fib-retracement", Ground::Light, Some(mine.clone()));
    }
    let store = PresetStore::load_from(&path);
    assert_eq!(
        store.default_config("fib-retracement", Ground::Light),
        Some(mine)
    );
    assert_eq!(
        store.default_config("fib-extension", Ground::Light),
        None,
        "one tool's configuration is not every tool's"
    );
    let _ = std::fs::remove_file(&path);
}

/// Clearing it is a real state, not an absence the next save has to fix:
/// the reset button writes `None` and the file must come back empty.
#[test]
fn resetting_the_configuration_writes_the_absence_through() {
    let path = scratch_path("reset-config");
    {
        let mut store = PresetStore::load_from(&path);
        store.set_default_config("rectangle", Ground::Light, Some(sample_value("boxy")));
        store.set_default_config("rectangle", Ground::Light, None);
    }
    let store = PresetStore::load_from(&path);
    assert_eq!(store.default_config("rectangle", Ground::Light), None);
    let _ = std::fs::remove_file(&path);
}

/// A file written before the configuration slot existed still reads —
/// the key is optional and the format version does not move for it.
#[test]
fn a_file_without_the_configuration_slot_still_loads() {
    let path = scratch_path("older-file");
    std::fs::write(
        &path,
        "version = 1

[tools.\"trend-line\".style]
color = \"#ff0000\"
width_px = 2.0
fill_alpha = 12
",
    )
    .expect("the scratch file is writable");
    let store = PresetStore::load_from(&path);
    assert!(
        store.default_style("trend-line", Ground::Light).is_some(),
        "the older file must still be read, not rejected"
    );
    assert_eq!(store.default_config("trend-line", Ground::Light), None);
    let _ = std::fs::remove_file(&path);
}

/// The chore this removes: setting the colour on every single object.
#[test]
fn a_default_style_survives_a_restart() {
    let path = scratch_path("default-style");
    let mine = DrawingStyle {
        color: quantick_chart::style::PremultipliedRgba::from_rgb(0xFF, 0xA0, 0x10),
        width_px: 2.5,
        fill_alpha: 40,
    };
    {
        let mut store = PresetStore::load_from(&path);
        assert_eq!(store.default_style("trend-line", Ground::Light), None);
        store.set_default_style("trend-line", Ground::Light, Some(mine));
    }
    let store = PresetStore::load_from(&path);
    assert_eq!(store.default_style("trend-line", Ground::Light), Some(mine));
    assert_eq!(
        store.default_style("rectangle", Ground::Light),
        None,
        "the choice is per tool, not a global repaint"
    );
    let _ = std::fs::remove_file(&path);
}

/// The file is tracked so a human can read and edit it; a colour that
/// does not parse must fall back to the built-in start, never to a
/// silently different colour.
#[test]
fn a_hand_broken_colour_is_no_default_rather_than_a_wrong_one() {
    let path = scratch_path("broken-colour");
    std::fs::write(
        &path,
        "version = 1
[tools.\"trend-line\".style]
color = \"not-a-colour\"
width_px = 1.0
fill_alpha = 10
",
    )
    .unwrap();
    let store = PresetStore::load_from(&path);
    assert_eq!(store.default_style("trend-line", Ground::Light), None);
    let _ = std::fs::remove_file(&path);
}

/// Every malformed colour costs only the style it is in: the rest of the
/// file loads. A good one reads the same in either case.
#[test]
fn a_malformed_style_colour_costs_only_that_style() {
    let path = scratch_path("malformed-colours");
    let style = |colour: &str| {
        let text = format!(
            "version = 1
[tools.\"trend-line\".style]
color = \"{colour}\"
width_px = 1.0
fill_alpha = 10
[tools.\"rectangle\".style]
color = \"#8ab4f8\"
width_px = 1.0
fill_alpha = 10
"
        );
        std::fs::write(&path, text).unwrap();
        let store = PresetStore::load_from(&path);
        let other = store.default_style("rectangle", Ground::Light);
        assert!(other.is_some(), "{colour}: the other tool keeps its style");
        store.default_style("trend-line", Ground::Light)
    };
    for bad in [
        "#+1+2+3", "#zz3031", "#d6303", "#d630311", "d63031", "#d63é1",
    ] {
        assert_eq!(style(bad), None, "{bad}");
    }
    for good in ["#AB12EF", "#ab12ef"] {
        let read = style(good).map(|style| style.color.to_array());
        assert_eq!(read, Some([0xAB, 0x12, 0xEF, 0xFF]), "{good}");
    }
    let _ = std::fs::remove_file(&path);
}

/// A width or opacity edited past the slider's range is clamped, not
/// trusted: the file is editable, and an out-of-range value must not
/// produce a drawing the UI cannot represent.
#[test]
fn hand_edited_values_are_clamped_to_what_the_sliders_allow() {
    let path = scratch_path("clamp");
    std::fs::write(
        &path,
        "version = 1
[tools.\"rectangle\".style]
color = \"#8ab4f8\"
width_px = 99.0
fill_alpha = 255
",
    )
    .unwrap();
    let store = PresetStore::load_from(&path);
    let style = store
        .default_style("rectangle", Ground::Light)
        .expect("a readable style");
    assert_eq!(style.width_px, crate::MAX_DRAWING_WIDTH_PX);
    assert_eq!(style.fill_alpha, crate::MAX_DRAWING_FILL_ALPHA);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn an_unknown_file_version_starts_empty_instead_of_guessing() {
    let path = scratch_path("future-version");
    std::fs::write(&path, "version = 99\n[tools]\n").unwrap();
    let store = PresetStore::load_from(&path);
    assert!(store.custom_preset_names("fib-retracement").is_empty());
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_file_this_build_cannot_read_is_never_written_over() {
    for (label, text) in [("unreadable", "not = [toml"), ("newer", "version = 9\n")] {
        let path = crate::scratch::thread_dir(label).join(PRESETS_FILE);
        std::fs::write(&path, text).unwrap();
        let mut store = PresetStore::load_from(&path);
        assert!(store.save_custom_preset("trend-line", "mine", toml::Value::Boolean(true), false));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text, "{label}");
    }
}
