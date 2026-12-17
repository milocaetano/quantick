//! Readback must describe the addressed surface, including inherited fields.
use super::*;
use crate::scratch::ScratchDir;
use quantick_chart::pane_style::ChartSurface;
use quantick_control_host::authority::spec_descriptor;
use quantick_stores::candle_settings::ChartSettingsTab;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn target() -> (StyleTarget, ChartSettingsTarget) {
    let target = StyleTarget {
        tab_id: 7,
        pane_id: 19,
    };
    (
        target,
        ChartSettingsTarget {
            tab_id: WireU64(7),
            pane_id: WireU64(19),
        },
    )
}
fn settings() -> CandleSettings {
    // These operations never save. An empty path has no preset document and
    // creates no temporary files, so no scratch directory is required.
    CandleSettings::open(PathBuf::new())
}
fn document(style: ChartStyle) -> Value {
    let document = style_wire::encode(&StyleFile::from(&style));
    quantick_control::canonical::validate_control_value(&document).unwrap();
    document
}

#[test]
fn effective_style_readback_resolves_stale_theme_values_for_time_and_bookmap_updates() {
    let descriptor = spec_descriptor::<
        quantick_control_wire::chart_settings::ChartSettingsInput,
        quantick_control_wire::chart_settings::ChartSettingsResult,
    >(&quantick_control_wire::chart_settings::CHART_SETTINGS);
    let bytes = serde_json::to_vec(&descriptor).unwrap().len();
    assert!(
        bytes <= quantick_control::limits::CONTROL_CAPABILITY_DESCRIPTOR_MAX_BYTES,
        "chart settings descriptor has {bytes} bytes"
    );
    quantick_control::canonical::validate_control_value(&descriptor.input_schema).unwrap();
    quantick_control::canonical::validate_control_value(&descriptor.output_schema).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let light =
        quantick_stores::appearance::load(&root.join("../appearance/themes/light.toml")).unwrap();
    for surface in [ChartSurface::Paper, ChartSurface::Flow] {
        let surface = StyleSurface::new(light.resolved(), surface);
        let (target, wire_target) = target();
        let mut session = ChartSettingsSession::default();
        let mut candles = settings();
        let current = surface.resolve(ChartStyle::default());
        apply(
            &mut session,
            &mut candles,
            ChartSettingsInput::Open {
                tab: ChartSettingsTab::Candles,
                target: Some(wire_target),
            },
            Some(target),
            Some(current),
            surface,
        )
        .unwrap();
        // The pane's stored seed holds stale values the theme-owned fields
        // never show; sending them back is an echo, and the surface resolves
        // them rather than keeping them.
        let mut seed = ChartStyle::default();
        seed.candles.bull_fill = [251, 1, 249];
        seed.candles.bear_outline = [2, 250, 3];
        seed.canvas.background = [248, 4, 247];
        let mut supplied = seed;
        supplied.candles.wick_width = 2.5;
        let expected = surface.resolve(supplied);
        assert_ne!(supplied.candles.bull_fill, expected.candles.bull_fill);
        let input = ChartSettingsInput::UpdateCandles {
            target: Some(wire_target),
            style: document(supplied),
        };
        assert_eq!(requested(&input), Some(target));
        let updated = apply(
            &mut session,
            &mut candles,
            input,
            Some(target),
            Some(seed),
            surface,
        )
        .unwrap();
        assert_eq!(updated.result.target, Some(wire_target));
        quantick_control::canonical::validate_control_value(
            &serde_json::to_value(&updated.result).unwrap(),
        )
        .unwrap();
        assert_eq!(updated.result.effective_style, Some(document(expected)));
        assert_eq!(updated.style, Some(expected));
        assert!(updated.result.changed);
        assert_eq!(session.editor.target, Some(target));
        let inspected = apply(
            &mut session,
            &mut candles,
            ChartSettingsInput::Inspect {
                target: Some(wire_target),
            },
            Some(target),
            updated.style,
            surface,
        )
        .unwrap();
        assert_eq!(inspected.result.target, updated.result.target);
        assert_eq!(
            inspected.result.effective_style,
            updated.result.effective_style
        );
        assert!(!inspected.result.changed);
        assert_eq!(
            inspected.result.effective_style.unwrap()["ownership"]["bull_fill"],
            json!("theme")
        );
    }
}

