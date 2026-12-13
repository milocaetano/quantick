use super::*;
use quantick_orderflow::{BubbleSizeReference, ConsumptionMark, INV_PHI};

#[test]
fn the_embedded_file_parses_and_carries_a_valid_active_preset() {
    let file = parse(EMBEDDED_DEFAULT).expect("embedded presets");
    assert!(!file.presets.is_empty());
    assert!(
        file.get(&file.active).is_some(),
        "active preset '{}' must exist",
        file.active
    );
    for preset in &file.presets {
        assert!(preset.bubbles.max_radius >= preset.bubbles.min_radius);
    }
}

#[test]
fn the_shipped_default_preset_is_the_code_default() {
    // The file a new user reads and the behaviour a fresh install gets are
    // the same thing said twice, so they are asserted to agree. Without
    // this, changing one default in code silently leaves the published
    // preset describing a chart the app no longer draws.
    let shipped = embedded();
    assert_eq!(
        shipped.active, "default",
        "a fresh install opens on the shipped default"
    );
    let preset = shipped
        .get("default")
        .expect("the shipped file carries a preset named 'default'");
    assert_eq!(preset.bubbles, BubbleStyle::default());
}

#[test]
fn every_shipped_preset_draws_the_best_bid_and_ask_lines() {
    assert!(HeatmapConfig::default().live_lane.bbo_lines);
    for preset in &embedded().presets {
        assert!(preset.live_lane.bbo_lines, "{}", preset.name);
    }
}

#[test]
fn only_crypto_shipped_presets_opt_into_stable_size_and_depth_averaging() {
    let shipped = embedded();
    for preset in &shipped.presets {
        let crypto = preset.name.starts_with("Binance BTC") || preset.name == "Crypto default";
        assert_eq!(
            preset.bubbles.viewport_scale.is_some(),
            crypto,
            "{}",
            preset.name
        );
        assert_eq!(preset.live_lane.stable_size, crypto, "{}", preset.name);
        assert_eq!(
            preset.live_lane.depth_time_averaging, crypto,
            "{}",
            preset.name
        );
        assert_eq!(
            preset.live_lane.forward_book_preview, crypto,
            "{}",
            preset.name
        );
        if crypto {
            assert!(preset.live_lane.native_tape);
            assert!(preset.overlap_merge);
            let tick = preset.tick_bubbles.unwrap();
            assert!(tick.viewport_scale.is_some());
            assert_eq!(
                tick.reference_mode,
                quantick_orderflow::TickReferenceMode::VisibleMax
            );
            assert_eq!(
                tick.max_radius,
                if preset.name.contains("perpetual") {
                    36.0
                } else {
                    32.0
                },
                "{}",
                preset.name
            );
            assert_eq!(tick.label_min_radius, 8.0);
            assert_eq!(tick.opacity, 0.9);
            assert!(!tick.zoom_regions, "{}", preset.name);
            assert!(!tick.peaks(), "{}", preset.name);
        } else if let Some(tick) = preset.tick_bubbles {
            // The mini index: the one look whose spheres pool by the
            // zoom, one sphere per peak of each region's volume profile,
            // sized against what is on screen.
            assert_eq!(preset.name, "mini index regions");
            assert!(tick.zoom_regions);
            assert!(tick.peaks());
            assert!(tick.viewport_scale.is_some());
            assert_eq!(
                tick.reference_mode,
                quantick_orderflow::TickReferenceMode::VisibleMax
            );
            assert_eq!(tick.max_radius, 18.0);
        }
    }
    assert_eq!(parse(&render(&shipped).unwrap()).unwrap(), shipped);
}

