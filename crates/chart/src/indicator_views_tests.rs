//! The collection's contract, exercised through the module's address: the
//! leaves are private, so these name `IndicatorViews` exactly as a consumer
//! does.

use super::*;
use crate::indicator_session::{IndicatorEvent, SlotId};
use quantick_indicators::{
    EvalError, IndicatorDescriptor, PlotId, PlotSpec, PlotStyle, PreviewFrame, Rgba8,
};

fn descriptor(overlay: bool, plots: usize) -> IndicatorDescriptor {
    IndicatorDescriptor {
        title: "test".to_owned(),
        short_title: None,
        overlay,
        plots: (0..plots)
            .map(|i| PlotSpec {
                id: PlotId::new(i),
                title: format!("p{i}"),
                style: PlotStyle::Line,
                base_color: Rgba8::opaque(255, 255, 255),
                width: 1.0,
                offset: 0,
                marker: None,
            })
            .collect(),
        inputs: Vec::new(),
        fills: Vec::new(),
    }
}

/// A `Rebuilt` carrying only the shape a test cares about: no paint, no
/// bound inputs, not stale, and the row count taken from the columns.
///
/// The row count is a field rather than a derivation in production
/// precisely because a paint-only indicator has no column to count — but
/// every test using this declares plots, so deriving it is exact for them.
fn rebuilt(
    slot: SlotId,
    descriptor: IndicatorDescriptor,
    columns: Vec<Vec<f64>>,
) -> IndicatorEvent {
    IndicatorEvent::Rebuilt {
        slot,
        descriptor,
        rows: columns.first().map_or(0, Vec::len),
        columns,
        bar_paint: Vec::new(),
        inputs: Vec::new(),
        stale: None,
    }
}

/// An `Appended` row that asks for no candle paint.
fn appended(slot: SlotId, row: Vec<f64>) -> IndicatorEvent {
    IndicatorEvent::Appended {
        slot,
        row,
        paint: None,
    }
}

#[test]
fn deltas_reconstruct_the_columns() {
    let mut views = IndicatorViews::new();
    let slot = views.allocate_slot("test.indicator");
    views.apply(rebuilt(
        slot,
        descriptor(true, 2),
        vec![vec![1.0], vec![10.0]],
    ));
    views.apply(appended(slot, vec![2.0, 20.0]));
    let view = &views.all()[0];
    assert_eq!(view.rows, 2);
    assert_eq!(view.columns[0], vec![1.0, 2.0]);
    assert_eq!(view.columns[1], vec![10.0, 20.0]);
}

#[test]
fn appended_row_invalidates_the_preview() {
    let mut views = IndicatorViews::new();
    let slot = views.allocate_slot("test.indicator");
    views.apply(rebuilt(slot, descriptor(true, 1), vec![vec![]]));
    views.apply(IndicatorEvent::Preview {
        slot,
        frame: Some(PreviewFrame::new(vec![5.0])),
    });
    assert!(views.all()[0].preview.is_some());
    views.apply(appended(slot, vec![1.0]));
    assert!(
        views.all()[0].preview.is_none(),
        "a frame describing the closed bar must not draw one slot further right"
    );
}

const RED: Rgba8 = Rgba8::opaque(255, 0, 0);
const BLUE: Rgba8 = Rgba8::opaque(0, 0, 255);

/// A paint-only indicator: no plots at all, which is exactly the shape
/// `force_bar.pine` has and the shape a row count derived from `columns`
/// would get wrong.
fn paint_only(views: &mut IndicatorViews, rows: usize) -> SlotId {
    let slot = views.allocate_slot("script.force_bar");
    views.apply(IndicatorEvent::Rebuilt {
        slot,
        descriptor: descriptor(true, 0),
        columns: Vec::new(),
        bar_paint: Vec::new(),
        rows,
        inputs: Vec::new(),
        stale: None,
    });
    slot
}