#[test]
fn effective_style_readback_resolves_dark_opening_look_on_light_surface_reset() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let dark =
        quantick_stores::appearance::load(&root.join("../appearance/themes/dark.toml")).unwrap();
    let light =
        quantick_stores::appearance::load(&root.join("../appearance/themes/light.toml")).unwrap();
    for surface in [ChartSurface::Paper, ChartSurface::Flow] {
        let (target, wire_target) = target();
        let dark_surface = StyleSurface::new(dark.resolved(), surface);
        let light_surface = StyleSurface::new(light.resolved(), surface);
        let mut session = ChartSettingsSession::default();
        let mut candles = settings();
        let opened = dark_surface.resolve(ChartStyle::default());
        apply(
            &mut session,
            &mut candles,
            ChartSettingsInput::Open {
                tab: ChartSettingsTab::Candles,
                target: Some(wire_target),
            },
            Some(target),
            Some(opened),
            dark_surface,
        )
        .unwrap();
        let edited = apply(
            &mut session,
            &mut candles,
            ChartSettingsInput::ApplyCandlePreset {
                name: "glass".into(),
                target: Some(wire_target),
            },
            Some(target),
            Some(opened),
            dark_surface,
        )
        .unwrap()
        .style
        .unwrap();
        let current = light_surface.resolve(edited);
        let other = StyleTarget {
            tab_id: target.tab_id,
            pane_id: target.pane_id + 1,
        };
        assert!(
            apply(
                &mut session,
                &mut candles,
                ChartSettingsInput::ResetCandles {
                    target: Some(ChartSettingsTarget {
                        tab_id: WireU64(other.tab_id),
                        pane_id: WireU64(other.pane_id)
                    })
                },
                Some(other),
                Some(current),
                light_surface
            )
            .is_err()
        );
        assert_eq!(session.editor.target, Some(target));
        let expected = light_surface.resolve(opened);
        let reset = apply(
            &mut session,
            &mut candles,
            ChartSettingsInput::ResetCandles {
                target: Some(wire_target),
            },
            Some(target),
            Some(current),
            light_surface,
        )
        .unwrap();
        assert_eq!(reset.result.target, Some(wire_target));
        assert_eq!(reset.result.effective_style, Some(document(expected)));
        assert_eq!(reset.style, Some(expected));
        assert_eq!(session.editor.target, Some(target));
        let inspected = apply(
            &mut session,
            &mut candles,
            ChartSettingsInput::Inspect {
                target: Some(wire_target),
            },
            Some(target),
            reset.style,
            light_surface,
        )
        .unwrap();
        assert_eq!(
            inspected.result.effective_style,
            reset.result.effective_style
        );
        assert_eq!(inspected.result.candle_preset, reset.result.candle_preset);
        assert!(!inspected.result.changed);
        let expected_theme = light.resolved().surface(surface);
        let mut expected_defaults = ChartStyle::default();
        expected_defaults.apply_theme(expected_theme);
        assert_eq!(expected.candles, expected_defaults.candles);
        assert_eq!(expected.canvas, expected_defaults.canvas);
    }
}

/// The candle contour's thickness is the outline width the same call edits,
/// drawn in whole device px: Light's default 1 px is two device px at the
/// trader's 1.5 scale (TradingView's thickness on that screen), and 0.5 px
/// is the thin single pixel. Both are reachable through `update_candles`.
#[test]
fn update_candles_reaches_both_the_default_and_the_thin_contour() {
    use quantick_chart::candle_pixels::{CandleRun, PixelBodies};
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let light =
        quantick_stores::appearance::load(&root.join("../appearance/themes/light.toml")).unwrap();
    let surface = StyleSurface::new(light.resolved(), ChartSurface::Paper);
    let contour = |style: &ChartStyle| {
        let run = CandleRun::for_frame(PixelBodies::Zoom, 10.0, 0.0, &style.candles, 1.5);
        (run.widths().border, run.widths().wick)
    };
    let current = surface.resolve(ChartStyle::default());
    assert_eq!(contour(&current), (2, 2), "Light's default at 1.5 px/pt");

    let (target, wire_target) = target();
    let mut session = ChartSettingsSession::default();
    let mut candles = settings();
    for (width, device_px) in [(0.5, 1), (1.0, 2)] {
        let mut supplied = current;
        supplied.candles.outline_width = width;
        // The trader's own value, not the theme's: what the settings
        // window's thickness slider records when it moves.
        let mut style = document(supplied);
        style["ownership"]["outline_width"] = json!("explicit");
        let updated = apply(
            &mut session,
            &mut candles,
            ChartSettingsInput::UpdateCandles {
                target: Some(wire_target),
                style,
            },
            Some(target),
            Some(current),
            surface,
        )
        .unwrap();
        let style = updated.style.expect("the call returns the applied style");
        assert_eq!(style.candles.outline_width, width);
        assert_eq!(contour(&style).0, device_px, "outline width {width}");
    }
}

