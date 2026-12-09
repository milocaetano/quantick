//! Running the armed strategy instances against the bars that just closed.
//!
//! The bridge between a print landing and a paper account hearing about it:
//! the tab's [`TabStrategies`] judges, and this lends it what only the panes
//! know — which drawings still exist, the region each marks, the bar still
//! forming. Deliberately cheap when nothing is armed — the common case, and
//! the one a per-trade path must not start charging for.
use std::borrow::BorrowMut;

use quantick_appearance::color::RgbaExt as _;
use quantick_appearance::scene::{Align, Ink, ScenePrim, TextMeasure, TextRun};
use quantick_appearance::{FontRole, ResolvedTheme, Token};
use quantick_backpressure::worker::WorkerThreads;
use quantick_chart::state::dec_from_f64;
use quantick_drawings::{DrawingId, DrawingTool, Drawings};
use quantick_paper::PaperAccount;
use quantick_session::pane_core::{PaneCore, PaneFlow};
use quantick_session::paper::TabPaper;
use quantick_session::strategies::{Print, TabStrategies};
use quantick_strategy::sound::Cue;
use quantick_workspace::canvas::presets::MAX_CANVAS_PANES;
use smallvec::SmallVec;

/// Resolve the drawing an instance is anchored to into the kernel's
/// terms, for the bar that closed at `slot`: the price band between the
/// rectangle's anchors, and whether that slot falls inside its span of
/// the tape. `None` when the drawing is gone, marks another market, or
/// lost its footing on this series — a region that cannot honestly be
/// tested holds fire.
///
/// The one name both the closed-bar and the forming-bar paths resolve by.
#[must_use]
pub fn drawing_region(
    drawings: &Drawings<DrawingTool>,
    id: DrawingId,
    slot: usize,
) -> Option<(quantick_strategy::Region, bool)> {
    let (a, b, active) = quantick_drawings::alert_geometry::region_at(drawings, id, slot)?;
    Some((
        quantick_strategy::Region::new(dec_from_f64(a)?, dec_from_f64(b)?),
        active,
    ))
}

/// Evaluate `panes` against the print the paper account has already consumed.
/// The flow pane comes first, then the context stack: a strategy armed on the
/// second stacked chart has to trade and ring like one armed on the first.
/// The supplied clock only governs alarms; commands still acknowledge immediately.
pub fn evaluate<'p, A, T, F>(
    paper: &mut TabPaper<A>,
    strategies: &mut TabStrategies<DrawingId>,
    panes: impl IntoIterator<Item = &'p PaneCore<T, F>>,
    now_ms: u64,
) -> Vec<Cue>
where
    A: BorrowMut<PaperAccount>,
    T: WorkerThreads + 'p,
    F: PaneFlow + 'p,
{
    let events = paper.account_mut().borrow_mut().drain_bot_events();
    let panes: SmallVec<[&PaneCore<T, F>; MAX_CANVAS_PANES]> = panes.into_iter().collect();
    let ids: SmallVec<[u64; MAX_CANVAS_PANES]> = panes.iter().map(|pane| pane.id).collect();
    let pane = |id: u64| panes.iter().copied().find(|pane| pane.id == id);
    let answer = strategies.evaluate(
        &ids,
        paper,
        Print {
            events: &events,
            now_ms,
        },
        |id, drawing| pane(id).is_some_and(|pane| pane.drawings.index_of(drawing).is_some()),
        |id, drawing, slot| pane(id).and_then(|pane| drawing_region(&pane.drawings, drawing, slot)),
        |id| pane(id)?.series.forming(),
    );
    (paper.account_mut().borrow_mut()).set_bot_listening(answer.watching > 0);
    answer.alarms
}

