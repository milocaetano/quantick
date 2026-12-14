//! A click activates whichever pane it lands in and only a split marks focus.
//! Which panes each layout and fold draws is the canvas model's
//! (`quantick_session::canvas_model`); these arrangements wire it.

use super::*;

/// One layout and collapse state, and the panes it leaves on screen.
struct Arrangement {
    name: &'static str,
    layout: CanvasLayout,
    flow_collapsed: bool,
    context_collapsed: bool,
    slots_collapsed: &'static [bool],
    drawn: &'static [PaneSide],
}

const FLOW: PaneSide = PaneSide::Flow;
const TOP: PaneSide = PaneSide::Time(0);
const BOTTOM: PaneSide = PaneSide::Time(1);

const ARRANGEMENTS: &[Arrangement] = &[
    Arrangement {
        name: "time+flow",
        layout: CanvasLayout::TimeAndFlow,
        flow_collapsed: false,
        context_collapsed: false,
        slots_collapsed: &[false],
        drawn: &[TOP, FLOW],
    },
    Arrangement {
        name: "time+flow, context put away",
        layout: CanvasLayout::TimeAndFlow,
        flow_collapsed: false,
        context_collapsed: true,
        slots_collapsed: &[false],
        drawn: &[FLOW],
    },
    Arrangement {
        name: "time+time+flow, flow put away",
        layout: CanvasLayout::TimeTimeAndFlow,
        flow_collapsed: true,
        context_collapsed: false,
        slots_collapsed: &[false, false],
        drawn: &[TOP, BOTTOM],
    },
    Arrangement {
        name: "time+time+flow, top chart collapsed",
        layout: CanvasLayout::TimeTimeAndFlow,
        flow_collapsed: false,
        context_collapsed: false,
        slots_collapsed: &[true, false],
        drawn: &[BOTTOM, FLOW],
    },
    Arrangement {
        name: "time+time+flow, flow and top chart put away",
        layout: CanvasLayout::TimeTimeAndFlow,
        flow_collapsed: true,
        context_collapsed: false,
        slots_collapsed: &[true, false],
        drawn: &[BOTTOM],
    },
    Arrangement {
        name: "flow",
        layout: CanvasLayout::Single,
        flow_collapsed: false,
        context_collapsed: false,
        slots_collapsed: &[],
        drawn: &[FLOW],
    },
];

fn arrange(h: &mut AppHarness, arrangement: &Arrangement) {
    let tab = h.state_mut().active_tab_mut();
    tab.canvas.fold(true, false);
    tab.canvas.fold(false, false);
    tab.set_layout(arrangement.layout);
    h.run_steps(2);
    let tab = h.state_mut().active_tab_mut();
    let shares = vec![
        1.0 / arrangement.slots_collapsed.len().max(1) as f32;
        arrangement.slots_collapsed.len()
    ];
    // The folds first, then the stack's, as a restored workspace has them:
    // opening the context opens a chart folded inside it.
    tab.canvas.fold(false, arrangement.context_collapsed);
    tab.canvas.fold(true, arrangement.flow_collapsed);
    tab.canvas
        .restore_context_heights(&shares, arrangement.slots_collapsed);
    h.run_steps(2);
}

fn chart_centre(app: &QuantickApp, side: PaneSide, name: &str) -> egui::Pos2 {
    app.active_tab()
        .pane(side)
        .frame
        .chart_area
        .unwrap_or_else(|| panic!("{name}: {side:?} is drawn and has a chart"))
        .egui()
        .center()
}

/// Focus frames (the active-widget border) around the centre of `side`'s
/// chart in the last frame.
fn frames_around(h: &AppHarness, side: PaneSide) -> usize {
    let border = crate::theme::get(&h.ctx).widget_active_border();
    let Some(chart) = h
        .state()
        .active_tab()
        .pane(side)
        .frame
        .chart_area
        .map(|c| c.egui())
    else {
        return 0;
    };
    (h.output().shapes)
        .iter()
        .filter(|clipped| match &clipped.shape {
            egui::Shape::Rect(shape) => {
                shape.stroke.color == border
                    && shape.stroke.width >= 2.0
                    && shape.rect.contains(chart.center())
            }
            _ => false,
        })
        .count()
}

#[test]
fn a_click_activates_every_drawn_pane_in_every_arrangement() {
    let (app, _commands) = app_with_history(40);
    let mut h = app_harness(app, TEST_WINDOW);
    for arrangement in ARRANGEMENTS {
        let name = arrangement.name;
        arrange(&mut h, arrangement);
        let drawn = arrangement.drawn;
        assert_eq!(
            h.state().active_tab().drawn_panes().count(),
            drawn.len(),
            "{name}: panes on screen"
        );
        // Each drawn pane, clicked from another one so the click must move
        // focus, and the frame must follow.
        for (index, &to) in drawn.iter().enumerate() {
            for side in [drawn[(index + 1) % drawn.len()], to] {
                let at = chart_centre(h.state(), side, name);
                click_at(&mut h, at);
                assert_eq!(
                    h.state().active_tab().focused_side(),
                    side,
                    "{name}: the click at {at:?} activates {side:?}"
                );
            }
            h.step();
            for &side in drawn {
                let framed = drawn.len() > 1 && side == to;
                assert_eq!(
                    frames_around(&h, side),
                    usize::from(framed),
                    "{name}: focus on {to:?}, the frame around {side:?}"
                );
            }
        }
    }
}