/// A value that changes a theme-owned field would be dropped on resolve. The
/// call refuses it, naming the ownership marker that makes it the trader's,
/// for every theme-owned field; an echo of what the pane shows is no edit.
#[test]
fn update_candles_refuses_a_changed_theme_owned_value_and_names_the_marker() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let light =
        quantick_stores::appearance::load(&root.join("../appearance/themes/light.toml")).unwrap();
    let surface = StyleSurface::new(light.resolved(), ChartSurface::Paper);
    let current = surface.resolve(ChartStyle::default());
    let (target, wire_target) = target();
    type Edit = (&'static str, &'static str, fn(&mut ChartStyle));
    let edits: [Edit; 12] = [
        ("fill_opacity", "candles.fill_opacity", |s| {
            s.candles.fill_opacity = 0.123
        }),
        ("bull_fill", "candles.bull_fill", |s| {
            s.candles.bull_fill = [251, 1, 249]
        }),
        ("bear_fill", "candles.bear_fill", |s| {
            s.candles.bear_fill = [251, 1, 249]
        }),
        ("bull_outline", "candles.bull_outline", |s| {
            s.candles.bull_outline = [251, 1, 249]
        }),
        ("bear_outline", "candles.bear_outline", |s| {
            s.candles.bear_outline = [251, 1, 249]
        }),
        ("wick", "candles.wick", |s| s.candles.wick = [251, 1, 249]),
        ("background", "canvas.background", |s| {
            s.canvas.background = [251, 1, 249]
        }),
        ("grid", "canvas.grid", |s| s.canvas.grid = [251, 1, 249]),
        ("outline_width", "candles.outline_width", |s| {
            s.candles.outline_width = 3.0
        }),
        ("outline_opacity", "candles.outline_opacity", |s| {
            s.candles.outline_opacity = 0.123
        }),
        ("wick_opacity", "candles.wick_opacity", |s| {
            s.candles.wick_opacity = 0.123
        }),
        ("time_grid", "canvas.time_grid_enabled", |s| {
            s.canvas.time_grid_enabled = !s.canvas.time_grid_enabled
        }),
    ];
    let update = |style: ChartStyle| {
        apply(
            &mut ChartSettingsSession::default(),
            &mut settings(),
            ChartSettingsInput::UpdateCandles {
                target: Some(wire_target),
                style: document(style),
            },
            Some(target),
            Some(current),
            surface,
        )
    };
    for (marker, field, edit) in edits {
        let mut supplied = current;
        edit(&mut supplied);
        let Err(PresetError::Refused(message)) = update(supplied) else {
            panic!("{field}: a changed theme-owned value must be refused");
        };
        assert!(message.contains(field), "{message}");
        assert!(!message.contains("  "), "no double spaces: {message}");
        assert!(
            message.contains(&format!("ownership.{marker} to \"explicit\"")),
            "{message}"
        );
        // Claiming the field makes the same value the trader's, and it lands.
        let mut claimed = document(supplied);
        claimed["ownership"][marker] = json!("explicit");
        let applied = apply(
            &mut ChartSettingsSession::default(),
            &mut settings(),
            ChartSettingsInput::UpdateCandles {
                target: Some(wire_target),
                style: claimed,
            },
            Some(target),
            Some(current),
            surface,
        )
        .unwrap();
        assert!(applied.result.changed, "{field}");
    }
    assert!(
        update(current).is_ok(),
        "an echo of the shown style is no edit"
    );
}

