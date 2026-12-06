use super::*;
use crate::indicator_session::IndicatorEvent;
use quantick_indicators::{
    Indicator, PreviewFrame,
    native::{Ema, Volume},
};

fn fixture() -> IndicatorViews {
    let mut views = IndicatorViews::new();
    let slot = views.allocate_slot("native.volume");
    views.apply(IndicatorEvent::Rebuilt {
        slot,
        descriptor: Volume::default().descriptor().clone(),
        columns: vec![
            vec![10.0, f64::NAN, 20.0, 20.0],
            vec![f64::NAN, 20.0, f64::NAN, f64::NAN],
            vec![f64::NAN; 4],
        ],
        rows: 4,
        bar_paint: Vec::new(),
        inputs: Vec::new(),
        stale: None,
    });
    views
}

fn hit(view: &IndicatorView, pick: &ColumnPick) -> bool {
    let scale = view
        .bottom_scale(
            pick.visible.start,
            pick.visible.end,
            pick.partial_slot,
            0.0,
            400.0,
        )
        .unwrap();
    (0..2).any(|index| {
        view.column_hit(index, pick, |row| row as f32 * 20.0, |v| scale.y(v)) == Some(true)
    })
}

#[test]
fn alternating_column_bodies_hit_but_invisible_connections_miss() {
    let views = fixture();
    let view = &views.all()[0];
    let mut pick = ColumnPick {
        visible: 0..4,
        partial_slot: None,
        candle_width: 10.0,
        pointer: (0.0, 375.0),
    };
    assert!(hit(view, &pick));
    pick.pointer = (20.0, 350.0);
    assert!(hit(view, &pick));
    pick.pointer = (50.0, 300.0);
    assert!(
        !hit(view, &pick),
        "no top-to-top segment between same-color bars"
    );
    pick.pointer = (44.0, 350.0);
    assert!(hit(view, &pick), "painted 0.8 candle-width boundary");
    pick.pointer.0 += 0.01;
    assert!(!hit(view, &pick));
    pick.visible = 3..4;
    pick.pointer = (40.0, 350.0);
    assert!(!hit(view, &pick), "offscreen cells cannot be picked");
}

#[test]
fn preview_requires_alignment_visibility_and_visible_plot() {
    let mut views = fixture();
    let view = &mut views.views[0];
    view.preview = Some(PreviewFrame::new(vec![40.0, f64::NAN, f64::NAN]));
    let mut pick = ColumnPick {
        visible: 0..5,
        partial_slot: Some(4),
        candle_width: 10.0,
        pointer: (80.0, 350.0),
    };
    assert!(hit(view, &pick));
    pick.partial_slot = Some(5);
    assert!(!hit(view, &pick), "worker lag must not invent a column");
    pick.partial_slot = Some(4);
    pick.visible = 0..4;
    assert!(!hit(view, &pick));
    pick.visible = 0..5;
    view.style.set(
        0,
        crate::indicator_style::PlotOverride {
            visible: Some(false),
            ..Default::default()
        },
    );
    assert!(!hit(view, &pick));
    view.hidden = true;
    pick.pointer = (20.0, 350.0);
    assert!(!hit(view, &pick));
    assert_eq!(
        view.column_hit(2, &pick, |_| 0.0, |_| 0.0),
        None,
        "SMA keeps its line picker"
    );
}

/// One EMA overlay per line, each plotting `values` one row a bar.
fn overlays(lines: &[&[f64]]) -> IndicatorViews {
    let mut views = IndicatorViews::new();
    for values in lines {
        let slot = views.allocate_slot("native.ema");
        views.apply(IndicatorEvent::Rebuilt {
            slot,
            descriptor: Ema::default().descriptor().clone(),
            columns: vec![values.to_vec()],
            rows: values.len(),
            bar_paint: Vec::new(),
            inputs: Vec::new(),
            stale: None,
        });
    }
    assert_eq!(
        views.visible_overlays().count(),
        lines.len(),
        "EMA is an overlay"
    );
    views
}

/// A price axis 400 px tall over 0 … 100, bars 20 px apart.
fn price_y(value: f64) -> f32 {
    400.0 - value as f32 * 4.0
}

fn row_x(row: usize) -> f32 {
    row as f32 * 20.0
}

