use super::*;
use quantick_appearance::Ground;
use quantick_drawings::PresetHost;
/// A bank with one saved preset, to test the recorder's refusal against
/// the real store's.
///
/// Its own file every call. The store persists on every write, so two
/// banks sharing a path would let the first call's save leak into the
/// second and turn a free name into a taken one.
/// `thread_dir` rather than a `ScratchFile`: the store outlives the
/// expression that built it and keeps saving to this path, so nothing
/// here could hold a value that removed the file at the right moment.
fn bank(tag: &str) -> quantick_drawings::presets::PresetStore {
    let path = crate::scratch::thread_dir("drawing-presets").join(format!("{tag}.toml"));
    let mut store = quantick_drawings::presets::PresetStore::load_from(path);
    store.save_custom_preset("fib", "taken", toml::Value::Integer(1), false);
    store
}

/// The one rule the recorder has to answer for itself, pinned against the
/// bank that would otherwise answer it. Two surfaces that disagree about
/// whether a name is free would let the inspector's "name already used?"
/// prompt appear when the save would have succeeded, or skip it when the
/// save is about to overwrite.
#[test]
fn recorder_refuses_a_taken_name_exactly_as_the_bank_does() {
    for (name, overwrite) in [
        ("taken", false),
        ("taken", true),
        ("free", false),
        ("free", true),
    ] {
        let mut real = bank(&format!("real-{name}-{overwrite}"));
        let real_answer = real.save_custom_preset("fib", name, toml::Value::Integer(2), overwrite);
        let read_only = bank(&format!("copy-{name}-{overwrite}"));
        let mut recorder = RecordingPresetHost::new(&read_only);
        let recorded = recorder.save_custom_preset("fib", name, toml::Value::Integer(2), overwrite);
        assert_eq!(
            recorded, real_answer,
            "the recorder and the bank disagreed about {name:?} with overwrite={overwrite}"
        );
        assert_eq!(
            recorder.into_writes().is_empty(),
            !real_answer,
            "a refused save must record nothing, and an accepted one exactly one write"
        );
        let _ = std::fs::remove_file(real.path());
        let _ = std::fs::remove_file(read_only.path());
    }
}

/// Every read is the bank's own answer, so a tool tab cannot see a
/// different world through the recorder than through the store.
#[test]
fn recorder_delegates_every_read_to_the_bank() {
    let store = bank("reads");
    let recorder = RecordingPresetHost::new(&store);
    assert_eq!(
        recorder.custom_preset_names("fib"),
        store.custom_preset_names("fib")
    );
    assert_eq!(
        recorder.load_custom_preset("fib", "taken"),
        store.load_custom_preset("fib", "taken")
    );
    assert_eq!(recorder.default_preset("fib"), store.default_preset("fib"));
    assert_eq!(
        recorder.default_style("fib", Ground::Light),
        store.default_style("fib", Ground::Light)
    );
    assert_eq!(
        recorder.default_config("fib", Ground::Light),
        store.default_config("fib", Ground::Light)
    );
    assert_eq!(
        recorder.has_default_config("fib", Ground::Light),
        store.has_default_config("fib", Ground::Light)
    );
    let _ = std::fs::remove_file(store.path());
}

/// A frame that deletes a preset and saves under the freed name must not
/// be told the name is taken. The bank is not written until the host
/// replays the list, so a recorder that consulted it alone would raise the
/// "Overwrite?" prompt for a name its own pending delete is about to free.
#[test]
fn a_read_sees_the_writes_the_same_frame_already_made() {
    let store = bank("same-frame");
    let mut recorder = RecordingPresetHost::new(&store);
    assert!(
        !recorder.save_custom_preset("fib", "taken", toml::Value::Integer(2), false),
        "the name is taken and overwrite was not asked for"
    );
    recorder.delete_custom_preset("fib", "taken");
    assert!(
        recorder.save_custom_preset("fib", "taken", toml::Value::Integer(2), false),
        "the delete this frame recorded freed the name"
    );
    let _ = std::fs::remove_file(store.path());
}

