//! The live and the held tape read one store of groups: what a pane grouped
//! live is what it draws held, dragging over it groups nothing, and a zoom
//! level drawn before is still there.
use super::*;
use std::collections::BTreeSet;

const WIN_START_MS: i64 = 1_790_046_000_000;

/// The recorded WIN replay slice.
fn recording() -> Vec<Trade> {
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/win_2026_09_22_historical_tape.csv"
    ))
    .lines()
    .filter(|line| line.starts_with("2026-09-22,"))
    .zip(1..)
    .map(|(line, agg_id)| {
        let fields: Vec<_> = line.split(',').collect();
        let time: Vec<i64> = (fields[1].split([':', '.']))
            .map(|part| part.parse().unwrap())
            .collect();
        Trade {
            agg_id,
            timestamp_ms: WIN_START_MS
                + ((time[0] * 60 + time[1]) * 60 + time[2]) * 1_000
                + time[3],
            price: fields[2].parse().unwrap(),
            quantity: fields[5].parse().unwrap(),
            side: if fields[6] == "B" {
                Side::Buy
            } else {
                Side::Sell
            },
        }
    })
    .collect()
}

/// A worker and the pane that draws it, over one recorded tape.
struct Pane {
    engine: BookEngine,
    memory: TapeDotMemory,
    trades: Vec<Trade>,
    sent: usize,
    window_ms: i64,
    dot_ms: i64,
    prices: (f64, f64),
}

impl Pane {
    fn new(trades: Vec<Trade>, window_ms: i64) -> Self {
        let mut engine = engine(&[]);
        let mut config = engine.config.clone();
        config.live_lane.window = crate::LaneWindow::Fixed { ms: window_ms };
        engine.apply_visual_config(config);
        let prices = trades.iter().map(|trade| trade.price.to_f64().unwrap());
        let prices = (
            prices.clone().fold(f64::MAX, f64::min) - 1.0,
            prices.fold(f64::MIN, f64::max) + 1.0,
        );
        Self {
            engine,
            memory: TapeDotMemory::default(),
            trades,
            sent: 0,
            window_ms,
            dot_ms: DOT_MS,
            prices,
        }
    }

    /// Zoom the tape as the wheel does: another window at the same width.
    fn zoom(&mut self, window_ms: i64) {
        let mut config = self.engine.config.clone();
        config.live_lane.window = crate::LaneWindow::Fixed { ms: window_ms };
        self.engine.apply_visual_config(config);
        self.window_ms = window_ms;
    }

    fn view(&self, now_ms: i64) -> TapeDotView {
        TapeDotView {
            now_ms,
            window_ms: self.window_ms,
            dot_window_ms: self.dot_ms,
            evicted_through_ms: None,
            prices: crate::projection::PriceWindow::from_f64_range(self.prices).unwrap(),
            geometry: TapeDotGeometry {
                left_x: 0.0,
                right_x: 1.0,
                width_px: 640.0,
                height_px: 400.0,
            },
        }
    }

    fn ask(&self, now_ms: i64) -> ProjectionRequest {
        let mut ask = request(&self.trades[..self.sent.max(1)]);
        ask.price_range = self.prices;
        ask.lane_now_ms = Some(now_ms);
        let zoom = ask.dot_zoom.as_mut().unwrap();
        zoom.tape_window_ms = self.dot_ms;
        zoom.lane_bars = vec![(self.trades[0].timestamp_ms, now_ms)];
        ask
    }

    fn style() -> crate::config::theme::OrderflowRenderStyle {
        crate::config::theme::OrderflowRenderStyle::from_config(
            &HeatmapConfig::default(),
            [0, 0, 0, 255],
        )
    }

    /// The live frame at `now_ms`, every print until then recorded.
    fn live(&mut self, now_ms: i64) -> TapeDotFrame {
        while let Some(trade) = (self.trades.get(self.sent)).filter(|t| t.timestamp_ms <= now_ms) {
            self.engine.record_trade(trade);
            self.sent += 1;
        }
        self.engine.set_tape_end(None);
        let frame = (self.engine)
            .project(&self.ask(now_ms), SettledAge::Due)
            .expect("a live frame");
        let config = HeatmapConfig::default();
        let source = TapeSource {
            facts: frame.projection.tape_facts.as_ref().unwrap(),
            overlay: None,
            style: &Self::style(),
        };
        let view = self.view(now_ms);
        let (bubbles, lane) = (&config.bubbles, &config.live_lane);
        (self.memory)
            .project_sealed(source, &[], view, sizing(), bubbles, lane, &[])
            .expect("native cells")
    }

