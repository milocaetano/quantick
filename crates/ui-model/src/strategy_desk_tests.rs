use super::*;
use quantick_session::script_strategies::SignalOrder;
use rust_decimal::Decimal;

fn row(id: u64, state: DeskState, link: DeskLink<DrawingId>) -> DeskRow<DrawingId> {
    DeskRow {
        tab_id: 7,
        pane_id: 1,
        id: InstanceRef::Script(id),
        name: "renko_poc_flip.js".to_owned(),
        state,
        link,
        action: DeskAction::Alarm,
        status: "watching".to_owned(),
    }
}

fn asset() -> Asset {
    Asset {
        symbol: "WINZ26".to_owned(),
        bar_type: "Renko 10".to_owned(),
    }
}

fn window(state: DeskState, code: Option<&str>, history: Vec<usize>) -> StrategyWindow {
    window_on(state, code, DeskHistory::Fired(history))
}

fn window_on(state: DeskState, code: Option<&str>, history: DeskHistory) -> StrategyWindow {
    let row = row(3, state, DeskLink::Chart);
    let mut window = StrategyWindow::open(&row, "WINZ26 · Renko 10".to_owned(), Page::Summary);
    window.detail = Some(Ok(StrategyDetail {
        row,
        description: "flip".to_owned(),
        side: Side::Sell,
        placement: ScriptPlacement::Range {
            a: Decimal::from(100),
            b: Decimal::from(110),
        },
        inputs: vec![("Min POC gap".to_owned(), "2".to_owned())],
        fires_today: 9,
        code: code.map(str::to_owned),
        history,
    }));
    window
}

#[test]
fn a_header_pauses_a_watching_asset_and_resumes_a_paused_one() {
    let watching = DeskGroup {
        asset: asset(),
        paused: false,
        rows: vec![row(1, DeskState::Watching, DeskLink::Chart)],
    };
    let header = group(&watching, &Actions::new()).header;
    assert_eq!(header.label, "WINZ26 · Renko 10");
    assert_eq!(header.count, "1");
    assert_eq!(header.toggle, Toggle::Pause);
    assert_eq!(header.send, (7, Command::PauseAsset(asset())));
    assert_eq!(header.hover, "pause every strategy on WINZ26 · Renko 10");

    let paused = DeskGroup {
        paused: true,
        ..watching
    };
    assert_eq!(
        group(&paused, &Actions::new()).header.send,
        (7, Command::ResumeAsset(asset()))
    );
}

#[test]
fn a_line_says_its_state_link_and_action_and_offers_its_toggle() {
    let drawn = DeskLink::Drawing {
        drawing: DrawingId(4),
        name: Some("zone-1".to_owned()),
    };
    let watching = line(&row(1, DeskState::Watching, drawn), "a", None);
    assert_eq!(watching.state, ("WATCHING", Ink::Buy));
    assert_eq!(watching.link, "zone-1");
    assert_eq!(watching.action, ("alarm", Ink::Violet));
    let pause = (7, Command::Pause(InstanceRef::Script(1)));
    assert_eq!(watching.toggle, Some((Toggle::Pause, pause)));
    assert_eq!(
        watching.remove,
        (7, Command::Remove(InstanceRef::Script(1)))
    );

    let paused = line(&row(1, DeskState::Paused, DeskLink::Chart), "a", None);
    assert_eq!(paused.state, ("PAUSED", Ink::Muted));
    assert_eq!(paused.link, "chart");
    let resume = (7, Command::Resume(InstanceRef::Script(1)));
    assert_eq!(paused.toggle, Some((Toggle::Resume, resume)));

    let reason = "the chart closed".to_owned();
    let ended = line(
        &row(1, DeskState::Ended { reason }, DeskLink::Chart),
        "a",
        None,
    );
    assert_eq!(ended.state, ("ENDED", Ink::Sell));
    assert_eq!(ended.toggle, None, "an ended instance arms from its window");

    let unnamed = DeskLink::Drawing {
        drawing: DrawingId(4),
        name: None,
    };
    assert_eq!(link(&unnamed), "drawing 4");
}

#[test]
fn a_page_word_opens_that_page_and_any_other_the_summary() {
    assert_eq!(Page::parse(" code "), Page::Code);
    assert_eq!(Page::parse("History"), Page::History);
    assert_eq!(Page::parse("nonsense"), Page::Summary);
}