/// And the list the trader picks from is the list the frame's own writes
/// leave behind — a combo box that still offers a preset deleted a moment
/// ago is offering something that will not load.
#[test]
fn the_name_list_follows_the_frame_s_own_writes() {
    let store = bank("name-list");
    let mut recorder = RecordingPresetHost::new(&store);
    assert_eq!(
        recorder.custom_preset_names("fib"),
        vec!["taken".to_owned()]
    );
    recorder.save_custom_preset("fib", "another", toml::Value::Integer(3), false);
    assert_eq!(
        recorder.custom_preset_names("fib"),
        vec!["another".to_owned(), "taken".to_owned()],
        "a saved name joins the list, in the order the bank would give it back"
    );
    assert_eq!(
        recorder.load_custom_preset("fib", "another"),
        Some(toml::Value::Integer(3)),
        "and it loads what was saved rather than nothing"
    );
    recorder.delete_custom_preset("fib", "taken");
    assert_eq!(
        recorder.custom_preset_names("fib"),
        vec!["another".to_owned()]
    );
    assert_eq!(recorder.load_custom_preset("fib", "taken"), None);
    let _ = std::fs::remove_file(store.path());
}

/// The fold keeps a flag set and takes the first valued ask, which is the
/// half of a merge a newly added field is most likely to get wrong.
#[test]
fn the_fold_keeps_flags_and_the_first_value() {
    let mut first = DrawingChromeAsk {
        show_all: true,
        manager_delete: Some(3),
        presets: vec![PresetWrite::Delete {
            tool_id: "fib".into(),
            name: "a".into(),
        }],
        ..DrawingChromeAsk::default()
    };
    first.merge(DrawingChromeAsk {
        unlock_all: true,
        manager_delete: Some(7),
        presets: vec![PresetWrite::Delete {
            tool_id: "fib".into(),
            name: "b".into(),
        }],
        ..DrawingChromeAsk::default()
    });
    assert!(first.show_all, "a set flag survives the fold");
    assert!(first.unlock_all, "and the other side's flag arrives");
    assert_eq!(
        first.manager_delete,
        Some(3),
        "the first valued ask wins; the later one is dropped"
    );
    assert_eq!(
        first.presets.len(),
        2,
        "preset writes are a sequence, not an answer to one question: both land, in order"
    );
}

/// A placed Fib retracement, opened as a fresh pane would open one.
fn fib() -> Drawing {
    use quantick_drawings::{ChartPoint, DrawingBand, DrawingIntent, Drawings, Placement};
    let tool = quantick_drawings::DrawingTool::by_id("fib-retracement").unwrap();
    let bank = quantick_drawings::NullPresetHost;
    let opening =
        quantick_drawings::PresetContext::new(&bank, Default::default()).new_drawing(tool);
    let mut drawings = Drawings::default();
    quantick_drawings::update(
        &mut drawings,
        DrawingIntent::Place(Placement {
            tool,
            points: vec![
                ChartPoint::at_time(1.0, 100.0, None),
                ChartPoint::at_time(9.0, 95.0, None),
            ],
            band: DrawingBand::Price,
            opening,
            author: None,
            name: None,
            text: None,
        }),
    );
    drawings.items()[0].clone()
}

/// Each tab's row exactly as it painted before the row moved here: caption,
/// layout, button size, labels, hints and the ground every press speaks for.
#[test]
fn each_tab_keeps_its_own_defaults_row() {
    const FIB_SAVE: &str = "New objects of this tool open with these levels, colours and labels";
    const FIB_RESET: &str = "New objects on charts of this ground go back to the built-in \
                             levels and colours; saved presets and the default preset are kept";
    let tool = fib().tool;
    for ground in [Ground::Light, Ground::Dark] {
        for has_saved in [false, true] {
            let style = defaults_row(tool, ground, has_saved, RowKind::Style);
            let fib = defaults_row(tool, ground, has_saved, RowKind::FibLevels);
            let row = format!("{ground:?} has_saved={has_saved}");
            assert_eq!(
                (style.caption, style.inline_caption),
                ("Default for new drawings", false),
                "{row}"
            );
            assert_eq!(
                (fib.caption, fib.inline_caption),
                ("New objects", true),
                "{row}"
            );
            let mut want_style = vec![
                ("Save as default", SavedDefault::OneTool(ground)),
                ("Colour on all tools", SavedDefault::EveryTool(ground)),
            ];
            let mut want_fib = vec![("Save as default", FIB_SAVE, SavedDefault::OneTool(ground))];
            if has_saved {
                want_style.push(("Reset to factory", SavedDefault::Forgotten(ground)));
                want_fib.push((
                    "Reset to factory",
                    FIB_RESET,
                    SavedDefault::Forgotten(ground),
                ));
            }
            let got: Vec<_> = style.buttons.iter().map(|b| (b.label, b.saved)).collect();
            assert_eq!(got, want_style, "{row}: Style labels");
            for button in &style.buttons {
                assert!(!button.small, "{row}: Style paints full-size buttons");
                assert_eq!(button.hint, button.saved.hint("fib retracement"), "{row}");
            }
            let got: Vec<_> = fib
                .buttons
                .iter()
                .map(|b| (b.label, b.hint.as_str(), b.saved))
                .collect();
            assert_eq!(got, want_fib, "{row}: Fib labels and hints");
            assert!(
                fib.buttons.iter().all(|b| b.small),
                "{row}: Fib paints small buttons"
            );
        }
    }
}

