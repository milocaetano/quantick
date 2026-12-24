//! The best bid and ask lines across painted frames: only the zoom shows or
//! hides them.

use std::sync::Arc;

use quantick_appearance::scene::{Ink, ScenePrim};
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::engine::VisibleOrderflow;
use quantick_orderflow::kept_screen::KeptScreen;
use quantick_orderflow::projection::{BboPath, HeldHeat, MarketTransform};
use quantick_orderflow::{
    DisplayGrouping, EffectiveGrouping, HeatmapProjection, LiveEdge, RestingSide,
};
use rust_decimal::Decimal;

use super::bbo_lines::BboFade;
use super::bubble_support::kept_only;
use super::pane::{DepthPass, KeptFlow, depth_layers};
use crate::flow_geometry::{FlowRect, ProjectedLayout};
use crate::viewport::Viewport;

const LANE_PX: f32 = 640.0;

/// What one frame drew of the lines: their opacity, zero for none, and the
/// caption standing in for them.
#[derive(Debug, Clone, PartialEq)]
struct Drawn {
    alpha: u8,
    /// Its text and where it is anchored.
    caption: Option<(String, [f32; 2])>,
}

/// Paint one frame of a tape showing `window_ms`, its bid stepping at `steps`;
/// the lines' switch is off without a fade in `kept`.
fn paint(kept: KeptFlow<'_>, steps: &[i64], now_ms: i64, window_ms: i64, live: bool) -> Drawn {
    let x = |time_ms: i64| (time_ms - (now_ms - window_ms)) as f64 / window_ms as f64;
    let mut points = vec![];
    let mut y = 0.5;
    let mut from = now_ms - window_ms;
    for (index, &at) in steps.iter().enumerate() {
        if at <= from || at >= now_ms {
            continue;
        }
        points.extend([[x(from), y], [x(at), y]]);
        y = 0.45 + (index % 7) as f64 * 0.01;
        from = at;
    }
    points.extend([[x(from), y], [1.0, y]]);
    let mut projection = HeatmapProjection::empty(
        true,
        EffectiveGrouping::resolve(DisplayGrouping::Native, Decimal::ONE, Decimal::from(100)),
    );
    projection.bbo_lines = Arc::new(vec![BboPath {
        side: RestingSide::Bid,
        carried: false,
        points,
    }]);
    let projection = Arc::new(projection);
    let held = (!live).then(|| HeldHeat {
        projection: Arc::clone(&projection),
        transform: MarketTransform::IDENTITY,
        fading: None,
    });
    let frame = VisibleOrderflow {
        live_edge: Some(LiveEdge::new(now_ms, window_ms)),
        ..VisibleOrderflow::fixture(projection, 1)
    };
    let viewport = Viewport::new();
    let chart = FlowRect::from_corners((0.0, 0.0), (LANE_PX, 400.0));
    let style = OrderflowRenderStyle {
        show_gaps: false,
        ..OrderflowRenderStyle::default()
    };
    let layers = depth_layers(
        &DepthPass {
            frame: &frame,
            layout: ProjectedLayout::new(chart, &viewport, 1, 0, 1, LANE_PX),
            style: &style,
            kept: KeptFlow {
                held: held.as_ref(),
                ..kept
            },
            tape_live: live,
            pointer: None,
            bbo_lines: kept.bbo_fade.is_some(),
            price_range: (0.0, 1.0),
            bubbles: None,
            pixels_per_point: 1.0,
        },
        &mut (),
    );
    let mut drawn = Drawn {
        alpha: 0,
        caption: None,
    };
    for prim in layers.iter().flat_map(|layer| &layer.prims) {
        match prim {
            ScenePrim::Line(_, stroke) => {
                let Ink::Rgba(ink) = stroke.ink else {
                    panic!("a side colour: {stroke:?}")
                };
                drawn.alpha = ink.a();
            }
            ScenePrim::Text(run) if run.text.contains("bid/ask") => {
                drawn.caption = Some((run.text.clone(), run.at));
            }
            _ => {}
        }
    }
    drawn
}

/// Ninety seconds of a bid that steps every 0.15 to 0.55 s, with a burst of
/// a step every 20 ms and a silent stretch in every ten seconds.
fn quotes() -> Vec<i64> {
    let (mut at, mut state, mut steps) = (0_i64, 7_u64, vec![]);
    while at < 90_000 {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        at += match at % 10_000 {
            0..200 => 20,
            6_000..7_000 => 3_000,
            _ => 150 + i64::try_from((state >> 33) % 400).expect("small"),
        };
        steps.push(at);
    }
    steps
}

#[test]
fn quotes_never_show_or_hide_the_lines_at_an_unchanged_zoom() {
    let quotes = quotes();
    for window_ms in [15_000, 18_000, 300_000] {
        let (fade, screen) = (BboFade::default(), KeptScreen::default());
        let kept = KeptFlow {
            bbo_fade: Some(&fade),
            now_ms: None,
            strip: None,
            ..kept_only(&screen)
        };
        let frames: Vec<Drawn> = (0..1_200)
            .map(|frame| {
                // The live edge runs, then the tape is held, then runs again.
                let live = !(400..800).contains(&frame);
                paint(kept, &quotes, 20_000 + frame * 50, window_ms, live)
            })
            .collect();
        let flips = frames.windows(2).filter(|pair| pair[0] != pair[1]).count();
        assert_eq!(flips, 0, "{window_ms} ms on {LANE_PX} px: {:?}", frames[0]);
    }
}

#[test]
fn zooming_across_the_threshold_fades_the_lines_over_the_crossfade() {
    use quantick_orderflow::projection::HELD_CROSSFADE_FRAMES;
    let quotes = quotes();
    let (fade, screen) = (BboFade::default(), KeptScreen::default());
    let kept = KeptFlow {
        bbo_fade: Some(&fade),
        now_ms: None,
        strip: None,
        ..kept_only(&screen)
    };
    let draw = |window_ms| paint(kept, &quotes, 60_000, window_ms, true);
    let shown = draw(15_000);
    assert!(shown.alpha > 0 && shown.caption.is_none());

    // Out past the threshold: fainter by the frame, then the caption.
    let out: Vec<Drawn> = (0..HELD_CROSSFADE_FRAMES).map(|_| draw(300_000)).collect();
    assert!(out[0].alpha < shown.alpha);
    assert!(out.windows(2).all(|pair| pair[1].alpha < pair[0].alpha));
    let hidden = out.last().expect("frames");
    assert_eq!(hidden.alpha, 0);
    let (_, [x, y]) = hidden.caption.as_ref().expect("a caption");
    // Low on the tape, clear of the depth caption at the top left.
    assert!((0.0..=LANE_PX).contains(x) && *y > 200.0, "{x} {y}");

    // Back in, and a gesture that wavers over the threshold moves one step a
    // frame: never a jump.
    let step = shown.alpha / u8::try_from(HELD_CROSSFADE_FRAMES).expect("small") + 1;
    let mut last = 0;
    for window_ms in [15_000, 15_000, 300_000, 15_000, 300_000, 15_000] {
        let now = draw(window_ms).alpha;
        assert!(now.abs_diff(last) <= step, "{last} to {now}");
        last = now;
    }
}

#[test]
fn the_switch_off_draws_neither_the_lines_nor_their_caption() {
    for window_ms in [15_000, 300_000] {
        let screen = KeptScreen::default();
        let off = paint(kept_only(&screen), &quotes(), 60_000, window_ms, true);
        assert_eq!((off.alpha, off.caption), (0, None), "{window_ms} ms");
    }
}