#[test]
fn a_late_first_paint_lands_on_the_bar_that_asked_for_it() {
    // The trap: an indicator with no plots and no paint yet has nothing
    // to count rows from, and a colour arriving at bar 7 would land on
    // bar 0 — the wrong candle, silently.
    let mut views = IndicatorViews::new();
    let slot = paint_only(&mut views, 7);
    views.apply(IndicatorEvent::Appended {
        slot,
        row: Vec::new(),
        paint: Some(RED),
    });

    assert_eq!(views.bar_paint(7), Some(RED), "the bar that asked");
    assert_eq!(views.bar_paint(0), None, "and no other");
    assert_eq!(views.all()[0].rows, 8);
}

/// Past a certain zoom the chart folds several bars into one candle. The
/// paint has to survive that fold, or the marks disappear at exactly the
/// zoom a trader reaches for to see the whole session.
#[test]
fn a_folded_slot_wears_the_newest_paint_it_contains() {
    let mut views = IndicatorViews::new();
    let slot = paint_only(&mut views, 0);
    for paint in [Some(RED), None, Some(BLUE), None] {
        views.apply(IndicatorEvent::Appended {
            slot,
            row: Vec::new(),
            paint,
        });
    }

    // A slot folding bars 0..4: RED at 0, BLUE at 2, and BLUE is newer.
    assert_eq!(views.slot_paint(0..4, false), Some(BLUE));
    // A slot folding only 0..2 never sees the blue one.
    assert_eq!(views.slot_paint(0..2, false), Some(RED));
    // One that folds only unpainted bars stays unpainted.
    assert_eq!(views.slot_paint(3..4, false), None);
}

#[test]
fn the_forming_bar_outranks_every_committed_bar_in_its_slot() {
    let mut views = IndicatorViews::new();
    let slot = paint_only(&mut views, 0);
    views.apply(IndicatorEvent::Appended {
        slot,
        row: Vec::new(),
        paint: Some(RED),
    });
    views.apply(IndicatorEvent::Preview {
        slot,
        frame: Some(PreviewFrame {
            candles: Vec::new(),
            paint: Some(BLUE),
            ..PreviewFrame::new(Vec::new())
        }),
    });

    assert_eq!(
        views.slot_paint(0..4, true),
        Some(BLUE),
        "the forming bar is the newest end of the fold"
    );
    assert_eq!(
        views.slot_paint(0..4, false),
        Some(RED),
        "a slot the forming bar does not belong to ignores it"
    );
}

#[test]
fn a_hidden_indicator_paints_nothing() {
    let mut views = IndicatorViews::new();
    let slot = paint_only(&mut views, 0);
    views.apply(IndicatorEvent::Appended {
        slot,
        row: Vec::new(),
        paint: Some(RED),
    });
    views.apply(IndicatorEvent::Preview {
        slot,
        frame: Some(PreviewFrame {
            candles: Vec::new(),
            paint: Some(RED),
            ..PreviewFrame::new(Vec::new())
        }),
    });
    assert_eq!(views.bar_paint(0), Some(RED));
    assert_eq!(views.forming_paint(), Some(RED));

    views.toggle_hidden(slot);
    assert_eq!(
        views.bar_paint(0),
        None,
        "the eye is the trader saying not now; colours left on the \
         candles would be unexplainable from the screen"
    );
    assert_eq!(views.forming_paint(), None);
    assert!(!views.paints_any());
}

#[test]
fn the_last_view_to_ask_paints_the_bar() {
    let mut views = IndicatorViews::new();
    let lower = paint_only(&mut views, 0);
    let upper = paint_only(&mut views, 0);
    views.apply(IndicatorEvent::Appended {
        slot: lower,
        row: Vec::new(),
        paint: Some(RED),
    });
    views.apply(IndicatorEvent::Appended {
        slot: upper,
        row: Vec::new(),
        paint: Some(BLUE),
    });
    assert_eq!(views.bar_paint(0), Some(BLUE));

    // Bar 1: only the lower one asks, so it shows through.
    views.apply(IndicatorEvent::Appended {
        slot: lower,
        row: Vec::new(),
        paint: Some(RED),
    });
    views.apply(IndicatorEvent::Appended {
        slot: upper,
        row: Vec::new(),
        paint: None,
    });
    assert_eq!(views.bar_paint(1), Some(RED));
}