#[test]
fn a_retired_key_is_named_rather_than_ignored_in_silence() {
    // The file still loads — that is the point of ignoring unknown keys —
    // but a preset that asked for the vertical front by name now draws a
    // crown, and nothing else in the app would ever say so.
    let legacy = "
            active = \"mine\"
            [[presets]]
            name = \"mine\"
            [presets.bubbles]
            show_consumption_front = true
        ";
    assert_eq!(
        retired_keys(legacy),
        vec![("show_consumption_front", "consumption_mark")]
    );
    let parsed = parse(legacy).expect("a legacy file still parses");
    assert_eq!(
        parsed.get("mine").expect("preset").bubbles.consumption_mark,
        ConsumptionMark::Crown
    );

    // And a file written today says nothing, so the warning stays rare
    // enough to mean something — even though the shipped file documents
    // the migration by name in a comment, which must not count as setting
    // it.
    assert!(retired_keys(EMBEDDED_DEFAULT).is_empty());
    assert!(
        EMBEDDED_DEFAULT.contains("show_consumption_front"),
        "the shipped file explains the migration, so this test is really \
             asserting that a comment is not an assignment"
    );
    assert!(retired_keys("# show_consumption_front = true").is_empty());
}

#[test]
fn the_shipped_default_aggregates_before_it_draws() {
    // The calm the visual language buys is spent immediately if every
    // print still gets its own mark. These three windows are what keep the
    // count down, and they were once lost by moving `active` to a preset
    // that inherited the bare code defaults — the layer stayed correct and
    // became unreadable. Pinned so that cannot happen quietly again.
    let preset = embedded()
        .get("default")
        .cloned()
        .expect("the shipped default");
    assert!(
        preset.cluster_ms >= 500,
        "compatible prints inside half a second must become one bubble, not {}",
        preset.cluster_ms
    );
    assert!(
        preset.dust_merge_ms > 0,
        "prints too small to read must fold into one bubble per price range"
    );
    assert!(
        preset.candle_summary,
        "a closed bar must summarize into pies; without it history is a wall of specks"
    );
}

#[test]
fn every_shipped_preset_keeps_its_radii_on_the_golden_ladder() {
    for preset in embedded().presets {
        let bubbles = &preset.bubbles;
        let name = &preset.name;
        assert!(
            bubbles.min_radius < bubbles.detail_min_radius
                && bubbles.detail_min_radius < bubbles.readable_min_radius
                && bubbles.readable_min_radius < bubbles.max_radius,
            "'{name}' has rungs out of order: {} {} {} {}",
            bubbles.min_radius,
            bubbles.detail_min_radius,
            bubbles.readable_min_radius,
            bubbles.max_radius
        );
        // One ladder, every preset, whatever its radius range. The
        // readability floor hangs two steps under the top — the rung
        // between them, `max/φ`, is where the halo switches on and is not
        // a stored field — and each rung below is the one above it over φ.
        for (label, expected, actual) in [
            (
                "readable",
                bubbles.max_radius * INV_PHI * INV_PHI,
                bubbles.readable_min_radius,
            ),
            (
                "detail",
                bubbles.readable_min_radius * INV_PHI,
                bubbles.detail_min_radius,
            ),
            (
                "min",
                bubbles.detail_min_radius * INV_PHI,
                bubbles.min_radius,
            ),
        ] {
            assert!(
                (actual - expected).abs() <= 0.001,
                "'{name}' {label} rung {actual} is not {expected}"
            );
        }
    }
}

#[test]
fn no_shipped_preset_smears_the_book_or_hollows_a_print() {
    for preset in embedded().presets {
        let bubbles = &preset.bubbles;
        let name = &preset.name;
        assert!(
            !bubbles.hollow_small_buys,
            "'{name}' still draws small buys as an open ring"
        );
        // One preset is allowed a trail, and it is the one named for the
        // marks: a slow tape where the question is which levels got eaten.
        if bubbles.trail_length > 0.0 {
            assert_eq!(
                name, "consumption focus",
                "'{name}' ships a trail; only the consumption preset may"
            );
        }
        // Nothing ships a near-black consumption colour: over this canvas
        // that mark is invisible, and over the heat map it is a hole.
        if let Some([r, g, b]) = bubbles.front_color {
            assert!(
                u16::from(r) + u16::from(g) + u16::from(b) > 180,
                "'{name}' paints its consumption mark almost black: {r},{g},{b}"
            );
        }
    }
}

