use crate::event_test_support::key_press;
use crate::event_test_support::pointer_button;
use crate::paint_test_support::painted_text_center;
use crate::panel_test_support::TestPass as _;
use std::time::Instant;

use eframe::egui;

use super::*;
use crate::pane::PaneSide;
use crate::surfaces::Surface;
use quantick_engine::bar_registry::BarConfiguration;
type BarSwitchSurface = crate::surfaces::Adapter<Model, View>;
fn new_surface() -> BarSwitchSurface {
    BarSwitchSurface::new(View, effects)
}
trait TestSurface {
    fn open(&mut self, tab: u64, side: PaneSide, query: &str);
    fn open_following_focus(&mut self, tab: u64, side: PaneSide, query: &str);
    fn is_open(&self) -> bool;
    fn candidates(&self) -> Vec<BarConfiguration>;
}
impl TestSurface for BarSwitchSurface {
    fn open(&mut self, tab: u64, side: PaneSide, query: &str) {
        self.update(Intent::Open {
            tab,
            side,
            query: query.into(),
            follows_focus: false,
        });
    }
    fn open_following_focus(&mut self, tab: u64, side: PaneSide, query: &str) {
        self.update(Intent::Open {
            tab,
            side,
            query: query.into(),
            follows_focus: true,
        });
    }
    fn is_open(&self) -> bool {
        self.model_state.open().is_some()
    }
    fn candidates(&self) -> Vec<BarConfiguration> {
        self.model_state
            .open()
            .map(|open| open.candidates.clone())
            .unwrap_or_default()
    }
}

fn frame(
    surface: &mut BarSwitchSurface,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
) -> SurfaceResponse {
    frame_in(surface, ctx, events, &SurfaceEnv::quiet(Instant::now()))
}

fn frame_in(
    surface: &mut BarSwitchSurface,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
    env: &SurfaceEnv<'_>,
) -> SurfaceResponse {
    let mut response = SurfaceResponse::default();
    let _ = ctx.test_pass(
        egui::RawInput {
            events,
            ..Default::default()
        },
        |ctx| response = surface.draw(ctx, env),
    );
    response
}

#[test]
fn a_typed_digit_opens_the_switch_on_the_registry_candidates() {
    let ctx = egui::Context::default();
    let mut surface = new_surface();
    frame(&mut surface, &ctx, vec![egui::Event::Text("1".into())]);
    assert!(surface.is_open());
    frame(&mut surface, &ctx, vec![egui::Event::Text("5".into())]);
    assert_eq!(
        surface.candidates(),
        quantick_engine::bar_registry::BUILTIN_BARS.quick_candidates(15)
    );
}

#[test]
fn letters_and_modified_digits_leave_it_closed() {
    let ctx = egui::Context::default();
    let mut surface = new_surface();
    frame(&mut surface, &ctx, vec![egui::Event::Text("h".into())]);
    assert!(!surface.is_open());
    let _ = ctx.test_pass(
        egui::RawInput {
            events: vec![
                egui::Event::ModifiersChanged(egui::Modifiers::CTRL),
                egui::Event::Text("1".into()),
            ],
            ..Default::default()
        },
        |ctx| {
            surface.draw(ctx, &SurfaceEnv::quiet(Instant::now()));
        },
    );
    assert!(!surface.is_open());
}

#[test]
fn enter_applies_the_highlighted_row_to_the_pane_it_opened_over() {
    let ctx = egui::Context::default();
    let mut surface = new_surface();
    surface.open(0, crate::pane::PaneSide::Flow, "15");
    // egui holds a focus filter only from the frame after focus arrived.
    frame(&mut surface, &ctx, Vec::new());
    frame(&mut surface, &ctx, Vec::new());
    frame(&mut surface, &ctx, vec![key_press(egui::Key::ArrowDown)]);
    let response = frame(&mut surface, &ctx, vec![key_press(egui::Key::Enter)]);
    let chosen = quantick_engine::bar_registry::BUILTIN_BARS.quick_candidates(15)[1];
    assert_eq!(
        response.hand(),
        Some(
            BarSwitchRequest {
                tab: 0,
                side: crate::pane::PaneSide::Flow,
                config: chosen,
            }
            .call()
        )
    );
    assert_eq!(chosen.to_config_string(), "time:15s");
    assert!(!surface.is_open());
}

/// The hook opens on the first frame, before a restored workspace has put
/// focus on the time pane. It follows the focus there instead of closing,
/// and applies to the pane that holds it.
#[test]
fn the_hook_opened_switch_follows_focus_to_the_time_pane() {
    let ctx = egui::Context::default();
    let mut surface = new_surface();
    surface.open_following_focus(0, crate::pane::PaneSide::Flow, "15");
    frame(&mut surface, &ctx, Vec::new());
    let mut env = SurfaceEnv::quiet(Instant::now());
    env.focused_side = crate::pane::PaneSide::Time(0);
    frame_in(&mut surface, &ctx, Vec::new(), &env);
    assert!(surface.is_open(), "still open over the time pane");
    let response = frame_in(&mut surface, &ctx, vec![key_press(egui::Key::Enter)], &env);
    assert_eq!(
        response.hand().map(|call| call.input["pane"].clone()),
        Some("1".into())
    );

    surface.open(0, PaneSide::Flow, "15");
    frame(&mut surface, &ctx, Vec::new());
    let response = frame_in(&mut surface, &ctx, vec![key_press(egui::Key::Enter)], &env);
    assert_eq!(response.hand(), None);
    assert!(
        !surface.is_open(),
        "ordinary switches close before Enter on focus change"
    );
}