/// The call journals what the owner answered and maps its refusals.
#[test]
fn the_call_journals_the_owners_answer_and_types_its_refusals() {
    use crate::test_support::{FakeAccess, FakeWindow};
    let (mut window, actor) = (FakeWindow::new(Vec::new()), FakeWindow::assistant());
    let mut access = FakeAccess::with_budget(0);
    let input = json!({"action": "close"});
    let refused = set(&mut window, &mut access, &actor, &input).unwrap_err();
    assert_eq!(refused.code.as_str(), codes::INVALID_REQUEST);
    window.chart_settings = Err(PresetError::NotWritten("disk full".to_owned()));
    let unwritten = set(&mut window, &mut access, &actor, &input).unwrap_err();
    assert_eq!(unwritten.code.as_str(), codes::CAPABILITY_UNAVAILABLE);
    assert!(unwritten.retryable);
    assert_eq!(
        unwritten.context.details,
        Some(json!({"reason": "presets_not_written"}))
    );
    assert!(access.events.is_empty());
    let result = ChartSettingsResult {
        open: false,
        tab: ChartSettingsTab::default(),
        target: None,
        effective_style: None,
        candle_preset: None,
        built_in_presets: Vec::new(),
        custom_presets: Vec::new(),
        changed: true,
    };
    window.chart_settings = Ok(result.clone());
    let answer = set(&mut window, &mut access, &actor, &input).unwrap();
    assert_eq!(answer, serde_json::to_value(&result).unwrap());
    assert_eq!(access.events[0].kind.as_str(), CHART_SETTINGS_EVENT_KIND);
    assert_eq!(access.events[0].payload, json!({"chart_settings": answer}));
    assert_eq!(window.settings_asked.len(), 3);
}

/// Input the schema refuses never reaches the owner, and journals nothing.
#[test]
fn malformed_input_is_refused_before_the_owner_is_asked() {
    use crate::test_support::{FakeAccess, FakeWindow};
    let (mut window, actor) = (FakeWindow::new(Vec::new()), FakeWindow::assistant());
    let mut access = FakeAccess::with_budget(0);
    for invalid in [
        json!({"action": "open"}),
        json!({"action": "open", "tab": "drawings"}),
    ] {
        let refused = set(&mut window, &mut access, &actor, &invalid).unwrap_err();
        assert_eq!(refused.code.as_str(), codes::INVALID_REQUEST, "{invalid}");
    }
    assert!(window.settings_asked.is_empty());
    assert!(access.events.is_empty());
}

/// One pane's look across a settings sitting, as the window's owner holds it.
struct Sitting<'a> {
    session: ChartSettingsSession,
    candles: CandleSettings,
    look: ChartStyle,
    surface: StyleSurface<'a>,
    /// Where the presets are kept; removed with the sitting.
    _presets: ScratchDir,
}

impl<'a> Sitting<'a> {
    /// A sitting over presets kept in a scratch `name` directory.
    fn new(name: &str, surface: StyleSurface<'a>) -> Self {
        let directory = ScratchDir::new(name);
        Self {
            session: ChartSettingsSession::default(),
            candles: CandleSettings::open(directory.join("candle_presets.toml")),
            look: surface.resolve(ChartStyle::default()),
            surface,
            _presets: directory,
        }
    }

    /// Apply `input` to the pane; a changed look becomes the pane's.
    fn call(&mut self, input: ChartSettingsInput) -> Result<ChartSettingsResult, PresetError> {
        let (target, _) = target();
        let applied = apply(
            &mut self.session,
            &mut self.candles,
            input,
            Some(target),
            Some(self.look),
            self.surface,
        )?;
        if let Some(style) = applied.style {
            self.look = style;
        }
        Ok(applied.result)
    }
}