#[test]
fn prepended_history_carries_the_paint_with_it() {
    let mut views = IndicatorViews::new();
    let slot = paint_only(&mut views, 0);
    views.apply(IndicatorEvent::Appended {
        slot,
        row: Vec::new(),
        paint: Some(RED),
    });
    assert_eq!(views.bar_paint(0), Some(RED));

    views.shift_rows(3);
    assert_eq!(
        views.bar_paint(3),
        Some(RED),
        "older bars arrived in front; the colour moved with its bar"
    );
    assert_eq!(views.bar_paint(0), None);
}

#[test]
fn an_ordinary_chart_never_looks_up_paint() {
    let mut views = IndicatorViews::new();
    let slot = views.allocate_slot("native.ema");
    views.apply(rebuilt(slot, descriptor(true, 1), vec![vec![1.0, 2.0]]));
    assert!(
        !views.paints_any(),
        "no indicator paints, so the renderer skips the channel entirely"
    );
    assert_eq!(views.bar_paint(0), None);
}

#[test]
fn events_for_removed_slots_are_dropped() {
    let mut views = IndicatorViews::new();
    let slot = views.allocate_slot("test.indicator");
    views.apply(rebuilt(slot, descriptor(true, 1), vec![vec![]]));
    views.remove(slot);
    views.apply(appended(slot, vec![1.0]));
    assert!(views.all().is_empty(), "the remove always wins the race");
}

/// A slot removed before its first build answered: the answer must not
/// resurrect it. The layout switch is the production path that races
/// this way — the add's `Rebuilt` was still on the channel.
#[test]
fn a_first_build_for_a_removed_slot_is_dropped_too() {
    let mut views = IndicatorViews::new();
    let slot = views.allocate_slot("test.indicator");
    views.remove(slot);
    views.apply(rebuilt(slot, descriptor(true, 1), vec![vec![]]));
    assert!(
        views.all().is_empty(),
        "no ghost view for a slot the remove took"
    );
}

#[test]
fn overlay_and_pane_filters_respect_state() {
    let mut views = IndicatorViews::new();
    for (overlay, hidden, errored) in [
        (true, false, false),  // drawn overlay
        (true, true, false),   // hidden overlay
        (false, false, false), // drawn pane
        (false, false, true),  // errored pane
    ] {
        let slot = views.allocate_slot("test.indicator");
        views.apply(rebuilt(slot, descriptor(overlay, 1), vec![vec![]]));
        if hidden {
            views.toggle_hidden(slot);
        }
        if errored {
            views.apply(IndicatorEvent::Error {
                slot,
                error: EvalError {
                    bar_index: 0,
                    message: "boom".to_owned(),
                },
            });
        }
    }
    assert_eq!(views.visible_overlays().count(), 1);
    assert_eq!(views.visible_panes().count(), 1);
}

/// A pane's scale belongs to the indicator, not to the slot's position on
/// screen: removing one and adding another must not hand the newcomer a
/// range someone set for a different series.
#[test]
fn a_removed_pane_takes_its_scale_with_it() {
    let mut views = IndicatorViews::new();
    let first = views.allocate_slot("test.indicator");
    views.apply(rebuilt(first, descriptor(false, 1), vec![vec![1.0]]));
    let view = views.view_mut(first).expect("the pane is there");
    view.last_auto = Some((0.0, 10.0));
    view.scale.zoom(0.5, (0.0, 10.0));
    assert!(!views.all()[0].scale.is_auto());

    views.remove(first);
    let second = views.allocate_slot("test.indicator");
    views.apply(rebuilt(second, descriptor(false, 1), vec![vec![1.0]]));
    let fresh = &views.all()[0];
    assert!(fresh.scale.is_auto(), "a new pane fits its own values");
    assert!(fresh.last_auto.is_none(), "and has not been drawn yet");
}

