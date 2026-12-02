//! The pane split stacked under the candles, moved here from the app's egui
//! carve, which only lays these heights out top to bottom.

use super::*;
use crate::indicator_views::COLLAPSED_PANE_HEIGHT_PX;

/// One pane as the window stacks it: where it starts, how tall it is, and
/// whether it shows only its name.
#[derive(Debug)]
struct Slot {
    top: f32,
    height: f32,
    collapsed: bool,
}

impl Slot {
    fn bottom(&self) -> f32 {
        self.top + self.height
    }
}

/// The app's carve over a band from `0` to `height`: the candles keep the
/// top, the panes stack under them, a pane at the strip height is collapsed.
fn split_panes(height: f32, sizing: &[PaneSizing]) -> (f32, Vec<Slot>) {
    let strip = COLLAPSED_PANE_HEIGHT_PX;
    let heights = pane_heights(height, sizing, strip);
    let total: f32 = heights.iter().sum();
    let chart = (height - total).max(0.0);
    let mut top = chart;
    let panes = heights
        .into_iter()
        .map(|height| {
            let slot = Slot {
                top,
                height,
                collapsed: height <= strip,
            };
            top += height;
            slot
        })
        .collect();
    (chart, panes)
}

fn auto(n: usize) -> Vec<PaneSizing> {
    vec![PaneSizing::Auto; n]
}

#[test]
fn pane_split_is_stacked_and_bounded() {
    let (shrunk, panes) = split_panes(1000.0, &auto(2));
    assert_eq!(shrunk, 600.0, "two panes take 2 x 20%");
    assert_eq!(panes.len(), 2);
    assert_eq!(panes[0].top, 600.0);
    assert_eq!(panes[1].top, 800.0);
    assert_eq!(panes[1].bottom(), 1000.0);
    assert!(panes.iter().all(|pane| !pane.collapsed), "there is room");

    let (unchanged, none) = split_panes(1000.0, &auto(0));
    assert_eq!(unchanged, 1000.0);
    assert!(none.is_empty());

    let (_, capped) = split_panes(1000.0, &auto(9));
    assert_eq!(capped.len(), MAX_PANES);
}

/// The headline of this change: a band too short for three readable panes
/// gives room to the ones it can and collapses the rest, instead of
/// handing all three a sliver. Room goes top-down, so the pane the user
/// added first is the last to lose its curve.
#[test]
fn a_short_band_collapses_the_panes_it_cannot_draw_legibly() {
    let (chart, panes) = split_panes(300.0, &auto(3));

    assert_eq!(panes.len(), 3, "every pane is still present");
    assert!(!panes[0].collapsed, "the first keeps its curve");
    assert!(
        panes[1].collapsed && panes[2].collapsed,
        "300 px cannot hold two readable panes and the candles' own floor"
    );
    for pane in &panes {
        assert!(
            pane.height >= COLLAPSED_PANE_HEIGHT_PX,
            "no pane is ever thinner than its own name"
        );
        assert!(
            pane.collapsed || pane.height >= MIN_PANE_HEIGHT_PX,
            "an expanded pane always clears the readable floor: {pane:?}"
        );
    }
    assert!(
        chart >= MIN_CHART_HEIGHT_PX,
        "and the candles keep their floor: {chart}"
    );
}

/// The floor holds all the way down. At the smallest window the app
/// allows, three panes are three labelled strips and the candles are still
/// candles — the state the old split turned into three unreadable bands.
#[test]
fn the_floors_hold_at_every_band_height() {
    for height in [0.0_f32, 60.0, 120.0, 200.0, 300.0, 560.0, 1000.0] {
        let (chart, panes) = split_panes(height, &auto(MAX_PANES));
        let total: f32 = panes.iter().map(|pane| pane.height).sum();
        assert!(
            (chart + total - height.max(0.0)).abs() < 0.01 || chart == 0.0,
            "height {height}: the band and the chart must tile the space"
        );
        for pane in &panes {
            assert!(
                pane.collapsed || pane.height >= MIN_PANE_HEIGHT_PX,
                "height {height}: an expanded pane below the floor: {pane:?}"
            );
        }
        assert!(
            panes
                .windows(2)
                .all(|pair| { (pair[0].bottom() - pair[1].top).abs() < 0.01 }),
            "height {height}: panes must not overlap or leave a seam"
        );
    }
}

/// A pane the user collapsed by hand stays collapsed however much room
/// appears — the automatic rule decides what *cannot* be shown, never what
/// the user decided not to show.
#[test]
fn a_hand_collapsed_pane_stays_collapsed_in_a_tall_band() {
    let (_, panes) = split_panes(1000.0, &[PaneSizing::Collapsed, PaneSizing::Auto]);
    assert!(panes[0].collapsed, "the user's choice survives the room");
    assert!(!panes[1].collapsed);
}

/// A dragged height is honoured, and still cannot go below the floor: the
/// divider stops rather than producing a pane nobody can read.
#[test]
fn a_dragged_height_is_honoured_but_never_below_the_floor() {
    let (_, tall) = split_panes(1000.0, &[PaneSizing::Manual(300.0)]);
    assert!((tall[0].height - 300.0).abs() < 0.01);

    let (_, squeezed) = split_panes(1000.0, &[PaneSizing::Manual(5.0)]);
    assert!(
        (squeezed[0].height - MIN_PANE_HEIGHT_PX).abs() < 0.01,
        "the drag stops at the floor: {:?}",
        squeezed[0]
    );
}