/// What the bot riding `drawing` is doing, in the sentence its badge reads:
/// the instance's own text, then the one clause that decided. The region's
/// own state wins over the kernel's reason (a paused band would otherwise
/// read "region not active", true of the span and a lie about the band);
/// then an armed region the tape has run past; then a gate that refused
/// this bar, alone; else the ruler's reading of this bar, with an older
/// refusal behind it marked as past.
#[must_use]
pub fn badge_text<T>(
    instance: &quantick_strategy::anchors::AnchoredInstance<DrawingId>,
    riders: usize,
    drawing: &quantick_drawings::Drawing<T>,
    all_hidden: bool,
    closed_slots: usize,
) -> String {
    use quantick_drawings::alert_geometry::{region_can_fire, region_pause};
    let mut text = quantick_strategy::anchors::badge_text(instance, riders);
    let armed = matches!(instance.armed.state(), quantick_strategy::ArmedState::Armed);
    if let Some(pause) = region_pause(drawing, all_hidden) {
        text.push_str(" · ");
        text.push_str(pause);
        return text;
    }
    if armed && !region_can_fire(drawing, closed_slots) {
        text.push_str(" · region ended — stretch it right");
        return text;
    }
    let held = instance.armed.hold_reason();
    if let Some(held) = held.filter(|held| held.fresh) {
        text.push_str(" · ");
        text.push_str(held.reason);
        return text;
    }
    if armed {
        text.push_str(" · ");
        text.push_str(&instance.armed.trigger().status());
    }
    if let Some(held) = held {
        text.push_str(" · last held: ");
        text.push_str(held.reason);
    }
    text
}

/// Badge label size — the small-annotation size the band chips use.
const BADGE_FONT_PX: f32 = 11.0;
/// Ground padding around the label, and the gap that lifts the badge off the
/// drawing's top-left corner.
const BADGE_PAD_X_PX: f32 = 3.0;
const BADGE_PAD_Y_PX: f32 = 2.0;
const BADGE_LIFT_PX: f32 = 4.0;
const BADGE_CORNER_PX: f32 = 3.0;
/// Ground opacity: readable over candles, still a whisper.
const BADGE_GROUND_ALPHA: f32 = 0.85;

/// The badge of the bot riding `drawing`, whose anchors sit at `points` on
/// screen: [`badge_text`] over a whisper of the canvas, lifted off the
/// drawing's top-left corner and inked by what the bot is doing. Every
/// colour is fixed bytes from `theme`, the band's own surface; nothing when
/// the drawing has no anchor on screen.
#[must_use]
pub fn badge_scene<T>(
    (instance, riders): (
        &quantick_strategy::anchors::AnchoredInstance<DrawingId>,
        usize,
    ),
    drawing: &quantick_drawings::Drawing<T>,
    points: &[[f32; 2]],
    (all_hidden, closed_slots): (bool, usize),
    theme: &ResolvedTheme,
    measure: &dyn TextMeasure,
) -> Vec<ScenePrim> {
    use quantick_strategy::ArmedState;
    let Some(first) = points.first() else {
        return Vec::new();
    };
    let [left, top] = points
        .iter()
        .fold(*first, |[x, y], [px, py]| [x.min(*px), y.min(*py)]);
    let token = match instance.armed.state() {
        ArmedState::Armed => Token::Accent,
        ArmedState::Fired { .. } => Token::Amber,
        ArmedState::InPosition => Token::Buy,
        ArmedState::Done => Token::TextMuted,
        ArmedState::Disarmed { .. } => Token::TextFaint,
    };
    let text = badge_text(instance, riders, drawing, all_hidden, closed_slots);
    let [width, height] = measure.measure(&text, FontRole::ChartLabel, BADGE_FONT_PX);
    let position = [left + (BADGE_PAD_X_PX - 1.0), top + -BADGE_LIFT_PX];
    let min = [
        position[0] - BADGE_PAD_X_PX,
        position[1] - (height + BADGE_PAD_Y_PX + 1.0),
    ];
    let size = [width + 2.0 * BADGE_PAD_X_PX, height + 2.0 * BADGE_PAD_Y_PX];
    let ground = theme
        .color(Token::Canvas)
        .gamma_multiply(BADGE_GROUND_ALPHA);
    // A whisper of ground behind the label so it stays readable over candles.
    vec![
        ScenePrim::Rect(
            [min[0], min[1], min[0] + size[0], min[1] + size[1]],
            BADGE_CORNER_PX,
            Ink::Rgba(ground),
        ),
        ScenePrim::Text(TextRun {
            at: [min[0] + BADGE_PAD_X_PX, min[1] + BADGE_PAD_Y_PX],
            text,
            ink: Ink::Rgba(theme.color(token)),
            align: Align::TopLeft,
            font: FontRole::ChartLabel,
            size: BADGE_FONT_PX,
        }),
    ]
}

#[cfg(test)]
#[path = "pane_strategies_tests.rs"]
pub(crate) mod tests;