/// A resolved divider or disclosure gesture lands as the same sizing.
#[test]
fn a_resolved_sizing_maps_to_its_pane_sizing() {
    use quantick_chart_interaction::pane_axis::Sizing;
    for (sizing, expected) in [
        (Sizing::Auto, PaneSizing::Auto),
        (Sizing::Manual(150.0), PaneSizing::Manual(150.0)),
        (Sizing::Collapsed, PaneSizing::Collapsed),
    ] {
        assert_eq!(PaneSizing::from(sizing), expected, "{sizing:?}");
    }
}

/// The ask is floored for every sizing but a hand collapse, which asks for
/// exactly one labelled strip.
#[test]
fn a_pane_never_asks_for_less_than_the_readable_floor() {
    assert!((PaneSizing::Auto.desired(1000.0) - 1000.0 * PANE_HEIGHT_FRAC).abs() < 0.01);
    assert!((PaneSizing::Auto.desired(10.0) - MIN_PANE_HEIGHT_PX).abs() < 0.01);
    assert!((PaneSizing::Manual(300.0).desired(1000.0) - 300.0).abs() < 0.01);
    assert!((PaneSizing::Manual(5.0).desired(1000.0) - MIN_PANE_HEIGHT_PX).abs() < 0.01);
    assert!((PaneSizing::Collapsed.desired(1000.0) - COLLAPSED_PANE_HEIGHT_PX).abs() < 0.01);
}

#[test]
fn a_row_drift_is_reported_until_answered_and_again_after_it_settles() {
    let mut views = IndicatorViews::new();
    let slot = views.allocate_slot("test");
    views.apply(rebuilt(slot, descriptor(false, 1), vec![vec![1.0, 2.0]]));

    assert_eq!(views.row_drift(2), None, "in step");
    assert_eq!(views.row_drift(5), Some(2), "cut under another rule");
    assert_eq!(
        views.answer_row_drift(5),
        Some(2),
        "the caller owes a rebuild"
    );
    assert_eq!(views.answer_row_drift(5), None, "and owes only one");
    assert_eq!(views.row_drift(5), None, "one rebuild per disagreement");
    assert_eq!(views.row_drift(2), None, "settled");
    assert_eq!(
        views.row_drift(5),
        Some(2),
        "a new disagreement speaks again"
    );

    views.apply(IndicatorEvent::Error {
        slot,
        error: quantick_indicators::EvalError {
            bar_index: 0,
            message: "boom".to_owned(),
        },
    });
    assert_eq!(
        views.row_drift(5),
        None,
        "a failed script stops short honestly"
    );
}

#[test]
fn a_script_stuck_short_does_not_hide_a_later_drift_beside_it() {
    let mut views = IndicatorViews::new();
    let stuck = views.allocate_slot("stuck");
    views.apply(rebuilt(stuck, descriptor(false, 1), vec![vec![1.0]]));
    assert_eq!(views.answer_row_drift(3), Some(1));
    assert_eq!(views.row_drift(3), None, "the stuck script is answered");

    let other = views.allocate_slot("other");
    views.apply(rebuilt(other, descriptor(false, 1), vec![vec![1.0, 2.0]]));
    assert_eq!(views.row_drift(3), Some(2), "its neighbour still speaks");
}