/// A press writes its preset through the pane's context; only the Style row
/// answers a notice, so the Fib tab still shows none.
#[test]
fn a_press_writes_its_preset_and_only_the_style_row_raises_a_notice() {
    let drawing = fib();
    let tool_id = drawing.tool.id();
    for kind in [RowKind::Style, RowKind::FibLevels] {
        for button in defaults_row(drawing.tool, Ground::Light, true, kind).buttons {
            let bank = quantick_drawings::NullPresetHost;
            let mut recorder = RecordingPresetHost::new(&bank);
            let mut presets =
                quantick_drawings::PresetContext::new(&mut recorder, Default::default());
            let ground = presets.ground();
            let notice = button.apply(&drawing, &mut presets);
            let row = format!("{kind:?} {}", button.label);
            let want_notice = (kind == RowKind::Style).then_some(button.saved);
            assert_eq!(notice, want_notice, "{row}: notice");
            let style_write = |tool_id: &str, style| PresetWrite::SetDefaultStyle {
                tool_id: tool_id.into(),
                ground,
                style,
            };
            let config_write = |value| PresetWrite::SetDefaultConfig {
                tool_id: tool_id.into(),
                ground,
                value,
            };
            let want = match button.saved {
                SavedDefault::OneTool(_) => vec![
                    style_write(tool_id, Some(drawing.style)),
                    config_write(drawing.payload.export_preset()),
                ],
                SavedDefault::EveryTool(_) => quantick_drawings::DRAWING_TOOLS
                    .iter()
                    .map(|tool| style_write(tool.id(), Some(drawing.style)))
                    .collect(),
                SavedDefault::Forgotten(_) => {
                    vec![style_write(tool_id, None), config_write(None)]
                }
            };
            assert_eq!(recorder.into_writes(), want, "{row}: writes");
        }
    }
}

/// The armed pencil's bar restyles its preset through the ask, once per
/// gesture: a slider dragged over several frames shows each look and asks
/// nothing until it settles, then asks one write; replayed onto the bank, the
/// next stroke opens with the last look. A look left alone asks nothing.
#[test]
fn the_pencil_bar_restyle_reaches_the_next_stroke_once_per_gesture() {
    use quantick_appearance::{ChartSurface, PaneCanvas};
    use quantick_drawings::{DrawingTool, PresetContext};
    let path = crate::scratch::thread_dir("pencil-preset").join("bank.toml");
    let _ = std::fs::remove_file(&path);
    let mut bank = quantick_drawings::presets::PresetStore::load_from(&path);
    let canvas: PaneCanvas = ChartSurface::Paper.into();
    let brush = DrawingTool::by_id("brush").unwrap();
    let before = PresetContext::new(&bank, canvas).new_drawing(brush).style;
    let mut bar = super::bar_state::BarState::default();
    let wider = |by: f32| quantick_drawings::DrawingStyle {
        width_px: before.width_px + by,
        ..before
    };
    let mut writes = 0;
    for (after, settled) in [
        (before, true),
        (wider(1.0), false),
        (wider(2.0), false),
        (wider(2.0), true),
        (wider(2.0), true),
    ] {
        let mut ask = DrawingChromeAsk::default();
        let presets = PresetContext::new(&bank as &dyn PresetHost, canvas);
        ask_pencil_style(&mut ask, &mut bar, presets, brush, after, settled);
        if !settled {
            assert_eq!(bar.pencil_style(before), after, "the bar shows the drag");
            assert!(ask.presets.is_empty(), "nothing written mid-drag");
        }
        // The host replays the ask onto the bank before the next frame.
        for write in ask.presets {
            write.apply_to(&mut bank);
            writes += 1;
        }
    }
    assert_eq!(writes, 1, "one write for the whole drag");
    assert_eq!(
        PresetContext::new(&bank, canvas).new_drawing(brush).style,
        wider(2.0)
    );
    let _ = std::fs::remove_file(&path);
}