    /// The tape a whole read holds at `end_ms`.
    fn read(&mut self, end_ms: i64) -> Arc<PastTape> {
        self.engine.set_tape_end(Some(end_ms));
        let ask = self.ask(self.trades[self.sent - 1].timestamp_ms);
        self.engine.project_held(&ask, SettledAge::Due).unwrap();
        self.engine.published().past_tape.expect("held")
    }

    fn held(&mut self, end_ms: i64) -> TapeDotFrame {
        let tape = self.read(end_ms);
        let config = HeatmapConfig::default();
        let (bubbles, lane) = (&config.bubbles, &config.live_lane);
        let view = self.view(end_ms);
        held_frame(&mut self.memory, &tape, view, sizing(), bubbles, lane)
    }

    /// The groups the pane keeps at `end_ms`, before the worker answers.
    fn unanswered(&mut self, end_ms: i64) -> TapeDotFrame {
        let config = HeatmapConfig::default();
        let view = self.view(end_ms);
        (self.memory).project_held(
            None,
            view,
            sizing(),
            &config.bubbles,
            &config.live_lane,
            &[],
        )
    }
}

fn members(frame: &TapeDotFrame, until_ms: i64) -> BTreeSet<Vec<u64>> {
    let marks = frame.marks.iter();
    (marks.filter(|mark| mark.last_timestamp_ms < until_ms))
        .map(|mark| mark.agg_ids.clone())
        .collect()
}

/// Every print between the two instants is in exactly one group.
fn owns_each_print_once(frame: &TapeDotFrame, trades: &[Trade], (from_ms, until_ms): (i64, i64)) {
    let mut owned = BTreeSet::new();
    for id in frame.marks.iter().flat_map(|mark| &mark.agg_ids) {
        assert!(owned.insert(*id), "print {id} is in two groups");
    }
    for trade in trades {
        if (from_ms..until_ms).contains(&trade.timestamp_ms) {
            assert!(
                owned.contains(&trade.agg_id),
                "print {} is dropped",
                trade.agg_id
            );
        }
    }
}

/// A pane live over the recorded tape, each past window it showed held
/// afterwards: the same bubbles, and not one group made again. The newest
/// ones may still have joined a later print, so they are left out.
#[test]
fn a_held_window_draws_the_bubbles_the_live_tape_drew() {
    let trades = recording();
    let (first, last) = (trades[0].timestamp_ms, latest(&trades));
    for window_ms in [15_000, 30_000] {
        let mut pane = Pane::new(trades.clone(), window_ms);
        let reach_ms = window_ms * 2 * 32 / 640 + 2 * DOT_MS;
        let mut drawn = Vec::new();
        for now_ms in (first..=last).step_by(500) {
            let frame = pane.live(now_ms);
            if now_ms >= first + window_ms && (now_ms - first) % 1_000 == 0 {
                drawn.push((now_ms, members(&frame, now_ms - reach_ms)));
            }
        }
        assert!(drawn.len() >= 2, "{} windows", drawn.len());
        // A hold closes the window still forming live.
        pane.held(last);
        let grouped = pane.memory.grouped_windows();
        for (end_ms, live) in drawn.iter().rev().chain(&drawn) {
            let held = pane.held(*end_ms);
            let settled = members(&held, end_ms - reach_ms);
            assert!(!live.is_empty());
            assert_eq!(&settled, live, "window {window_ms} at {end_ms}");
            assert_eq!(pane.unanswered(*end_ms).marks, held.marks);
        }
        assert_eq!(pane.memory.grouped_windows(), grouped, "regrouped held");
        // A live window shorter than a chunk seals none: each is folded once.
        let chunks = (last - first) / 30_000 + 2;
        let folded = pane.engine.view.bubbles.folded();
        assert!(folded <= chunks as u64, "{folded} chunks folded");
        let kept = pane.engine.view.bubbles.kept_cells();
        assert!((1..=trades.len()).contains(&kept), "{kept} cells");
    }
}