/// The bundled VWAP painted on Light's paper takes the slate ink; on the
/// slate flow pane and on Dark it keeps its declared colour; the trader's
/// colour beats the ink; and the dialog lists the plot in the painted ink.
#[test]
fn a_view_paints_the_ink_of_the_surface_it_paints_on() {
    use quantick_appearance::{LIGHT, ResolvedTheme};
    let mut views = IndicatorViews::new();
    let slot = views.allocate_slot("script.vwap_cumulative");
    let mut vwap = descriptor(true, 1);
    vwap.title = "VWAP (cumulative)".to_owned();
    vwap.plots[0].title = "vwap".to_owned();
    vwap.plots[0].base_color = Rgba8::opaque(0x9C, 0x27, 0xB0);
    views.apply(rebuilt(slot, vwap, vec![vec![1.0]]));
    let color = |views: &IndicatorViews| views.all()[0].plot_style(0).unwrap().color;
    let purple = Rgba8::opaque(0x9C, 0x27, 0xB0);
    let slate = Rgba8::opaque(0x2B, 0x36, 0x40);
    assert_eq!(color(&views), purple, "unpainted: the declaration");
    let light = ResolvedTheme::parse(LIGHT).unwrap();
    views.paint_on(&light);
    assert_eq!(color(&views), slate);
    assert_eq!(views.all()[0].themed_plots()[0].base_color, slate);
    assert_eq!(views.all()[0].descriptor.plots[0].base_color, purple);
    views.paint_on(light.bookmap());
    assert_eq!(color(&views), purple);
    views.paint_on(ResolvedTheme::bundled_dark());
    assert_eq!(color(&views), purple);
    views.paint_on(&light);
    let over = crate::indicator_style::PlotOverride {
        color: Some(Rgba8::opaque(1, 2, 3)),
        ..Default::default()
    };
    views.view_mut(slot).unwrap().style.set(0, over);
    assert_eq!(color(&views), Rgba8::opaque(1, 2, 3));
}

/// A pane's ordinal is the key its drawings are filed under, so it is fixed
/// at birth: two of one kind are told apart in add order, removing one never
/// renumbers the survivor, a re-added one takes back the ordinal the removed
/// one left, and another kind counts its own.
#[test]
fn an_ordinal_is_the_lowest_one_no_live_view_of_the_kind_holds() {
    let mut views = IndicatorViews::new();
    let add = |views: &mut IndicatorViews, kind: &str| {
        let slot = views.allocate_slot(kind);
        views.apply(rebuilt(slot, descriptor(false, 1), vec![vec![0.0]]));
        slot
    };
    let ordinal = |views: &IndicatorViews, slot: SlotId| {
        let view = views.all().iter().find(|view| view.slot == slot);
        view.expect("live").ordinal
    };
    let first = add(&mut views, "native.cvd");
    let second = add(&mut views, "native.cvd");
    assert_eq!((ordinal(&views, first), ordinal(&views, second)), (0, 1));

    views.remove(first);
    assert_eq!(ordinal(&views, second), 1, "the survivor keeps its key");
    let readded = add(&mut views, "native.cvd");
    assert_eq!(ordinal(&views, readded), 0, "the re-added pane comes home");
    let other = add(&mut views, "script.zigzag.pine");
    assert_eq!(ordinal(&views, other), 0, "each kind counts its own");
}

#[test]
fn an_unloaded_script_takes_a_titled_error_slot_of_its_script_kind() {
    let mut views = IndicatorViews::new();
    let slot = views.show_unloaded_script("zigzag.pine", "zigzag".into(), "gone".into());
    let view = views.all().iter().find(|view| view.slot == slot);
    let view = view.expect("the failed add still takes its slot");
    assert_eq!(&*view.kind, "script.zigzag.pine");
    assert_eq!(view.descriptor.title, "zigzag");
    assert_eq!(
        view.error.as_ref().map(|error| error.message.as_str()),
        Some("gone")
    );
}

#[test]
fn a_fired_alert_queues_under_its_indicator_until_drained() {
    let mut views = IndicatorViews::new();
    let slot = views.allocate_slot("native.test");
    views.apply(rebuilt(slot, descriptor(true, 1), vec![vec![1.0]]));
    let fired = |slot| IndicatorEvent::AlertFired {
        slot,
        tag: 3,
        bar_close_ms: 7,
        title: "Bull flip".to_owned(),
        message: "up".to_owned(),
    };
    views.apply(fired(slot));
    views.apply(fired(SlotId(99)));
    let alarms: Vec<_> = views.drain_alarms().collect();
    assert_eq!(
        alarms,
        vec![quantick_indicators::ScriptAlarm {
            tag: 3,
            indicator: "test".to_owned(),
            bar_close_ms: 7,
            alert: quantick_indicators::FiredAlert {
                title: "Bull flip".to_owned(),
                message: "up".to_owned(),
            },
        }],
        "a slot the chart no longer shows raises nothing"
    );
    assert_eq!(views.drain_alarms().count(), 0, "drained once");
}