#[test]
fn losing_the_keyboard_closes_it_and_leaves_enter_alone() {
    let ctx = egui::Context::default();
    let mut surface = new_surface();
    surface.open(0, crate::pane::PaneSide::Flow, "15");
    frame(&mut surface, &ctx, Vec::new());
    ctx.memory_mut(|memory| memory.surrender_focus(egui::Id::unique("bar_switch").with("query")));
    let response = frame(&mut surface, &ctx, vec![key_press(egui::Key::Enter)]);
    assert_eq!(response.hand(), None);
    assert!(!surface.is_open());
}

#[test]
fn a_letter_and_enter_in_one_frame_answer_the_lettered_list() {
    let ctx = egui::Context::default();
    let mut surface = new_surface();
    surface.open(0, crate::pane::PaneSide::Flow, "2000");
    frame(&mut surface, &ctx, Vec::new());
    frame(&mut surface, &ctx, Vec::new());
    let response = frame(
        &mut surface,
        &ctx,
        vec![egui::Event::Text("t".into()), key_press(egui::Key::Enter)],
    );
    assert_eq!(
        response.hand().map(|call| call.input["spec"].clone()),
        Some("tick:2000".into())
    );
}

#[test]
fn a_focused_widget_keeps_typed_digits_and_escape_surrenders_query_focus() {
    let ctx = egui::Context::default();
    let mut surface = new_surface();
    let button = egui::Id::unique("other button");
    ctx.memory_mut(|memory| memory.request_focus(button));
    frame(&mut surface, &ctx, vec![egui::Event::Text("1".into())]);
    assert!(
        surface.is_open(),
        "a focused non-text button does not swallow typed digits"
    );
    let rect = ctx
        .memory(|memory| memory.area_rect(egui::Id::unique("bar_switch")))
        .expect("bar_switch window laid out on frame 1");
    assert!(
        rect.height() > 10.0,
        "bar_switch must not be clipped to zero height on frame 1: {rect:?}"
    );
    frame(&mut surface, &ctx, vec![key_press(egui::Key::Escape)]);
    assert!(!surface.is_open());

    let other = egui::Id::unique("other editor");
    egui::text_edit::TextEditState::default().store(&ctx, other);
    ctx.memory_mut(|memory| memory.request_focus(other));
    frame(&mut surface, &ctx, vec![egui::Event::Text("1".into())]);
    assert!(!surface.is_open(), "a focused TextEdit keeps typed digits");
    ctx.memory_mut(|memory| memory.surrender_focus(other));
    frame(&mut surface, &ctx, vec![egui::Event::Text("1".into())]);
    let query = egui::Id::unique("bar_switch").with("query");
    assert!(surface.is_open());
    assert!(
        ctx.memory(|memory| memory.has_focus(query)),
        "opening paints and focuses in the same frame"
    );
    assert_eq!(
        frame(&mut surface, &ctx, vec![key_press(egui::Key::Escape)]).hand(),
        None
    );
    assert!(!surface.is_open());
    assert!(!ctx.memory(|memory| memory.has_focus(query)));
}

#[test]
fn clicking_a_painted_row_routes_its_current_candidate() {
    let ctx = egui::Context::default();
    let mut surface = new_surface();
    surface.open(7, PaneSide::Time(1), "2000t");
    let env = SurfaceEnv {
        active_tab: 7,
        focused_side: PaneSide::Time(1),
        ..SurfaceEnv::quiet(Instant::now())
    };
    for _ in 0..3 {
        frame_in(&mut surface, &ctx, vec![], &env);
    }
    let output = ctx.test_pass(Default::default(), |ctx| {
        surface.draw(ctx, &env);
    });
    let label = surface.candidates()[1].quick_label();
    let pos = painted_text_center(&output, &label).expect("candidate row painted");
    let mut request = None;
    for pressed in [true, false] {
        request = request.or(frame_in(
            &mut surface,
            &ctx,
            vec![egui::Event::PointerMoved(pos), pointer_button(pos, pressed)],
            &env,
        )
        .hand());
    }
    let call = request.expect("click selects current row");
    let input = &call.input;
    assert_eq!(
        (&input["tab_id"], &input["pane"]),
        (&"7".into(), &"2".into())
    );
    assert_eq!(input["spec"], "trades:2000");
    assert!(!surface.is_open());
}

#[test]
fn captured_hook_updates_the_registered_model_before_first_paint_once() {
    let ctx = egui::Context::default();
    let mut registry = crate::surfaces::Surfaces::default();
    quantick_feed::hooks::captured::set_on_this_thread(Some(&[("QUANTICK_BAR_SWITCH", "50R")]));
    let _ = ctx.test_pass(Default::default(), |ctx| {
        registry.draw_all(ctx, &SurfaceEnv::quiet(Instant::now()));
    });
    quantick_feed::hooks::captured::set_on_this_thread(None);
    let open = registry
        .bar_switch
        .model_state
        .open()
        .expect("hook opened before paint");
    assert_eq!(open.query, "50R");
    assert!(open.follows_focus);
    assert!(!open.focus_pending, "first paint requested focus");
    assert!(ctx.memory(|memory| memory.has_focus(egui::Id::unique("bar_switch").with("query"))));
    let _ = ctx.test_pass(
        egui::RawInput {
            events: vec![key_press(egui::Key::Escape)],
            ..Default::default()
        },
        |ctx| {
            registry.draw_all(ctx, &SurfaceEnv::quiet(Instant::now()));
        },
    );
    let _ = ctx.test_pass(Default::default(), |ctx| {
        registry.draw_all(ctx, &SurfaceEnv::quiet(Instant::now()));
    });
    assert!(registry.bar_switch.model_state.open().is_none());
}
