use quantick_chart::state::BarSpec;
use quantick_engine::DealSample;
use quantick_engine::bar_selection::{BarUnavailable, SelectionError};
use quantick_replay::recorder::{DealRecorder, DealRecordingAction, RecState};

use super::{DealOutcome, TabDeals, chip};
use crate::pane_core::tests::ChartPane;
use crate::pane_stack::PaneStackMut;
use crate::pane_stack::tests::counting;
use crate::scratch::ScratchDir;

const MINUTE_MS: i64 = 60_000;
/// 2026-09-04 02:00:00 UTC: 23:00:00 on the 3rd in UTC-3.
const LATE_EVENING_MS: i64 = 1_788_487_200_000;
/// 03:00 on the 4th in UTC-3.
const NEXT_MORNING_MS: i64 = LATE_EVENING_MS + 4 * 3_600_000;

fn reading(time_ms: i64, session_deals: u64) -> DealSample {
    DealSample {
        time_ms,
        session_deals,
    }
}

/// A flow pane on ticks and two context charts, the first cutting by deals.
fn panes() -> (ChartPane, Vec<ChartPane>) {
    let mut deal_pane = ChartPane::time(200, MINUTE_MS);
    deal_pane.set_spec(BarSpec::Trades(20));
    (
        ChartPane::flow(1, BarSpec::Tick(50), String::new()),
        vec![deal_pane, ChartPane::time(201, MINUTE_MS)],
    )
}

/// The address of the deal pane in [`panes`].
const DEAL_PANE: usize = 1;

/// A recorder over `dir` in UTC-3, on a feed that counts deals.
fn recorder(dir: &ScratchDir, default_on: bool) -> DealRecorder {
    let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), default_on);
    rec.set_timezone(-180);
    rec.set_available(true);
    rec
}

/// A folder holding the 4th's file with one reading in it.
fn with_the_next_day_recorded(label: &str) -> ScratchDir {
    let dir = ScratchDir::new(label);
    let mut first = recorder(&dir, false);
    first.start(NEXT_MORNING_MS);
    first.observe(reading(NEXT_MORNING_MS, 7), NEXT_MORNING_MS);
    first.stop();
    dir
}

fn deals<'a>(
    recorder: &'a mut DealRecorder,
    (flow, context): &'a mut (ChartPane, Vec<ChartPane>),
) -> TabDeals<'a, ChartPane> {
    TabDeals::new(recorder, PaneStackMut { flow, context })
}

fn held(panes: &(ChartPane, Vec<ChartPane>)) -> Vec<&[DealSample]> {
    std::iter::once(&panes.0)
        .chain(&panes.1)
        .map(|pane| pane.series.state.deal_samples())
        .collect()
}

/// A live reading is cut as it comes: every pane holds it and nothing is
/// recut. A batch is a rewrite, recut on the pane cutting by deals alone.
#[test]
fn a_reading_reaches_every_pane_and_recuts_only_deal_panes() {
    let mut rec = DealRecorder::placeholder("WINV26");
    let mut panes = panes();
    let live = reading(1_000, 100);
    assert!(deals(&mut rec, &mut panes).observe(live, 1_000).is_empty());
    assert_eq!(held(&panes), vec![&[live][..]; 3]);
    let batch = [reading(2_000, 140)];
    assert_eq!(
        deals(&mut rec, &mut panes).retain(&batch).as_slice(),
        &[DEAL_PANE]
    );
}

#[test]
fn a_rotation_into_an_existing_day_retains_what_it_resumed() {
    let dir = with_the_next_day_recorded("deals-tab-rotation");
    let mut rec = recorder(&dir, false);
    rec.start(LATE_EVENING_MS);
    let mut panes = panes();
    let evening = reading(LATE_EVENING_MS, 10);
    assert!(deals(&mut rec, &mut panes).observe(evening, 0).is_empty());
    // 01:00 on the 4th: the next day's file, which exists.
    let past_midnight = reading(LATE_EVENING_MS + 2 * 3_600_000, 12);
    let recut = deals(&mut rec, &mut panes).observe(past_midnight, 0);
    assert_eq!(recut.as_slice(), &[DEAL_PANE]);
    let flow = panes.0.series.state.deal_samples();
    assert!(
        flow.contains(&reading(NEXT_MORNING_MS, 7)),
        "the resumed day reached the panes: {flow:?}"
    );
}