/// Every crypto market opens on "Crypto default", a copy of the BTC spot
/// spheres the trader approved; the original stays so a saved look naming
/// it still resolves. The two differ by name alone.
#[test]
fn the_crypto_default_is_the_btc_spot_spheres_under_its_own_name() {
    let shipped = embedded();
    let mut spot = shipped
        .get("Binance BTC Spot spheres")
        .expect("the BTC spot preset stays")
        .clone();
    spot.name = "Crypto default".to_owned();
    assert_eq!(shipped.get("Crypto default"), Some(&spot));
}

#[test]
fn the_embedded_fallback_matches_the_tracked_presets_file() {
    // The panel reads and writes `config/bubbles.toml` at the repository
    // root; the embedded copy is what a user gets running from anywhere
    // else. They drifted apart once — the tracked file gained a preset the
    // binary never saw — so the sync is asserted, not assumed. Comments
    // may differ between the two files; meaning may not.
    let tracked = include_str!("../../../config/bubbles.toml");
    assert_eq!(
        parse(tracked).expect("tracked presets file"),
        parse(EMBEDDED_DEFAULT).expect("embedded presets"),
    );
}

#[test]
fn a_preset_round_trips_through_the_panel_state() {
    let mut config = HeatmapConfig {
        bubble_cluster_ms: 50,
        volume_dots: quantick_orderflow::VolumeDotStyle {
            tick_bubbles: None,
            enabled: true,
            full_quantity: 2_500.0,
            auto_full: false,
            ignore_opening_burst_in_scale: false,
        },
        bubbles: BubbleStyle {
            side_offset: 9.0,
            size_reference: BubbleSizeReference::VisibleMax,
            sell_color: Some([10, 20, 30]),
            ..BubbleStyle::default()
        },
        ..HeatmapConfig::default()
    };
    let preset = BubblePreset::capture("mine", &config);

    let mut other = HeatmapConfig::default();
    preset.apply_to(&mut other);
    assert_eq!(other.bubbles, config.bubbles);
    assert_eq!(other.bubble_cluster_ms, 50);
    assert_eq!(
        other.volume_dots, config.volume_dots,
        "the dots' look travels"
    );
    // Nothing outside the bubble panel moves — least of all the switch that
    // would start recording trades.
    assert_eq!(
        other.show_aggressions,
        HeatmapConfig::default().show_aggressions
    );
    assert_eq!(other.retention_ms, HeatmapConfig::default().retention_ms);
    assert_eq!(other.gamma, HeatmapConfig::default().gamma);

    // And a full round trip through the real write path — the one `save`
    // uses — preserves it byte-for-byte in meaning.
    let mut file = BubblePresetFile::default();
    file.upsert(preset.clone());
    file.active = "mine".to_owned();
    let text = render(&file).expect("render");
    assert_eq!(parse(&text).expect("reparse"), file);

    config.bubbles.side_offset = 0.0;
    assert_ne!(BubblePreset::capture("mine", &config), preset);
}

#[test]
fn tape_only_is_a_persisted_preset_mode_with_an_unchanged_default() {
    let mut configured = HeatmapConfig::default();
    assert!(!configured.live_lane.tape_only);
    configured.live_lane.tape_only = true;
    let preset = BubblePreset::capture("tape only", &configured);
    assert!(preset.live_lane.tape_only, "the chosen mode is captured");
    let mut file = BubblePresetFile::default();
    file.upsert(preset);
    let restored = parse(&render(&file).expect("serialize preset")).expect("read preset");
    let mut target = HeatmapConfig::default();
    restored.get("tape only").unwrap().apply_to(&mut target);
    assert!(target.live_lane.tape_only, "the mode survives application");
    embedded().get("default").unwrap().apply_to(&mut target);
    assert!(!target.live_lane.tape_only, "the default restores candles");
    assert!(
        !target.volume_dots.enabled,
        "the default keeps legacy bubbles"
    );
}