#[test]
fn the_summary_lists_where_action_inputs_asset_and_fires_today() {
    let window = window(DeskState::Watching, Some("//@version=6"), vec![]);
    assert_eq!(window.title(), "renko_poc_flip.js");
    assert!(window.readable());
    assert_eq!(window.description(), "flip");
    assert_eq!(window.code(), Some("//@version=6"));
    assert_eq!(window.save_name, "renko_poc_flip copy");
    let words = |name: &str, value: &str| (name.to_owned(), value.to_owned());
    assert_eq!(
        window.summary(),
        [
            words("Where", "range 100–110"),
            words("Action", "alarm · sell"),
            words("Min POC gap", "2"),
            words("Asset and bar", "WINZ26 · Renko 10"),
            words("Fires today", "9"),
        ]
    );
}

#[test]
fn history_places_each_fire_along_the_loaded_bars() {
    let fired = window(DeskState::Watching, None, vec![2, 5, 10]);
    let (caption, marks) = fired.history();
    assert_eq!(
        caption,
        "3 fires on the loaded bars; the strip ends at the last fire"
    );
    assert_eq!(marks, [0.2, 0.5, 1.0]);
    let none = window(DeskState::Watching, None, vec![]);
    assert_eq!(none.history().1, Vec::<f32>::new());
}

#[test]
fn only_an_ended_instance_arms_and_only_a_script_saves() {
    let watching = window(DeskState::Watching, None, vec![]);
    assert!(!watching.arms());
    assert!(!watching.saves(), "a drawn preset has no script");
    let reason = "stopped".to_owned();
    let ended = window(DeskState::Ended { reason }, Some("src"), vec![]);
    assert!(ended.arms());
    assert!(ended.saves());
    let id = InstanceRef::Script(3);
    assert_eq!(ended.arm(), (7, Command::Arm(id)));
    assert_eq!(ended.duplicate(), (7, Command::Duplicate(id)));
    let name = "renko_poc_flip copy".to_owned();
    let save = Command::SaveAs { instance: id, name };
    assert_eq!(ended.save_as(), (7, save));

    let mut forgotten = ended;
    forgotten.forget();
    assert!(forgotten.detail().is_none() && !forgotten.arms());
    forgotten.detail = Some(Err("gone".into()));
    assert!(!forgotten.readable());
    assert_eq!(forgotten.description(), "gone");
    assert_eq!(forgotten.title(), "Strategy");
}

#[test]
fn a_window_reads_again_once_its_listed_row_moves_on() {
    let mut window = window(DeskState::Watching, None, vec![]);
    let listed = row(3, DeskState::Watching, DeskLink::Chart);
    assert!(
        !window.stale(Some(&listed)),
        "the row it read is still listed"
    );

    let reason = "fired once".to_owned();
    let ended = row(3, DeskState::Ended { reason }, DeskLink::Chart);
    assert!(window.stale(Some(&ended)), "it ended on its own");
    assert!(window.stale(None), "another caller removed it");

    window.detail = Some(Err("gone".into()));
    assert!(
        !window.stale(None),
        "a refusal stands while nothing is listed"
    );
    assert!(window.stale(Some(&listed)), "it is listed again");
    window.forget();
    assert!(window.stale(Some(&listed)), "never read");
}