/// The window's decisions by name over one sitting: a refusal changes
/// nothing; opening an open window is no change; a built-in keeps the canvas;
/// saving reports the new name once; a saved look brings its canvas back;
/// reset returns the opening look; delete and close report what they moved.
#[test]
fn a_sitting_refuses_applies_saves_resets_and_closes_by_name() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let light =
        quantick_stores::appearance::load(&root.join("../appearance/themes/light.toml")).unwrap();
    let surface = StyleSurface::new(light.resolved(), ChartSurface::Paper);
    let mut sitting = Sitting::new("by-name", surface);
    let (_, wire) = target();
    let target = Some(wire);
    let opening = sitting.look;
    let name = |name: &str| name.to_owned();
    for refused in [
        ChartSettingsInput::ApplyCandlePreset {
            target,
            name: name("nobody saved this"),
        },
        ChartSettingsInput::SaveCandlePreset {
            target,
            name: name("Glass"),
        },
        ChartSettingsInput::SaveCandlePreset {
            target,
            name: name("   "),
        },
        ChartSettingsInput::DeleteCandlePreset {
            name: name("classic"),
        },
        // No sitting yet: there is nothing to reset to.
        ChartSettingsInput::ResetCandles { target },
    ] {
        let error = sitting.call(refused.clone()).unwrap_err();
        assert!(matches!(error, PresetError::Refused(_)), "{refused:?}");
        assert_eq!(sitting.look, opening, "a refused call changes nothing");
        assert!(!sitting.session.open);
    }
    assert!(sitting.candles.custom_names().is_empty());

    let open = || ChartSettingsInput::Open {
        target,
        tab: ChartSettingsTab::Footprint,
    };
    let opened = sitting.call(open()).unwrap();
    assert!(opened.open && opened.changed);
    assert_eq!(opened.tab, ChartSettingsTab::Footprint);
    assert!(
        !sitting.call(open()).unwrap().changed,
        "opening an open window is harmless"
    );

    let glass = sitting
        .call(ChartSettingsInput::ApplyCandlePreset {
            target,
            name: name("glass"),
        })
        .unwrap();
    assert!(glass.changed);
    assert_eq!(glass.candle_preset.as_deref(), Some("Glass"));
    assert_eq!(
        sitting.look.canvas, opening.canvas,
        "a built-in keeps the canvas"
    );

    let mut edited = sitting.look;
    edited.candles.gap_px = 4.5;
    sitting
        .call(ChartSettingsInput::UpdateCandles {
            target,
            style: document(edited.snapshot()),
        })
        .unwrap();
    let night = sitting.look;
    let save = || ChartSettingsInput::SaveCandlePreset {
        target,
        name: name("night"),
    };
    let saved = sitting.call(save()).unwrap();
    assert_eq!(saved.custom_presets, ["night"]);
    assert_eq!(saved.candle_preset.as_deref(), Some("night"));
    assert!(saved.changed);
    assert!(
        !sitting.call(save()).unwrap().changed,
        "the same look under the same name"
    );

    for preset in ["Classic", "night"] {
        sitting
            .call(ChartSettingsInput::ApplyCandlePreset {
                target,
                name: name(preset),
            })
            .unwrap();
    }
    assert_eq!(
        sitting.look, night,
        "a saved look brings candles and canvas"
    );
    let reset = sitting
        .call(ChartSettingsInput::ResetCandles { target })
        .unwrap();
    assert!(reset.changed);
    assert_eq!(sitting.look, opening, "reset returns to the opening look");

    let deleted = sitting
        .call(ChartSettingsInput::DeleteCandlePreset {
            name: name("night"),
        })
        .unwrap();
    assert!(deleted.changed && deleted.custom_presets.is_empty());
    let closed = sitting.call(ChartSettingsInput::Close).unwrap();
    assert!(!closed.open && closed.changed);
}

/// A style call's address is refused for its tab before its pane, and only a
/// pane on the resolved tab passes.
#[test]
fn require_pane_refuses_an_unknown_tab_before_an_unknown_pane() {
    use crate::test_support::{FakeTab, FakeWindow};
    let window = FakeWindow::new(vec![FakeTab::new(3, "WIN"), FakeTab::new(8, "WDO")]);
    let held = |index: usize, pane: u64| (index, pane) == (1, 19);
    let rows = [
        ("pane on its tab", 8, 19, None),
        ("unknown tab", 5, 19, Some("no open tab has id 5")),
        (
            "pane not on its tab",
            3,
            19,
            Some("unknown pane on the requested tab"),
        ),
    ];
    for (row, tab, pane, refusal) in rows {
        let answer = require_pane(&window, tab, pane, held);
        match refusal {
            None => assert!(answer.is_ok(), "{row}"),
            Some(words) => {
                let error = answer.unwrap_err();
                assert_eq!(error.code.as_str(), codes::INVALID_REQUEST, "{row}");
                assert!(error.message.contains(words), "{row}: {}", error.message);
            }
        }
    }
}