/// The mini index preset opens the native tape beside the tick candles:
/// the tape is built from execution time and price, and the candles keep
/// their side of the divider. No other preset touches either switch.
#[test]
fn the_mini_index_preset_opens_the_tape_without_changing_other_presets() {
    let presets = embedded();
    let mut config = HeatmapConfig::default();
    presets
        .get("mini index regions")
        .unwrap()
        .apply_to(&mut config);
    assert!(config.live_lane.native_tape);
    assert!(config.native_tape());
    assert!(!config.live_lane.tape_only, "the candles stay beside it");
    assert!(!config.tape_only());
    assert!(config.volume_dots.enabled);
    for preset in &presets.presets {
        if !matches!(
            preset.name.as_str(),
            "mini index regions"
                | "Crypto default"
                | "Binance BTC Spot spheres"
                | "Binance BTC perpetual spheres"
        ) {
            assert!(!preset.live_lane.tape_only, "{} keeps candles", preset.name);
            assert!(
                !preset.live_lane.native_tape,
                "{} keeps its own tape",
                preset.name
            );
        }
    }
    let mut target = HeatmapConfig::default();
    let mut file = BubblePresetFile::default();
    file.upsert(BubblePreset::capture("native", &config));
    let restored = parse(&render(&file).expect("serialize preset")).expect("read preset");
    restored.get("native").unwrap().apply_to(&mut target);
    assert!(
        target.native_tape() && !target.tape_only(),
        "the mode survives"
    );
    embedded().get("default").unwrap().apply_to(&mut target);
    assert!(
        !target.native_tape(),
        "the default restores the ordinary tape"
    );
}

/// A presets file written before volume dots had a scale of their own
/// loads unchanged, with the default full-size quantity.
#[test]
fn a_preset_without_the_dot_scale_loads_the_default() {
    let file = parse("active = \"old\"\n\n[[presets]]\nname = \"old\"\noverlap_merge = true\n")
        .expect("an old file");
    let preset = file.get("old").expect("the preset");
    assert_eq!(preset.volume_dot_full_quantity, 20_000.0);
    let mut config = HeatmapConfig::default();
    preset.apply_to(&mut config);
    assert!(config.volume_dots.enabled);
    assert_eq!(config.volume_dots.full_quantity, 20_000.0);
}

#[test]
fn opening_burst_scale_is_opt_in_and_roundtrips_with_the_chosen_look() {
    let old = parse(
        r#"active = "old"

[[presets]]
name = "old"
"#,
    )
    .expect("an older file remains readable");
    let mut config = HeatmapConfig::default();
    old.get("old").unwrap().apply_to(&mut config);
    assert!(!config.volume_dots.ignore_opening_burst_in_scale);
    for preset in &embedded().presets {
        assert!(
            !preset.volume_dot_ignore_opening_burst_in_scale,
            "{} remains unchanged until explicitly chosen",
            preset.name
        );
    }
    config.volume_dots.ignore_opening_burst_in_scale = true;
    let mut file = BubblePresetFile::default();
    file.upsert(BubblePreset::capture("opening scale", &config));
    let text = render(&file).unwrap();
    assert!(text.contains("volume_dot_ignore_opening_burst_in_scale = true"));
    let restored = parse(&text).unwrap();
    let mut target = HeatmapConfig::default();
    restored.get("opening scale").unwrap().apply_to(&mut target);
    assert!(target.volume_dots.ignore_opening_burst_in_scale);
    old.get("old").unwrap().apply_to(&mut target);
    assert!(
        !target.volume_dots.ignore_opening_burst_in_scale,
        "an older/default look restores its explicit default"
    );
}