#[test]
fn strategy_rail_shows_action_quantity_and_protection() {
    let order = |quantity, stop: i64, gain: i64| {
        let order = SignalOrder {
            quantity,
            stop: Decimal::from(stop),
            gain: Decimal::from(gain),
        };
        Some((1, SignalAction::Order(order)))
    };
    let watching = row(1, DeskState::Watching, DeskLink::Chart);

    let alarm = line(&watching, "a", Some((1, SignalAction::Alarm)));
    assert_eq!(alarm.action, ("alarm", Ink::Violet));
    assert_eq!(alarm.chip, "alarm");
    let draft = alarm.draft.expect("a script row edits its action");
    assert!(
        !draft.order && draft.ticket,
        "an alarm drafts a ticket-sized order"
    );

    let ordering = DeskRow {
        action: DeskAction::Order,
        ..watching.clone()
    };
    let fixed = line(
        &ordering,
        "a",
        order(OrderQuantity::Fixed(Decimal::from(3)), 0, 0),
    );
    assert_eq!(fixed.action, ("order", Ink::Accent));
    assert_eq!(fixed.chip, "order · 3 ct · —", "no leg either side");

    let ticket = line(&ordering, "a", order(OrderQuantity::Ticket, 100, 200));
    assert_eq!(ticket.chip, "order · Ticket · SL 100 / TP 200");
    let stop_only = line(&ordering, "a", order(OrderQuantity::Ticket, 100, 0));
    assert_eq!(stop_only.chip, "order · Ticket · SL 100");

    let drawn = DeskRow {
        id: InstanceRef::Drawing {
            pane_id: 1,
            drawing: DrawingId(4),
            id: 2,
        },
        ..ordering
    };
    let preset = line(&drawn, "a", None);
    assert_eq!(
        (preset.chip.as_str(), preset.draft),
        ("order", None),
        "its preset decides"
    );
}

#[test]
fn the_action_chip_sends_one_set_action_or_says_what_is_missing() {
    let mut draft = ActionDraft::of(7, 3, SignalAction::Alarm);
    let labels = draft.fields().map(|(label, _)| label);
    assert_eq!(labels, ["quantity", "stop", "gain"]);
    let set = |action| {
        let id = InstanceRef::Script(3);
        (7, Command::SetAction { id, action })
    };
    assert_eq!(draft.sent(), Ok(set(SignalAction::Alarm)));

    *draft.switches()[0].1 = true;
    *draft.fields()[1].1 = " 100 ".to_owned();
    let ticket = SignalOrder {
        quantity: OrderQuantity::Ticket,
        stop: Decimal::from(100),
        gain: Decimal::ZERO,
    };
    assert_eq!(draft.sent(), Ok(set(SignalAction::Order(ticket))));
    assert_eq!(
        ActionDraft::of(7, 3, SignalAction::Order(ticket)).stop,
        "100"
    );

    draft.ticket = false;
    let missing = draft.sent().expect_err("no quantity typed");
    assert!(missing.message().contains("quantity"), "{missing}");
    draft.quantity = "two".to_owned();
    let refused = draft.sent().expect_err("not a number");
    assert!(refused.message().contains("`two`"), "{refused}");
}

#[test]
fn the_tab_says_arming_does_not_survive_a_restart() {
    let armed = DeskGroup {
        asset: asset(),
        paused: false,
        rows: vec![row(1, DeskState::Watching, DeskLink::Chart)],
    };
    let armed = rail(&[armed], &Actions::new());
    for (row, groups) in [("none armed", Vec::new()), ("one armed", armed)] {
        let said = note(&groups);
        assert!(
            said.contains("until Quantick closes: arm again after a restart"),
            "{row}: {said}"
        );
    }
}

mod replay {
    use std::cell::{Cell, RefCell};

    use quantick_engine::Bar;
    use quantick_indicators::javascript::fake::{FAKE_RUNTIME, STEADY};
    use quantick_indicators::script_runtime::{Script as Loaded, ScriptFault, ScriptLimits};
    use quantick_session::script_strategies::ScriptRuntime;
    use quantick_strategy::script::{
        ArmSpec, HistoryBar, ReplayingHistory, ResolvedPlacement, Script,
    };
    use serde_json::Value;

    use super::*;

    thread_local! {
        static HELD: RefCell<Vec<Box<dyn FnOnce() + Send>>> = RefCell::new(Vec::new());
        static CALLS: Cell<usize> = const { Cell::new(0) };
    }

    /// The fake engine, holding each detached job until [`run_held`] and
    /// counting the calls its scripts take.
    struct Held;

    static HELD_RUNTIME: Held = Held;

    struct Counted(Box<dyn Loaded>);

    impl Loaded for Counted {
        fn call(&mut self, hook: &str, input: &Value, fuel: u64) -> Result<Value, ScriptFault> {
            CALLS.with(|calls| calls.set(calls.get() + 1));
            self.0.call(hook, input, fuel)
        }
    }

    impl ScriptRuntime for Held {
        fn load(&self, source: &str, limits: ScriptLimits) -> Result<Box<dyn Loaded>, ScriptFault> {
            Ok(Box::new(Counted(FAKE_RUNTIME.load(source, limits)?)))
        }