/// Time no live tape grouped is grouped once a zoom level, as a pane opened
/// at that zoom groups it: a drag over it and back, and a zoom away and back,
/// group nothing again and never fold a cell twice. Past the levels kept the
/// oldest is let go.
#[test]
fn only_a_new_zoom_level_groups_time_again() {
    let trades = tape();
    let ends = [250_000, 200_000, 150_000];
    let visit = |pane: &mut Pane, window_ms: i64| {
        pane.zoom(window_ms);
        let frames = ends.map(|end| pane.held(end).marks);
        let counts = (
            pane.memory.grouped_windows(),
            pane.engine.view.bubbles.folded(),
        );
        (frames, counts)
    };
    let opened = |window_ms: i64| {
        let mut pane = Pane::new(trades.clone(), window_ms);
        pane.live(latest(&trades));
        pane
    };
    let mut pane = opened(120_000);
    let (first, once) = visit(&mut pane, 120_000);
    assert_eq!(visit(&mut pane, 120_000), (first.clone(), once), "a drag");
    assert_eq!(
        visit(&mut pane, 110_000).1,
        once,
        "a notch within the level"
    );
    let (closer, twice) = visit(&mut pane, 30_000);
    assert!(twice.0 > once.0, "another level groups");
    assert_eq!(twice.1, once.1, "and folds nothing");
    assert_eq!(closer, visit(&mut opened(30_000), 30_000).0, "as if opened");
    let shared = |marks: &[AggressionPrimitive]| {
        let marks = marks.iter();
        (marks.filter(|mark| mark.first_timestamp_ms >= ends[0] - 30_000)).count()
    };
    assert!(shared(&closer[0]) > shared(&first[0]), "finer up close");
    assert_eq!(visit(&mut pane, 120_000), (first.clone(), twice), "back");
    assert_eq!(visit(&mut pane, 30_000), (closer, twice), "and forth");
    // Each halving of the price axis is another level.
    let (low, high) = pane.prices;
    let mut away = twice;
    pane.memory.hold_price_zoom(true);
    for halvings in 1..=crate::projection::KEPT_LEVELS {
        pane.prices = (low, low + (high - low) / f64::from(1 << halvings));
        let (_, counts) = visit(&mut pane, 120_000);
        assert!(counts.0 > away.0, "a price zoom groups too");
        away = counts;
    }
    pane.prices = (low, high);
    let (again, back) = visit(&mut pane, 120_000);
    let mut cold = opened(120_000);
    cold.memory = TapeDotMemory::default();
    let cold = visit(&mut cold, 120_000).0;
    assert!(again == cold, "a level let go is grouped afresh");
    assert!(back.0 > away.0, "and is grouped again");
}

/// A zoom of the live tape groups it again, and a hold there shows the
/// bubbles the live tape showed; time the zoomed window no longer reached is
/// grouped at the new zoom once held.
#[test]
fn a_live_zoom_groups_again_and_a_hold_shows_the_new_groups() {
    let trades = recording();
    let (first, last) = (trades[0].timestamp_ms, latest(&trades));
    let zoomed_at = first + (last - first) / 2;
    let mut pane = Pane::new(trades.clone(), 15_000);
    let mut still = Pane::new(trades.clone(), 15_000);
    let mut drawn = Vec::new();
    let reach_ms = 5_000 * 2 * 32 / 640 + 2 * DOT_MS;
    for now_ms in (first..=last).step_by(500) {
        still.live(now_ms);
        if now_ms >= zoomed_at {
            pane.zoom(5_000);
        }
        let frame = pane.live(now_ms);
        if now_ms >= zoomed_at + 10_000 {
            drawn.push((now_ms, members(&frame, now_ms - reach_ms)));
        }
    }
    let live = pane.memory.grouped_windows();
    assert!(
        live > still.memory.grouped_windows(),
        "the zoom kept its groups"
    );
    assert!(!drawn.is_empty(), "the recording is too short");
    for (end_ms, live) in drawn.iter().rev() {
        let held = pane.held(*end_ms);
        assert_eq!(&members(&held, end_ms - reach_ms), live, "at {end_ms}");
    }
    let before = zoomed_at - 3_000;
    let held = pane.held(before);
    owns_each_print_once(&held, &trades, (before - 4_000, before - 1_000));
    assert!(
        pane.memory.grouped_windows() > live,
        "the old zoom's groups"
    );
}