/// A preset is a look. Now that the tape's visibility lives in the same
/// struct as its style, choosing one may not blank the tape — nor switch
/// its layers back on behind the trader.
#[test]
fn a_preset_carries_the_tapes_look_and_never_its_visibility() {
    let mut config = HeatmapConfig::default();
    config.live_lane.radius_scale = 2.0;
    config.live_lane.window = quantick_orderflow::LaneWindow::Fixed { ms: 120_000 };
    // Captured while the tape was off the canvas and cleared...
    config.live_lane.enabled = false;
    config.live_lane.show_depth = false;
    config.live_lane.show_aggressions = false;
    let preset = BubblePreset::capture("mine", &config);
    assert!(
        preset.live_lane.enabled,
        "a look records no switch, not even the tape's own"
    );
    assert!(preset.live_lane.show_depth && preset.live_lane.show_aggressions);

    // ...and applied over a tape that is drawing: the look lands, the
    // visibility does not move.
    let mut other = HeatmapConfig::default();
    preset.apply_to(&mut other);
    assert!(
        (other.live_lane.radius_scale - 2.0).abs() < 1e-6,
        "the look lands"
    );
    assert_eq!(
        other.live_lane.window,
        quantick_orderflow::LaneWindow::Fixed { ms: 120_000 }
    );
    assert!(
        other.live_lane.enabled,
        "choosing a look may not take the tape off the canvas"
    );
    assert!(
        other.live_lane.show_depth && other.live_lane.show_aggressions,
        "choosing a look may not blank the tape"
    );

    // A hand-edited preset file cannot switch a layer on either, nor put a
    // tape back that the trader took away.
    let mut cleared = HeatmapConfig::default();
    cleared.live_lane.enabled = false;
    cleared.live_lane.show_depth = false;
    preset.apply_to(&mut cleared);
    assert!(!cleared.live_lane.enabled);
    assert!(!cleared.live_lane.show_depth);
}

/// A preset file with the old fold in it keeps the share it saved and is
/// written back without it. The candles' side reads as its view; the tape's is a
/// marker alone, which the look spends once
/// (`crates/stores/tests/bubble_assets.rs`). A look may not take the tape away.
#[test]
fn a_presets_old_fold_reads_as_its_view_and_is_never_written() {
    use quantick_orderflow::LaneView;
    let read = |fold: &str| {
        let text = format!("width_share = 0.42\nfold = \"{fold}\"\n");
        toml::from_str::<LiveLaneStyle>(&text).expect("reads")
    };
    let (candles, tape) = (read("candles"), read("tape"));
    assert_eq!(candles.view(), LaneView::TapeOnly);
    assert_eq!(tape.view(), LaneView::Beside);
    assert!(tape.old_tape_fold.0, "the marker waits for the look");
    assert_eq!((candles.width_share, tape.width_share), (0.42, 0.42));

    let mut preset = BubblePreset::capture("old", &HeatmapConfig::default());
    preset.live_lane = candles;
    let mut pane = HeatmapConfig::default();
    preset.apply_to(&mut pane);
    assert_eq!(pane.live_lane.view(), LaneView::TapeOnly);
    assert!(!toml::to_string(&preset).unwrap().contains("fold ="));

    preset.live_lane = tape;
    assert!(!toml::to_string(&preset).unwrap().contains("fold ="));
    let mut pane = HeatmapConfig::default();
    preset.apply_to(&mut pane);
    assert_eq!(pane.live_lane.view(), LaneView::Beside, "apply_to may not");
    assert!(
        !pane.live_lane.old_tape_fold.0,
        "nor does it rest on a pane"
    );
}

/// A hand-edited `enabled = false` is no old fold: choosing the look leaves the
/// tape on the canvas, every time.
#[test]
fn a_hand_edited_tape_off_never_closes_the_tape() {
    let text = "[[presets]]\nname = \"off\"\n[presets.live_lane]\nenabled = false\n";
    let file = parse(text).expect("a hand-edited file");
    let mut pane = HeatmapConfig::default();
    file.get("off").unwrap().apply_to(&mut pane);
    assert!(pane.live_lane.enabled, "choosing a look may not close it");
}