/// An edit still held when the pencil's bar closes — a chart press hides it
/// that frame, or the pencil goes down — is asked once by the flush, and the
/// next stroke opens with it. One made over a preset that changed underneath
/// is dropped.
#[test]
fn a_held_pencil_edit_reaches_the_next_stroke_when_the_bar_closes() {
    use crate::drawing_chrome::bar_pencil::PencilStep;
    use crate::drawing_chrome::bar_state::BarState;
    use quantick_appearance::{ChartSurface, PaneCanvas};
    use quantick_drawings::arming::Tool;
    use quantick_drawings::presets::PresetStore;
    use quantick_drawings::{DrawingStyle, DrawingTool, PresetContext};
    let canvas: PaneCanvas = ChartSurface::Paper.into();
    let brush = DrawingTool::by_id("brush").unwrap();
    let style = |bank: &PresetStore| PresetContext::new(bank, canvas).new_drawing(brush).style;
    let armed = PencilStep {
        armed: Tool::Drawing(brush),
        pane: 10,
        selection_bar: false,
        chart_press: None,
        right_click: None,
    };
    let press = PencilStep {
        chart_press: Some(1.0),
        ..armed
    };
    let down = PencilStep {
        armed: Tool::Pointer,
        ..armed
    };
    for (row, closing, moved_underneath) in [
        ("chart press", press, false),
        ("disarm", down, false),
        ("preset moved", press, true),
    ] {
        let path = crate::scratch::thread_dir("pencil-flush").join(format!("{row}.toml"));
        let _ = std::fs::remove_file(&path);
        let mut bank = PresetStore::load_from(&path);
        let before = style(&bank);
        let edited = DrawingStyle {
            width_px: before.width_px + 2.0,
            ..before
        };
        let mut bar = BarState::default();
        assert!(bar.step_pencil(armed), "{row}: arming opens the bar");
        let mut ask = DrawingChromeAsk::default();
        let presets = PresetContext::new(&bank as &dyn PresetHost, canvas);
        ask_pencil_style(&mut ask, &mut bar, presets, brush, edited, false);
        assert!(
            ask.presets.is_empty(),
            "{row}: held while a field is focused"
        );
        let moved = DrawingStyle {
            width_px: before.width_px + 5.0,
            ..before
        };
        if moved_underneath {
            let mut other = DrawingChromeAsk::default();
            let presets = PresetContext::new(&bank as &dyn PresetHost, canvas);
            ask_pencil_style(
                &mut other,
                &mut BarState::default(),
                presets,
                brush,
                moved,
                true,
            );
            other
                .presets
                .into_iter()
                .for_each(|write| write.apply_to(&mut bank));
        }
        let mut writes = 0;
        for frame in 0..2 {
            assert!(!bar.step_pencil(closing), "{row}: frame {frame} closed");
            let mut ask = DrawingChromeAsk::default();
            let presets = PresetContext::new(&bank as &dyn PresetHost, canvas);
            ask_pencil_flush(&mut ask, &mut bar, presets);
            for write in ask.presets {
                write.apply_to(&mut bank);
                writes += 1;
            }
        }
        let (want_writes, want) = if moved_underneath {
            (0, moved)
        } else {
            (1, edited)
        };
        assert_eq!(writes, want_writes, "{row}: writes");
        assert_eq!(style(&bank), want, "{row}: the next stroke's look");
        let _ = std::fs::remove_file(&path);
    }
}