#[test]
fn tick_starts_once_by_default_and_retains_the_resumed_day() {
    let dir = with_the_next_day_recorded("deals-tab-tick");
    let mut rec = recorder(&dir, true);
    let mut panes = panes();
    let now = NEXT_MORNING_MS + MINUTE_MS;
    let recut = deals(&mut rec, &mut panes).tick(true, now);
    assert_eq!(recut.as_slice(), &[DEAL_PANE]);
    assert_eq!(rec.state(None), RecState::Recording);
    assert_eq!(held(&panes), vec![&[reading(NEXT_MORNING_MS, 7)][..]; 3]);
    assert!(
        deals(&mut rec, &mut panes).tick(true, now + 1).is_empty(),
        "the default starts once"
    );
}

/// The rule the focused pane's selector retained, not the registry's,
/// selected on that pane once it holds readings to cut by.
#[test]
fn show_as_trades_selects_the_focused_panes_retained_trades_rule() {
    let mut rec = DealRecorder::placeholder("WINV26");
    let mut panes = panes();
    panes.1[1].spec.set(BarSpec::Trades(7));
    panes.1[1].spec.set(BarSpec::Time(MINUTE_MS));
    deals(&mut rec, &mut panes).observe(reading(1_000, 100), 1_000);
    let focused = 2;
    let show = DealRecordingAction::ShowAsTrades;
    assert_eq!(
        deals(&mut rec, &mut panes).execute(show, 0, focused, counting()),
        DealOutcome::ShowAsTrades {
            index: focused,
            spec: BarSpec::Trades(7).into(),
        }
    );
    assert_eq!(panes.1[1].spec.spec(), BarSpec::Trades(7).into());
}

/// A pane with no readings has nothing to cut by: the refusal says why, and
/// the pane's selector still holds the rule it had.
#[test]
fn show_as_trades_on_a_pane_without_readings_is_refused_and_changes_nothing() {
    let mut rec = DealRecorder::placeholder("WINV26");
    let mut panes = panes();
    let focused = 2;
    let before = panes.1[1].spec.spec();
    let show = DealRecordingAction::ShowAsTrades;
    assert_eq!(
        deals(&mut rec, &mut panes).execute(show, 0, focused, counting()),
        DealOutcome::Refused(SelectionError::Unavailable(BarUnavailable::DealCount))
    );
    assert_eq!(panes.1[1].spec.spec(), before, "the selector is untouched");
}

/// By either path: the button's and the control plane's.
#[test]
fn load_day_recuts_the_deal_panes() {
    let dir = with_the_next_day_recorded("deals-tab-load");
    let mut rec = recorder(&dir, false);
    let mut panes = panes();
    let load = DealRecordingAction::LoadDay(0);
    assert_eq!(
        deals(&mut rec, &mut panes).execute(load, 0, 0, counting()),
        DealOutcome::Recut([DEAL_PANE].into_iter().collect())
    );
    assert_eq!(
        deals(&mut rec, &mut panes).try_execute(load, 0, 0, counting()),
        Ok(DealOutcome::Recut([DEAL_PANE].into_iter().collect()))
    );
    assert_eq!(rec.state(None), RecState::Recorded);
}

/// A replay is not the recorder's tape: a `trades` pane over it reads the
/// no-count chip, never "recording" over another day's prints.
#[test]
fn the_chip_is_unsupported_over_a_replay() {
    let dir = ScratchDir::new("deals-tab-chip");
    let mut rec = recorder(&dir, false);
    rec.start(NEXT_MORNING_MS);
    let mut flow = ChartPane::flow(1, BarSpec::Trades(20), String::new());
    let live = chip(&rec, &flow, false, None).expect("a trades pane has a chip");
    assert_eq!(live.tone, RecState::Recording);
    let replayed = chip(&rec, &flow, true, None).expect("a trades pane has a chip");
    assert_eq!(replayed.tone, RecState::Unsupported);
    assert!(
        replayed.text.starts_with("no deal count"),
        "{}",
        replayed.text
    );
    flow.set_spec(BarSpec::Tick(50));
    assert_eq!(
        chip(&rec, &flow, true, None),
        None,
        "a tick pane says nothing"
    );
}