#[test]
fn upsert_replaces_by_name_and_remove_clears_the_active_selection() {
    let mut file = BubblePresetFile::default();
    file.upsert(BubblePreset::capture("a", &HeatmapConfig::default()));
    file.upsert(BubblePreset::capture("b", &HeatmapConfig::default()));
    let mut louder = HeatmapConfig::default();
    louder.bubbles.max_radius = 40.0;
    file.upsert(BubblePreset::capture("a", &louder));
    file.active = "a".to_owned();

    assert_eq!(
        file.presets.len(),
        2,
        "same name replaces, never duplicates"
    );
    assert_eq!(file.get("a").unwrap().bubbles.max_radius, 40.0);
    assert!(file.remove("a"));
    assert!(!file.remove("a"));
    assert!(file.active.is_empty());
}

#[test]
fn sanitizing_drops_nameless_and_duplicate_entries_but_clamps_the_rest() {
    let text = r#"
            active = "ghost"

            [[presets]]
            name = "  "

            [[presets]]
            name = "loud"
            cluster_ms = 999999
            [presets.bubbles]
            max_radius = 5000.0

            [[presets]]
            name = "loud"
            [presets.bubbles]
            max_radius = 8.0
        "#;
    let file = parse(text).expect("parse");
    assert_eq!(file.presets.len(), 1);
    assert_eq!(file.presets[0].name, "loud");
    assert_eq!(
        file.presets[0].bubbles.max_radius,
        quantick_orderflow::MAX_BUBBLE_MAX_RADIUS
    );
    assert!(file.presets[0].cluster_ms <= quantick_orderflow::config::MAX_BUBBLE_CLUSTER_MS);
    assert!(
        file.active.is_empty(),
        "an active name that resolves to nothing is cleared"
    );
}

#[test]
fn a_save_writes_a_file_a_human_can_review() {
    // The file is tracked in git so a look that reads the tape well can be
    // reviewed and rolled back like code — which only holds if a save
    // produces a readable diff. TOML floats are f64, so an f32 written
    // straight through prints its binary expansion (0.78 becomes
    // 0.7799999713897705) and every save turns into noise.
    let mut file = BubblePresetFile::default();
    file.upsert(BubblePreset {
        name: "default".to_owned(),
        palette: quantick_orderflow::config::theme::PaletteChoice::Inherited,
        tick_bubbles: None,
        cluster_ms: DEFAULT_BUBBLE_CLUSTER_MS,
        dust_merge_ms: DEFAULT_BUBBLE_DUST_MERGE_MS,
        candle_summary: false,
        overlap_merge: false,
        volume_dot_full_quantity: quantick_orderflow::DEFAULT_VOLUME_DOT_FULL_QUANTITY,
        volume_dot_auto_full: true,
        volume_dot_ignore_opening_burst_in_scale: false,
        region_rows: 1,
        region_ms: DEFAULT_BUBBLE_REGION_MS,
        bubbles: BubbleStyle {
            front_color: Some([255, 246, 205]),
            ..BubbleStyle::default()
        },
        live_lane: LiveLaneStyle::default(),
    });
    file.active = "default".to_owned();

    let text = render(&file).expect("render");
    assert!(
        text.starts_with(PRESET_FILE_HEADER),
        "the explanatory header survives a save:\n{text}"
    );
    assert!(text.contains("opacity = 0.9"), "floats stay short:\n{text}");
    assert!(
        text.contains("front_length_scale = 0.618"),
        "floats stay short:\n{text}"
    );
    assert!(
        !text.contains("0.61803398"),
        "no binary expansions:\n{text}"
    );
    assert!(
        text.contains("front_color = [255, 246, 205]"),
        "colour triples stay on one line, as config/README.md documents:\n{text}"
    );
    assert_eq!(
        parse(&text).expect("reparse"),
        file,
        "and it still means exactly what it meant"
    );
}

#[test]
fn a_malformed_file_is_reported_rather_than_parsed() {
    let error = parse("presets = [").expect_err("malformed");
    assert!(!error.to_string().is_empty());
}