/// The overlay a double click at `pointer` would open, over `rows` bars.
fn line_pick(views: &IndicatorViews, rows: usize, pointer: (f32, f32)) -> Option<SlotId> {
    let pick = ColumnPick {
        visible: 0..rows,
        partial_slot: None,
        candle_width: 10.0,
        pointer,
    };
    views.overlay_plot_at(&pick, row_x, price_y, (0.0, 400.0))
}

/// Landing on the curve names *that* overlay; landing in open chart names
/// nothing, or the double click that snaps back to the live edge quietly
/// stops working. A plot switched off in the Style tab is not drawn, so it
/// cannot be picked where it used to be.
#[test]
fn an_overlays_line_picks_that_overlay_and_nothing_else() {
    let mut views = overlays(&[&[50.0; 6]]);
    let slot = views.all()[0].slot;
    let on_the_line = (row_x(0), price_y(50.0));
    assert_eq!(line_pick(&views, 6, on_the_line), Some(slot));
    assert_eq!(
        line_pick(
            &views,
            6,
            (on_the_line.0, on_the_line.1 + PLOT_PICK_TOLERANCE_PX)
        ),
        Some(slot),
        "the tolerance is inclusive"
    );
    assert_eq!(
        line_pick(
            &views,
            6,
            (on_the_line.0, on_the_line.1 + PLOT_PICK_TOLERANCE_PX + 0.01)
        ),
        None,
        "open chart still means the viewport, not the indicator"
    );

    views.view_mut(slot).expect("the view").style.set(
        0,
        crate::indicator_style::PlotOverride {
            visible: Some(false),
            ..Default::default()
        },
    );
    assert_eq!(
        line_pick(&views, 6, on_the_line),
        None,
        "a line nobody is drawing cannot be grabbed"
    );
}

/// A hidden indicator is not on the chart, and a gap in a series is a gap
/// in what can be grabbed — the NaN break the renderer honours.
#[test]
fn the_pick_honours_hidden_indicators_and_nan_gaps() {
    let mut views = overlays(&[&[50.0, f64::NAN, 50.0, 50.0]]);
    let slot = views.all()[0].slot;
    let midway = |row: usize| (row_x(row) + row_x(row + 1)) / 2.0;
    assert_eq!(
        line_pick(&views, 4, (midway(0), price_y(50.0))),
        None,
        "a gap in the data is a gap in what can be picked"
    );
    let joined = (midway(2), price_y(50.0));
    assert_eq!(line_pick(&views, 4, joined), Some(slot));
    assert_eq!(
        line_pick(&views, 2, joined),
        None,
        "a segment past the visible bars is not on screen"
    );

    views.toggle_hidden(slot);
    assert_eq!(
        line_pick(&views, 4, joined),
        None,
        "the legend's eye takes the line off the chart, pick included"
    );
}

/// A window scrolled past an overlay's last row picks nothing on that overlay
/// and does not stop a longer overlay from being picked.
#[test]
fn a_window_past_an_overlays_rows_picks_nothing_on_it() {
    let views = overlays(&[&[50.0; 4], &[20.0; 10]]);
    let long = views.all()[1].slot;
    let pick = |pointer| ColumnPick {
        visible: 6..10,
        partial_slot: None,
        candle_width: 10.0,
        pointer,
    };
    let past_the_short = (row_x(7), price_y(50.0));
    assert_eq!(
        views.overlay_plot_at(&pick(past_the_short), row_x, price_y, (0.0, 400.0)),
        None
    );
    let on_the_long = (row_x(7), price_y(20.0));
    assert_eq!(
        views.overlay_plot_at(&pick(on_the_long), row_x, price_y, (0.0, 400.0)),
        Some(long)
    );
}

/// Two overlays inside one tolerance: the nearer line wins, measured to the
/// segment the renderer joins rather than to the bars at its ends.
#[test]
fn the_nearest_segment_wins_between_two_overlays() {
    let views = overlays(&[&[50.0, 50.0], &[48.0, 52.0]]);
    let (flat, rising) = (views.all()[0].slot, views.all()[1].slot);
    let mid = (row_x(0) + row_x(1)) / 2.0;
    // 1 px over the flat line and 0.78 px off the rising one, whose bars
    // are both more than the tolerance away.
    assert_eq!(
        line_pick(&views, 2, (mid, price_y(50.0) - 1.0)),
        Some(rising)
    );
    assert_eq!(
        line_pick(&views, 2, (row_x(0), price_y(50.0) + 1.0)),
        Some(flat)
    );
}