        fn detach(&self, job: Box<dyn FnOnce() + Send>) {
            HELD.with(|held| held.borrow_mut().push(job));
        }
    }

    fn run_held() {
        for job in HELD.with(|held| std::mem::take(&mut *held.borrow_mut())) {
            job();
        }
    }

    fn calls() -> usize {
        CALLS.with(Cell::get)
    }

    /// `count` bars, up when `up(slot)`: `steady` fires on each up bar.
    fn bars(count: i64, up: impl Fn(i64) -> bool) -> Vec<HistoryBar> {
        (0..count)
            .map(|slot| {
                let (open, close) = if up(slot) { (100, 101) } else { (101, 100) };
                let (open, close) = (Decimal::from(open), Decimal::from(close));
                let t = 1_700_000_000_000 + slot * 1_000;
                HistoryBar {
                    bar: Bar {
                        open_time: t,
                        close_time: t + 999,
                        open,
                        high: open.max(close),
                        low: open.min(close),
                        close,
                        buy_volume: Decimal::ONE,
                        sell_volume: Decimal::ONE,
                        trade_count: 2,
                    },
                    poc: None,
                    placement: Some((ResolvedPlacement::Anywhere, true)),
                }
            })
            .collect()
    }

    fn replaying(bars: Vec<HistoryBar>) -> DeskHistory {
        let script = Script::open("steady.js", STEADY.source, Some(&HELD_RUNTIME)).unwrap();
        let spec = ArmSpec::<DrawingId>::alarm(Side::Buy);
        DeskHistory::Replaying(ReplayingHistory::start(&script, spec, bars))
    }

    fn listed(state: DeskState) -> [DeskGroup<DrawingId>; 1] {
        [DeskGroup {
            asset: asset(),
            paused: false,
            rows: vec![row(3, state, DeskLink::Chart)],
        }]
    }

    fn no_reread(
        _: u64,
        _: InstanceRef<DrawingId>,
    ) -> Result<StrategyDetail<DrawingId>, ControlError> {
        panic!("the row did not move: no re-read")
    }

    #[test]
    fn history_reads_loading_until_its_replay_lands() {
        let mut window = window_on(DeskState::Watching, None, replaying(bars(4, |_| true)));
        window.read(&listed(DeskState::Watching), no_reread);
        assert!(window.loading());
        assert_eq!(window.history(), (LOADING_HISTORY.to_owned(), Vec::new()));

        run_held();
        window.read(&listed(DeskState::Watching), no_reread);
        assert!(!window.loading());
        assert_eq!(window.history().1, [0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0]);
    }

    #[test]
    fn a_moving_row_keeps_the_running_replay_and_reads_again_once_it_lands() {
        let mut window = window_on(DeskState::Watching, None, replaying(bars(4, |_| true)));
        // The row moved: the re-read's own replay is dropped, the first kept.
        let paused = listed(DeskState::Paused);
        window.read(&paused, |_, _| {
            Ok(
                window_on(DeskState::Paused, None, replaying(bars(5, |_| true)))
                    .detail
                    .unwrap()
                    .unwrap(),
            )
        });
        run_held();
        // The kept replay landed: the window reads again, its markers stay
        // shown while that replay runs, and the newer one then lands.
        let mut reads = 0;
        window.read(&paused, |_, _| {
            reads += 1;
            Ok(
                window_on(DeskState::Paused, None, replaying(bars(5, |_| true)))
                    .detail
                    .unwrap()
                    .unwrap(),
            )
        });
        assert_eq!(reads, 1, "owed once the kept replay landed");
        assert!(window.loading());
        assert_eq!(window.history().1.len(), 4, "the landed markers stay");
        run_held();
        window.read(&paused, no_reread);
        assert_eq!(window.history().1.len(), 5);
    }

    #[test]
    fn closing_the_window_stops_its_replay() {
        let window = window_on(DeskState::Watching, None, replaying(bars(4, |_| true)));
        let kept = window.clone();
        drop(window);
        drop(kept);
        let before = calls();
        run_held();
        assert_eq!(
            calls(),
            before,
            "the replay ran nothing once the window closed"
        );
    }
}