/// Held, live, zoomed live, held and zoomed back: every level draws every
/// print, so none goes missing on the way.
#[test]
fn a_hold_on_each_side_of_a_live_zoom_draws_every_print() {
    let trades = tape();
    for (window_ms, closer_ms) in [(60_000, 30_000), (90_000, 20_000)] {
        for delay_ms in [0, 1_000, 5_000, 20_000] {
            let mut pane = Pane::new(trades.clone(), window_ms);
            let mut now_ms = 200_000;
            pane.live(now_ms);
            for window_ms in [window_ms, closer_ms, window_ms, closer_ms] {
                pane.zoom(window_ms);
                let held = pane.held(now_ms);
                let span = (now_ms - window_ms * 9 / 10, now_ms - window_ms / 10);
                owns_each_print_once(&held, &trades, span);
                now_ms += delay_ms;
                pane.live(now_ms);
                pane.zoom(if window_ms == closer_ms {
                    60_000
                } else {
                    closer_ms
                });
                pane.live(now_ms);
            }
            pane.zoom(window_ms);
            let held = pane.held(now_ms);
            let span = (now_ms - window_ms * 9 / 10, now_ms - window_ms / 10);
            owns_each_print_once(&held, &trades, span);
        }
    }
}

/// A pane that let its far chunks go, a group across an edge among them,
/// draws every print again on return, and looks up only the cells around it.
#[test]
fn a_past_let_go_comes_back_whole() {
    let trades = recording();
    let (first, last) = (trades[0].timestamp_ms, latest(&trades));
    let window_ms = 10_000;
    let mut pane = Pane::new(trades.clone(), window_ms);
    pane.live(last);
    pane.memory = TapeDotMemory::default();
    let ends: Vec<i64> = (first + window_ms..last).step_by(3_000).collect();
    let seen: Vec<_> = ends.iter().map(|end| pane.held(*end).marks).collect();
    assert!(pane.memory.looked_up_chunks() <= 3, "three windows' chunks");
    for (keep, _) in ends.iter().zip(&seen).step_by(4) {
        let view = pane.view(*keep);
        pane.held(*keep);
        pane.memory.trim_to(view, 0);
        for (end, seen) in ends.iter().zip(&seen).rev() {
            let back = pane.held(*end);
            let span = (end - window_ms * 3 / 4, end - window_ms / 4);
            owns_each_print_once(&back, &trades, span);
            let quantity = |marks: &[AggressionPrimitive]| -> Decimal {
                marks.iter().map(|mark| mark.quantity).sum()
            };
            let near = (quantity(seen) - quantity(&back.marks)).abs();
            assert!(near * Decimal::from(10) < quantity(seen), "at {end}");
        }
    }
}

/// The cells the live tape hands over stay within the bound however long it
/// runs, and none the eviction reached is kept.
#[test]
fn a_long_live_session_keeps_a_bounded_past() {
    let trades = tape();
    let mut pane = Pane::new(trades.clone(), 60_000);
    pane.engine.view.bubbles = crate::projection::BubbleChunks::bounded(400);
    let mut most = 0;
    for now_ms in (1_000..=latest(&trades)).step_by(1_000) {
        pane.live(now_ms);
        most = most.max(pane.engine.view.bubbles.kept_cells());
    }
    assert!((200..=400).contains(&most), "{most} cells");
}

/// However the held window reached a stretch, each print there is in one
/// group, across chunk edges too; a past no live tape drew is grouped as the
/// live tape would have but for the size it saw: a chunk is grouped against
/// its own largest bubble, the live tape against its window's.
#[test]
fn a_cold_past_owns_each_print_once_and_matches_the_live_groups() {
    let trades = recording();
    let (first, last) = (trades[0].timestamp_ms, latest(&trades));
    let window_ms = 30_000;
    let mut live = Pane::new(trades.clone(), window_ms);
    for now_ms in (first..=last).step_by(100) {
        live.live(now_ms);
    }
    let mut cold = Pane::new(trades.clone(), window_ms);
    cold.live(last);
    cold.memory = TapeDotMemory::default();
    let (mut same, mut all) = (0, 0);
    for end_ms in (first + window_ms..last).rev().step_by(5_000) {
        let (seen, fresh) = (live.held(end_ms), cold.held(end_ms));
        let span = (end_ms - window_ms * 3 / 4, end_ms - window_ms / 4);
        owns_each_print_once(&fresh, &trades, span);
        owns_each_print_once(&seen, &trades, span);
        let (seen, fresh) = (members(&seen, end_ms), members(&fresh, end_ms));
        same += seen.intersection(&fresh).count();
        all += seen.len();
    }
    println!("cold and live agree on {same} of {all} groups");
    assert!(same * 100 >= all * 70, "{same} of {all} groups agree");
}
