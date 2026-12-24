//! A chart order goes out when the button is released, never by a drag: the
//! whole window, driven by pointer events, against the simulator's own book.
//! The press fixes side, kind, price and size, and the release sends exactly
//! those or nothing: a market that reached the price, a changed size, a drag,
//! Escape or a key let go in between each send none.
use super::*;
use quantick_control_handlers::home_tab::show_home;
use quantick_engine::Side;
use quantick_paper::desk::{ArmedPlacement, CmdEntryKind};
use quantick_trading::EntryKind;

#[path = "stray_press_independent_tests.rs"]
mod stray_press;

const NONE: egui::Modifiers = egui::Modifiers::NONE;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Entry {
    ShiftBuy,
    AltSell,
    ArmedBuy,
    ArmedSell,
}
use Entry::*;
const ALL: [Entry; 4] = [ShiftBuy, AltSell, ArmedBuy, ArmedSell];

impl Entry {
    fn keys(self) -> egui::Modifiers {
        match self {
            ShiftBuy => egui::Modifiers::SHIFT,
            AltSell => egui::Modifiers::ALT,
            ArmedBuy | ArmedSell => NONE,
        }
    }
    fn side(self) -> Side {
        match self {
            ShiftBuy | ArmedBuy => Side::Buy,
            AltSell | ArmedSell => Side::Sell,
        }
    }
    fn armed(self) -> bool {
        matches!(self, ArmedBuy | ArmedSell)
    }
}

struct Rig {
    h: AppHarness,
    entry: Entry,
    keys: egui::Modifiers,
    at: egui::Pos2,
    pane: PaneSide,
}

fn stamp(keys: egui::Modifiers, events: Vec<egui::Event>) -> Vec<egui::Event> {
    let stamped = events.into_iter().map(|event| match event {
        egui::Event::PointerButton {
            pos,
            button,
            pressed,
            ..
        } => egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: keys,
        },
        other => other,
    });
    std::iter::once(egui::Event::ModifiersChanged(keys))
        .chain(stamped)
        .collect()
}

fn moved(at: egui::Pos2) -> egui::Event {
    egui::Event::PointerMoved(at)
}

impl Rig {
    /// The candles alone, the last print at 100 and the pane showing 98 to 104.
    fn new(entry: Entry) -> Self {
        let h = canvas_harness();
        Self::on(h, entry, PaneSide::Flow)
    }
    fn on(h: AppHarness, entry: Entry, pane: PaneSide) -> Self {
        Self::ticking(h, entry, pane, true)
    }
    /// A tick of 1, some sixty pixels here: the order rests off the pointer.
    fn coarse(entry: Entry) -> Self {
        Self::ticking(canvas_harness(), entry, PaneSide::Flow, false)
    }
    fn ticking(mut h: AppHarness, entry: Entry, pane: PaneSide, fine: bool) -> Self {
        h.run_steps(3);
        let app = h.state_mut();
        if fine {
            // The history's last print is a whole 100, the only one the account reads.
            let held = app.active_tab_mut().paper.account_mut();
            let account: &mut quantick_paper::account::PaperAccount =
                std::borrow::BorrowMut::borrow_mut(held);
            account.observe_precision(&trade(1));
        }
        app.active_tab_mut()
            .pane_mut(pane)
            .price_view
            .set_manual_range(98.0, 104.0);
        app.active_tab_mut().paper.desk.ticket.qty_text = "3".to_owned();
        h.run_steps(2);
        let area = h
            .state()
            .active_tab()
            .pane(pane)
            .frame
            .chart_area
            .unwrap()
            .egui();
        // Above the market: a buy is a stop there and a sell a limit.
        let y = price_y(h.state(), pane, 102.5);
        let at = egui::pos2(area.left() + area.width() * 0.4, y);
        let mut rig = Self {
            h,
            entry,
            keys: entry.keys(),
            at,
            pane,
        };
        rig.arm();
        rig.go(vec![moved(at)]);
        rig.go(vec![]);
        assert_eq!(rig.orders(), vec![], "nothing before the press");
        let tick = if fine { 0.1 } else { 1.0 };
        assert_eq!(rig.tick(), tick, "the tick of the rig");
        rig
    }
    fn arm(&mut self) {
        let (side, armed) = (self.entry.side(), self.entry.armed());
        let kind = if side == Side::Buy {
            EntryKind::Stop
        } else {
            EntryKind::Limit
        };
        self.h.state_mut().active_tab_mut().paper.desk.armed =
            armed.then_some(ArmedPlacement { side, kind });
    }
    fn go(&mut self, events: Vec<egui::Event>) {
        let events = stamp(self.keys, events);
        step_events(&mut self.h, events);
    }
    fn wait(&mut self, frames: usize) {
        for _ in 0..frames {
            self.go(vec![]);
        }
    }
    fn down(&mut self) {
        let at = self.at;
        self.go(vec![pointer_button(at, true)]);
    }
    fn up(&mut self) {
        let at = self.at;
        self.up_at(at);
    }
    fn up_at(&mut self, at: egui::Pos2) {
        self.go(vec![moved(at), pointer_button(at, false)]);
        self.wait(3);
    }
    fn orders(&self) -> Vec<(Side, EntryKind, f64, f64)> {
        let paper = &self.h.state().active_tab().paper;
        let position = paper.account().venue().position();
        assert!(position.is_none(), "no order may have filled");
        paper
            .working_orders()
            .iter()
            .map(|order| {
                (
                    order.side,
                    order.kind,
                    f64::try_from(order.price.unwrap()).unwrap(),
                    f64::try_from(order.quantity).unwrap(),
                )
            })
            .collect()
    }
    fn label(&self) -> Option<f64> {
        let aim = self.h.state().active_tab().paper.desk.gesture.cmd_preview?;
        Some(f64::try_from(aim.price).unwrap())
    }
    fn axis_at(&self, at: egui::Pos2) -> f64 {
        let pane = self.h.state().active_tab().pane(self.pane);
        let chart = pane.frame.chart_area.unwrap().egui();
        let (lo, hi) = pane.price_view.resolve(pane.frame.auto_range.unwrap());
        PriceScale::from_range(lo, hi, chart.top(), chart.bottom()).price_at(at.y)
    }
    fn view(&self) -> ((f64, f64), f32) {
        let pane = self.h.state().active_tab().pane(self.pane);
        let range = pane.price_view.resolve(pane.frame.auto_range.unwrap());
        (range, pane.model.viewport.right_edge_bar(pane.slots()))
    }
    fn tick(&self) -> f64 {
        f64::try_from(self.h.state().active_tab().paper.account().tick()).unwrap()
    }
    fn snapped(&self, price: f64) -> f64 {
        let account = self.h.state().active_tab().paper.account();
        f64::try_from(account.snap(price)).unwrap()
    }
    /// Exactly one order of the entry's side and the ticket's size, on the tick
    /// of `price`.
    fn one_at(&self, price: f64, what: &str) {
        let orders = self.orders();
        assert_eq!(orders.len(), 1, "{:?} {what}: {orders:?}", self.entry);
        let (side, kind, sent, quantity) = orders[0];
        let pressed = (self.entry.side(), self.kind(), 3.0);
        assert_eq!((side, kind, quantity), pressed, "{:?} {what}", self.entry);
        let wanted = self.snapped(price);
        assert_eq!(sent, wanted, "{:?} {what}: the price", self.entry);
    }
    fn toast(&self) -> String {
        let toast = self.h.state().surfaces.toast.model_state.message();
        format!("{toast:?}")
    }
    /// Nothing was sent, and the window says why.
    fn refused(&self, why: &str, what: &str) {
        self.none(what);
        let toast = self.toast();
        assert!(
            toast.contains("nothing sent") && toast.contains(why),
            "{:?} {what}: the message is {toast}",
            self.entry
        );
    }
    /// The kind the entry shows above the market, where every case presses.
    fn kind(&self) -> EntryKind {
        match self.entry.side() {
            Side::Buy => EntryKind::Stop,
            Side::Sell => EntryKind::Limit,
        }
    }
    fn offsets(&mut self, stop: &str, target: &str) {
        let ticket = &mut self.h.state_mut().active_tab_mut().paper.desk.ticket;
        ticket.stop_offset_text = stop.to_owned();
        ticket.profit_offset_text = target.to_owned();
    }
    /// The one order, its stop and target `stop` and `target` from its price.
    fn bracketed(&self, pressed: f64, stop: i64, target: i64, what: &str) {
        self.one_at(pressed, what);
        let order = &self.h.state().active_tab().paper.working_orders()[0];
        let price = order.price.unwrap();
        let away = match self.entry.side() {
            Side::Buy => Decimal::ONE,
            Side::Sell => -Decimal::ONE,
        };
        let stop = price - away * Decimal::from(stop);
        let target = price + away * Decimal::from(target);
        let wanted = quantick_trading::Bracket::whole(Some(stop), Some(target));
        assert_eq!(order.bracket, wanted, "{:?} {what}", self.entry);
    }
    fn ask_kind(&mut self, kind: CmdEntryKind) {
        let paper = &mut self.h.state_mut().active_tab_mut().paper;
        let mut settings = paper.cmd_trading();
        settings.kind = kind;
        paper.set_cmd_trading(settings);
    }
    /// The kind settings that allow, and do not allow, the kind pressed.
    fn kinds(&self) -> [CmdEntryKind; 2] {
        match self.kind() {
            EntryKind::Stop => [CmdEntryKind::Stop, CmdEntryKind::Limit],
            _ => [CmdEntryKind::Limit, CmdEntryKind::Stop],
        }
    }
    fn none(&self, what: &str) {
        assert_eq!(self.orders(), vec![], "{:?} {what}", self.entry);
    }
    /// A clean click afterwards still works: the case above proved a refusal,
    /// not a dead chart.
    fn alive(&mut self, what: &str) {
        self.keys = self.entry.keys();
        self.arm();
        self.h.input_mut().focused = true;
        let at = self.at;
        self.go(vec![moved(at)]);
        self.wait(1);
        self.down();
        self.up();
        assert_eq!(
            self.orders().len(),
            1,
            "{:?} {what}: click after",
            self.entry
        );
    }
    fn prints(&mut self, from: u64, count: u64, price: i64) {
        for id in from..from + count {
            let mut print = trade(id);
            print.price = Decimal::from(price);
            let app = self.h.state_mut();
            app.active_tab_mut()
                .ingest_live_trade_at(&print, print.timestamp_ms);
        }
    }
}

/// Run `case` for every entry and report every failing one, not the first.
fn each(case: impl Fn(Entry) + std::panic::RefUnwindSafe) {
    let bad: Vec<_> = ALL
        .into_iter()
        .filter(|entry| std::panic::catch_unwind(|| case(*entry)).is_err())
        .collect();
    assert!(bad.is_empty(), "failing entries: {bad:?}");
}

#[test]
fn a_click_sends_one_order_on_the_release_at_the_price_shown() {
    each(|entry| {
        let mut rig = Rig::new(entry);
        if !entry.armed() {
            assert!(rig.label().is_some(), "{entry:?} the aim shows a price");
        }
        rig.down();
        rig.none("on the press");
        rig.wait(5);
        rig.none("while held");
        // Three pixels is still a click; the price is the press's.
        let end = rig.at + egui::vec2(0.0, 3.0);
        let shown = rig.axis_at(rig.at);
        rig.up_at(end);
        rig.one_at(shown, "click");
        rig.wait(10);
        rig.one_at(shown, "ten frames later");
    });
}

#[test]
fn a_click_held_for_seconds_with_a_small_shake_holds_the_chart_still() {
    each(|entry| {
        let mut rig = Rig::new(entry);
        let before = rig.view();
        rig.down();
        for step in 0..120 {
            let dy = if step % 2 == 0 { 3.0 } else { -3.0 };
            let at = rig.at + egui::vec2(dy, dy);
            rig.go(vec![moved(at)]);
        }
        rig.go(vec![moved(rig.at + egui::vec2(4.0, 4.0))]);
        assert_eq!(
            rig.view(),
            before,
            "{entry:?} the chart moved under a press"
        );
        let end = rig.at + egui::vec2(4.0, 4.0);
        let shown = rig.axis_at(rig.at);
        rig.up_at(end);
        rig.one_at(shown, "long hold");
    });
}

#[test]
fn a_drag_past_a_click_sends_nothing_and_pans() {
    each(|entry| {
        for pixels in [7.0, 10.0, 200.0] {
            for frames in [1, 20] {
                for back in [false, true] {
                    let mut rig = Rig::new(entry);
                    let before = rig.view();
                    rig.down();
                    for frame in 1..=frames {
                        let part = pixels * frame as f32 / frames as f32;
                        let at = rig.at + egui::vec2(0.0, part);
                        rig.go(vec![moved(at)]);
                    }
                    let panned = rig.view() != before;
                    let what = format!("{pixels} px in {frames}, back {back}");
                    if pixels > 100.0 {
                        assert!(panned, "{entry:?} {what} pans");
                    }
                    let end = rig.at + egui::vec2(0.0, if back { 0.0 } else { pixels });
                    rig.up_at(end);
                    rig.none(&what);
                    assert_eq!(
                        rig.h.state().active_tab().paper.desk.armed.is_some(),
                        entry.armed(),
                        "a drag leaves the ticket armed"
                    );
                }
            }
        }
    });
}

#[test]
fn three_and_six_pixels_are_a_click() {
    each(|entry| {
        for pixels in [3.0, 6.0] {
            let mut rig = Rig::new(entry);
            rig.at = rig.at.round();
            rig.go(vec![moved(rig.at)]);
            rig.down();
            let end = rig.at + egui::vec2(0.0, pixels);
            let shown = rig.axis_at(rig.at);
            rig.up_at(end);
            rig.one_at(shown, &format!("{pixels} px"));
        }
    });
}

#[test]
fn a_whole_gesture_inside_one_frame_is_read_as_the_hand_made_it() {
    each(|entry| {
        for (what, path, sends) in [
            ("click", vec![0.0], 1),
            ("away", vec![0.0, 200.0], 0),
            ("away and back", vec![0.0, 200.0, 0.0], 0),
        ] {
            let mut rig = Rig::new(entry);
            let mut events = vec![pointer_button(rig.at, true)];
            events.extend(path.iter().map(|dy| moved(rig.at + egui::vec2(0.0, *dy))));
            let end = rig.at + egui::vec2(0.0, *path.last().unwrap());
            events.push(pointer_button(end, false));
            rig.go(events);
            rig.wait(3);
            assert_eq!(rig.orders().len(), sends, "{entry:?} {what}");
        }
        // Down in one frame; away, back and up in the next.
        let mut rig = Rig::new(entry);
        rig.down();
        let at = rig.at;
        let far = at + egui::vec2(150.0, 0.0);
        rig.go(vec![moved(far), moved(at), pointer_button(at, false)]);
        rig.wait(3);
        rig.none("away and back with the release");
    });
}

#[test]
fn the_pressed_price_is_sent_when_the_market_moves_away_under_the_press() {
    each(|entry| {
        for auto in [false, true] {
            let mut rig = Rig::new(entry);
            let mut price = 102.5;
            if auto {
                // The key comes once the axis has settled, or the aim would
                // still carry the price of the old one.
                rig.keys = NONE;
                let tab = rig.h.state_mut().active_tab_mut();
                tab.flow_pane.price_view.reset();
                rig.wait(10);
                price = 101.5;
                rig.at.y = price_y(rig.h.state(), PaneSide::Flow, price);
                rig.go(vec![moved(rig.at)]);
                rig.keys = entry.keys();
                rig.wait(2);
            }
            if !entry.armed() {
                assert_eq!(rig.label(), Some(price), "{entry:?} auto {auto}: before");
            }
            let pressed = rig.axis_at(rig.at);
            rig.down();
            // Away from the price, so the order can still rest.
            rig.prints(1_000, 30, 95);
            rig.wait(10);
            if !entry.armed() {
                assert_eq!(rig.label(), Some(price), "{entry:?} auto {auto}: held");
            }
            rig.prints(2_000, 1, 94);
            rig.up();
            rig.one_at(pressed, &format!("market moved, auto {auto}"));
        }
    });
}

#[test]
fn an_axis_reframed_under_the_press_changes_no_price() {
    // Not the hand: a named call or a shortcut reframes the axis mid-press.
    each(|entry| {
        for frames_between in [0, 3] {
            let mut rig = Rig::new(entry);
            let pressed = rig.axis_at(rig.at);
            rig.down();
            let tab = rig.h.state_mut().active_tab_mut();
            tab.flow_pane.price_view.set_manual_range(96.0, 108.0);
            rig.wait(frames_between);
            rig.up();
            rig.one_at(pressed, &format!("reframed, {frames_between} frames"));

            let mut rig = Rig::new(entry);
            rig.down();
            let tab = rig.h.state_mut().active_tab_mut();
            tab.flow_pane.price_view.set_manual_range(200.0, 210.0);
            rig.wait(frames_between);
            rig.up();
            rig.none("the price left the screen");
        }
    });
}

#[test]
fn a_market_that_reached_the_price_under_the_press_sends_nothing_and_says_so() {
    each(|entry| {
        for back in [false, true] {
            // 102.5 is pressed: the market goes past it, and maybe returns.
            let mut rig = Rig::new(entry);
            rig.down();
            rig.prints(1_000, 5, 104);
            rig.wait(1);
            if back {
                rig.prints(1_100, 5, 100);
                rig.wait(3);
            }
            rig.up();
            rig.refused("reached", &format!("crossed, back {back}"));
            // Nothing was left waiting for the market.
            rig.prints(1_200, 5, 100);
            rig.wait(5);
            rig.none("later");
            rig.alive("after a crossing");

            // In the release's own frame, which no earlier frame showed.
            let mut rig = Rig::new(entry);
            rig.down();
            rig.wait(2);
            rig.prints(1_000, 1, 104);
            rig.up();
            rig.refused("reached", "crossed with the release");
        }
    });
}

#[test]
fn a_crossing_no_frame_saw_still_sends_the_pressed_order() {
    // The accepted limit: the market is back on the pressed side, so the order
    // is the one the label shows and it can rest.
    each(|entry| {
        let mut rig = Rig::new(entry);
        let pressed = rig.axis_at(rig.at);
        rig.down();
        rig.wait(2);
        rig.prints(1_000, 1, 104);
        rig.prints(1_001, 1, 100);
        rig.wait(1);
        rig.up();
        rig.one_at(pressed, "both prints inside one frame");
    });
}

#[test]
fn a_kind_the_setting_no_longer_allows_sends_nothing_and_says_so() {
    for entry in [ShiftBuy, AltSell] {
        for back in [false, true] {
            let mut rig = Rig::new(entry);
            let [_, other] = rig.kinds();
            rig.down();
            rig.ask_kind(other);
            rig.wait(2);
            if back {
                rig.ask_kind(CmdEntryKind::Auto);
                rig.wait(2);
            }
            rig.up();
            rig.refused("", &format!("the other kind asked for, back {back}"));
        }
        // Changed in the release's own frame.
        let mut rig = Rig::new(entry);
        let [_, other] = rig.kinds();
        rig.down();
        rig.wait(2);
        rig.ask_kind(other);
        rig.up();
        rig.refused("", "the other kind asked for with the release");
        // A setting that still allows the pressed kind changes nothing.
        let mut rig = Rig::new(entry);
        let [same, _] = rig.kinds();
        let pressed = rig.axis_at(rig.at);
        rig.down();
        rig.ask_kind(same);
        rig.wait(2);
        rig.up();
        rig.one_at(pressed, "the pressed kind asked for");
    }
    for entry in [ArmedBuy, ArmedSell] {
        // Another armed kind is another ticket: neither goes.
        let mut rig = Rig::new(entry);
        rig.down();
        let kind = match rig.kind() {
            EntryKind::Stop => EntryKind::Limit,
            _ => EntryKind::Stop,
        };
        let side = entry.side();
        rig.h.state_mut().active_tab_mut().paper.desk.armed = Some(ArmedPlacement { side, kind });
        rig.wait(1);
        rig.up();
        rig.none("the other kind armed under the press");
    }
}

#[test]
fn a_stop_or_target_changed_under_a_key_press_goes_as_last_shown_or_not_at_all() {
    for entry in [ShiftBuy, AltSell] {
        for (what, stop, target) in [("stop", 2, 2), ("target", 1, 3), ("both", 2, 3)] {
            let texts = (stop.to_string(), target.to_string());
            // Seen in a held frame: the label and the order carry the new ones.
            let mut rig = Rig::new(entry);
            rig.offsets("1", "2");
            rig.wait(2);
            let pressed = rig.axis_at(rig.at);
            rig.down();
            rig.offsets(&texts.0, &texts.1);
            rig.wait(1);
            let label = rig.h.state().active_tab().paper.desk.gesture.cmd_preview;
            let label = label.expect("the label stays").bracket;
            rig.up();
            rig.bracketed(pressed, stop, target, what);
            let order = &rig.h.state().active_tab().paper.working_orders()[0];
            assert_eq!(order.bracket, label, "{entry:?} {what}: label and order");

            // In the release's own frame no label showed it.
            let mut rig = Rig::new(entry);
            rig.offsets("1", "2");
            rig.wait(2);
            rig.down();
            rig.wait(1);
            rig.offsets(&texts.0, &texts.1);
            rig.up();
            rig.refused("", &format!("{what} changed with the release"));
        }
    }
}

#[test]
fn a_stop_or_target_changed_under_an_armed_press_sends_nothing() {
    for entry in [ArmedBuy, ArmedSell] {
        for (what, stop, target) in [("stop", "2", "2"), ("target", "1", "3")] {
            for held in [0, 2] {
                let mut rig = Rig::new(entry);
                rig.offsets("1", "2");
                rig.wait(2);
                rig.down();
                rig.wait(1);
                rig.offsets(stop, target);
                rig.wait(held);
                rig.up();
                rig.none(&format!("{what} changed, {held} frames held"));
            }
            let mut rig = Rig::new(entry);
            rig.offsets("1", "2");
            rig.wait(2);
            rig.down();
            rig.offsets(stop, target);
            rig.wait(1);
            rig.offsets("1", "2");
            rig.wait(1);
            rig.up();
            rig.none(&format!("{what} changed and back"));
        }
    }
}

#[test]
fn a_click_in_one_frame_sends_only_what_the_last_label_showed() {
    let click = |at| {
        vec![
            moved(at),
            pointer_button(at, true),
            pointer_button(at, false),
        ]
    };
    each(|entry| {
        // The label showed exactly this order; an armed ticket needs no label.
        let mut rig = Rig::new(entry);
        rig.offsets("1", "2");
        rig.wait(2);
        let (at, pressed) = (rig.at, rig.axis_at(rig.at));
        rig.go(click(at));
        rig.wait(3);
        rig.bracketed(pressed, 1, 2, "shown before the click");
        if entry.armed() {
            // Clicked where the pointer had not been: still the armed ticket's.
            let mut rig = Rig::new(entry);
            rig.at.y = price_y(rig.h.state(), PaneSide::Flow, 103.0);
            let (at, pressed) = (rig.at, rig.axis_at(rig.at));
            rig.go(click(at));
            rig.wait(3);
            rig.one_at(pressed, "armed, at a new place");
            return;
        }
        let mut rig = Rig::new(entry);
        let at = egui::pos2(rig.at.x, price_y(rig.h.state(), PaneSide::Flow, 103.0));
        rig.go(click(at));
        rig.wait(3);
        rig.refused("", "at a price no label showed");

        let mut rig = Rig::new(entry);
        rig.keys = NONE;
        rig.wait(2);
        rig.keys = entry.keys();
        let at = rig.at;
        rig.go(click(at));
        rig.wait(3);
        rig.none("the key came with the click");

        type Change = fn(&mut Rig);
        let changes: [(&str, Change); 5] = [
            ("size", |rig| {
                let tab = rig.h.state_mut().active_tab_mut();
                tab.paper.desk.ticket.qty_text = "7".to_owned();
            }),
            ("stop", |rig| rig.offsets("2", "2")),
            ("target", |rig| rig.offsets("1", "3")),
            ("kind", |rig| {
                let [_, other] = rig.kinds();
                rig.ask_kind(other);
            }),
            // The same price is now below the market: the kind turns.
            ("market", |rig| rig.prints(1_000, 1, 104)),
        ];
        for (what, change) in changes {
            let mut rig = Rig::new(entry);
            rig.offsets("1", "2");
            rig.wait(2);
            change(&mut rig);
            let at = rig.at;
            rig.go(click(at));
            rig.wait(3);
            rig.none(&format!("{what} changed with the click"));
        }
    });
}

#[test]
fn a_quick_click_over_two_frames_always_goes_through() {
    each(|entry| {
        for key_too in [false, true] {
            // The pointer, and maybe the key, arrive with the press.
            let mut rig = Rig::new(entry);
            if key_too {
                rig.keys = NONE;
                rig.wait(2);
                rig.keys = entry.keys();
            }
            rig.at.y = price_y(rig.h.state(), PaneSide::Flow, 103.0);
            let (at, pressed) = (rig.at, rig.axis_at(rig.at));
            rig.go(vec![moved(at), pointer_button(at, true)]);
            rig.go(vec![pointer_button(at, false)]);
            rig.wait(3);
            rig.one_at(pressed, &format!("two frames, key with it {key_too}"));
        }
    });
}

#[test]
fn the_size_the_lock_trims_to_is_the_one_shown_and_sent() {
    use quantick_paper::trading_lock::{LockHandle, TradingLock};
    each(|entry| {
        let trims = |rig: &mut Rig| {
            let rules = serde_json::json!({ "max_size": { "enabled": true, "contracts": "1" } });
            let rules = serde_json::from_value(rules).expect("rules");
            let handle = LockHandle::new(TradingLock::new(rules, None));
            let app = rig.h.state_mut();
            app.runtime.lock.handle = handle;
        };
        let mut rig = Rig::new(entry);
        trims(&mut rig);
        rig.wait(2);
        let preview = rig.h.state().active_tab().paper.desk.gesture.cmd_preview;
        if !entry.armed() {
            let shown = preview.expect("the aim").quantity;
            assert_eq!(shown, Some(Decimal::ONE), "{entry:?} the label's size");
        }
        rig.down();
        rig.wait(2);
        rig.up();
        let sizes: Vec<_> = rig.orders().iter().map(|order| order.3).collect();
        assert_eq!(sizes, [1.0], "{entry:?} the size sent");

        // The lock starts trimming under the press: another size, no order.
        let mut rig = Rig::new(entry);
        rig.down();
        trims(&mut rig);
        rig.wait(2);
        rig.up();
        rig.refused("size changed", "trimmed under the press");
    });
}

#[test]
fn the_key_let_go_or_pressed_late_sends_nothing() {
    for entry in [ShiftBuy, AltSell] {
        let mut rig = Rig::new(entry);
        rig.down();
        rig.keys = NONE;
        rig.wait(1);
        rig.up();
        rig.none("key up a frame before the button");
        rig.alive("key early");

        let mut rig = Rig::new(entry);
        rig.down();
        rig.keys = NONE;
        rig.up();
        rig.none("key up in the button's frame");

        let mut rig = Rig::new(entry);
        rig.down();
        rig.keys = NONE;
        rig.wait(1);
        rig.keys = entry.keys();
        rig.wait(2);
        rig.up();
        rig.none("key let go and held again");

        let mut rig = Rig::new(entry);
        rig.keys = NONE;
        rig.wait(1);
        rig.down();
        rig.keys = entry.keys();
        rig.wait(2);
        rig.up();
        rig.none("key after the button");

        let mut rig = Rig::new(entry);
        rig.down();
        rig.keys = if entry == ShiftBuy { AltSell } else { ShiftBuy }.keys();
        rig.wait(1);
        rig.up();
        rig.none("the other key at the release");
    }
}

#[test]
fn the_focus_lost_under_the_press_sends_nothing() {
    each(|entry| {
        for keep_key in [false, true] {
            // Gone and back over frames.
            let mut rig = Rig::new(entry);
            rig.down();
            rig.h.input_mut().focused = false;
            if !keep_key {
                rig.keys = NONE;
            }
            rig.go(vec![egui::Event::WindowFocused(false)]);
            rig.wait(2);
            rig.h.input_mut().focused = true;
            rig.keys = entry.keys();
            rig.go(vec![egui::Event::WindowFocused(true)]);
            rig.up();
            rig.none(&format!("focus back, keep key {keep_key}"));
            rig.alive("focus");
        }
        // Released while away.
        let mut rig = Rig::new(entry);
        rig.down();
        rig.h.input_mut().focused = false;
        rig.go(vec![egui::Event::WindowFocused(false)]);
        rig.up();
        rig.none("released unfocused");
        // Gone and back within the release's own frame, as after a minimise.
        let mut rig = Rig::new(entry);
        rig.down();
        let at = rig.at;
        rig.go(vec![
            egui::Event::WindowFocused(false),
            egui::Event::WindowFocused(true),
            pointer_button(at, false),
        ]);
        rig.wait(3);
        rig.none("focus blinked in the release frame");
    });
}

#[test]
fn the_pointer_leaving_the_window_or_the_plot_sends_nothing() {
    each(|entry| {
        let mut rig = Rig::new(entry);
        rig.down();
        rig.go(vec![egui::Event::PointerGone]);
        rig.wait(2);
        rig.up();
        rig.none("left the window and came back");
        rig.alive("window");

        let mut rig = Rig::new(entry);
        rig.down();
        rig.go(vec![egui::Event::PointerGone]);
        rig.wait(2);
        rig.none("left the window, never released");
        // The button came up outside; the next hover must send nothing.
        rig.go(vec![pointer_button(rig.at, false)]);
        rig.wait(2);
        rig.none("release reported late");

        let area = |rig: &Rig| {
            rig.h
                .state()
                .active_tab()
                .flow_pane
                .frame
                .chart_area
                .unwrap()
                .egui()
        };
        for (what, x) in [("gutter", 30.0), ("near gutter", 2.0)] {
            let mut rig = Rig::new(entry);
            let edge = area(&rig).right();
            rig.at.x = edge - 2.0;
            let at = rig.at;
            rig.go(vec![moved(at)]);
            rig.wait(1);
            rig.down();
            rig.up_at(egui::pos2(edge + x, at.y));
            rig.none(what);
        }
    });
}

#[test]
fn a_chart_off_screen_under_the_press_sends_nothing() {
    each(|entry| {
        for frames_away in [1, 4] {
            let mut rig = Rig::new(entry);
            rig.down();
            show_home(rig.h.state_mut().as_window()).unwrap();
            rig.wait(frames_away);
            rig.h.state_mut().apply_tab_action(TabAction::Activate(0));
            rig.wait(1);
            rig.up();
            rig.none(&format!("Home for {frames_away}"));
            rig.alive("Home");

            let mut rig = Rig::new(entry);
            let _ends = open_second_tab_on(&mut rig.h, "ETHUSDT");
            rig.h.state_mut().apply_tab_action(TabAction::Activate(0));
            rig.wait(3);
            rig.arm();
            rig.at.y = price_y(rig.h.state(), PaneSide::Flow, 102.5);
            rig.go(vec![moved(rig.at)]);
            rig.wait(1);
            rig.down();
            rig.h.state_mut().apply_tab_action(TabAction::Activate(1));
            rig.wait(frames_away);
            rig.h.state_mut().apply_tab_action(TabAction::Activate(0));
            rig.wait(1);
            rig.up();
            rig.none(&format!("another tab for {frames_away}"));
            rig.alive("tabs");
        }
        // Released on the other tab.
        let mut rig = Rig::new(entry);
        let _ends = open_second_tab_on(&mut rig.h, "ETHUSDT");
        rig.h.state_mut().apply_tab_action(TabAction::Activate(0));
        rig.wait(3);
        rig.go(vec![moved(rig.at)]);
        rig.down();
        rig.h.state_mut().apply_tab_action(TabAction::Activate(1));
        rig.up();
        rig.none("released on the other tab (that tab)");
        rig.h.state_mut().apply_tab_action(TabAction::Activate(0));
        rig.wait(3);
        rig.none("released on the other tab (this tab)");
    });
}

#[test]
fn a_layout_change_under_the_press_sends_the_pressed_order_or_none() {
    each(|entry| {
        for back in [false, true] {
            let mut rig = Rig::new(entry);
            let pressed = rig.axis_at(rig.at);
            rig.down();
            let tab = rig.h.state_mut().active_tab_mut();
            tab.set_layout(CanvasLayout::TimeAndFlow);
            rig.wait(2);
            if back {
                let tab = rig.h.state_mut().active_tab_mut();
                tab.set_layout(CanvasLayout::Single);
                rig.wait(2);
            }
            rig.up();
            if !rig.orders().is_empty() {
                rig.one_at(pressed, &format!("layout changed, back {back}"));
            }
        }
    });
}

fn split_rig(entry: Entry, pane: PaneSide) -> Rig {
    let (h, commands) = split_harness(200);
    let _ = std::mem::ManuallyDrop::new(commands);
    Rig::on(h, entry, pane)
}

#[test]
fn each_pane_of_a_split_clicks_and_a_release_over_the_other_sends_nothing() {
    each(|entry| {
        for (pane, other) in [
            (PaneSide::Flow, PaneSide::Time(0)),
            (PaneSide::Time(0), PaneSide::Flow),
        ] {
            let mut rig = split_rig(entry, pane);
            let shown = rig.axis_at(rig.at);
            rig.down();
            rig.none("press");
            rig.up();
            rig.one_at(shown, "split click");

            let mut rig = split_rig(entry, pane);
            let away = pane_point(rig.h.state(), other);
            rig.down();
            rig.go(vec![moved(away)]);
            rig.up_at(away);
            rig.none("release over the other pane");

            let mut rig = split_rig(entry, pane);
            let away = pane_point(rig.h.state(), other);
            rig.down();
            rig.go(vec![moved(away)]);
            rig.wait(2);
            rig.up();
            rig.none("over the other pane and back");
        }
    });
}

#[test]
fn the_tape_clicks_and_a_release_across_the_divider_sends_nothing() {
    each(|entry| {
        let build = || {
            let (mut app, commands) = app_with_history(200);
            let _ = std::mem::ManuallyDrop::new(commands);
            assert!(
                app.active_tab_mut()
                    .tape_mut()
                    .apply_preset("mini index regions")
            );
            for agg_id in 201..=400 {
                app.active_tab_mut()
                    .ingest_live_trade_at(&trade(agg_id), 10_000 + agg_id as i64);
            }
            let mut h = app_harness(app, TEST_WINDOW);
            h.state_mut().active_tab_mut().tape_mut().flush_for_test();
            h.step();
            let mut rig = Rig::on(h, entry, PaneSide::Flow);
            let pane = &rig.h.state().active_tab().flow_pane;
            let divider = pane.frame.lane_divider_x.expect("divider");
            let right = pane.frame.chart_area.unwrap().egui().right();
            rig.at.y = pane.frame.chart_area.unwrap().egui().center().y - 60.0;
            rig.at.x = (divider + right) / 2.0;
            rig.go(vec![moved(rig.at)]);
            rig.wait(2);
            (rig, divider)
        };
        let (mut rig, _) = build();
        let shown = rig.label();
        rig.down();
        rig.none("press on the tape");
        rig.wait(3);
        rig.up();
        assert_eq!(rig.orders().len(), 1, "tape click");
        if let Some(shown) = shown {
            rig.one_at(shown, "tape");
        }
        for candles_first in [true, false] {
            let (mut rig, divider) = build();
            let sign = if candles_first { -1.0 } else { 1.0 };
            let start = egui::pos2(divider + sign * 60.0, rig.at.y);
            rig.at = start;
            rig.go(vec![moved(start)]);
            rig.wait(1);
            rig.down();
            rig.up_at(egui::pos2(divider - sign * 60.0, start.y));
            rig.none("across the divider");
        }
    });
}

fn double_click(rig: &mut Rig) {
    let at = rig.at;
    for _ in 0..2 {
        rig.go(vec![pointer_button(at, true)]);
        rig.go(vec![pointer_button(at, false)]);
    }
    rig.wait(3);
}

#[test]
fn a_double_click_on_a_coarse_tick_sends_two_orders_today() {
    // A statement of the limit, not a wish: the first order rests half a tick
    // off, out of the reach in which its line takes the second press. An armed
    // ticket is spent by the first click.
    each(|entry| {
        let mut rig = Rig::coarse(entry);
        double_click(&mut rig);
        let orders = rig.orders();
        let sent = if entry.armed() { 1 } else { 2 };
        assert_eq!(orders.len(), sent, "{entry:?}: {orders:?}");
        assert!(orders.iter().all(|order| *order == orders[0]), "{orders:?}");
        let apart = price_y(rig.h.state(), PaneSide::Flow, orders[0].2) - rig.at.y;
        assert!(apart.abs() > 10.0, "{entry:?} the order is {apart} px away");
    });
}

#[test]
fn a_click_on_a_coarse_tick_sends_the_price_the_label_says() {
    each(|entry| {
        let mut rig = Rig::coarse(entry);
        let shown = rig.label().unwrap_or(rig.axis_at(rig.at));
        rig.down();
        rig.wait(2);
        rig.up();
        rig.one_at(shown, "a tick of 1");
    });
}

#[test]
fn double_clicks_quick_clicks_and_the_right_button() {
    each(|entry| {
        let mut rig = Rig::new(entry);
        let pressed = rig.axis_at(rig.at);
        double_click(&mut rig);
        rig.one_at(pressed, "a double click");

        let mut rig = Rig::new(entry);
        let at = rig.at;
        rig.go(vec![
            pointer_button(at, true),
            pointer_button(at, false),
            pointer_button(at, true),
            pointer_button(at, false),
        ]);
        rig.wait(3);
        assert!(rig.orders().len() <= 1, "{entry:?} merged double click");

        // Two quick clicks at two places are two orders for a key, one armed.
        let mut rig = Rig::new(entry);
        let (one, two) = (rig.at, rig.at + egui::vec2(0.0, 60.0));
        for at in [one, two] {
            rig.go(vec![moved(at), pointer_button(at, true)]);
            rig.go(vec![pointer_button(at, false)]);
        }
        rig.wait(3);
        assert_eq!(rig.orders().len(), if entry.armed() { 1 } else { 2 });

        for right_moves in [0.0, 80.0] {
            let mut rig = Rig::new(entry);
            let at = rig.at;
            rig.down();
            rig.go(vec![secondary_button(at, true)]);
            rig.go(vec![moved(at + egui::vec2(right_moves, 0.0))]);
            rig.go(vec![moved(at)]);
            rig.go(vec![secondary_button(at, false)]);
            rig.wait(1);
            let mid = rig.orders().len();
            rig.up();
            assert_eq!(mid, 0, "{entry:?} the right button sends nothing");
            rig.none(&format!("right button under the press, {right_moves} px"));
        }
        // The right button alone, and released last.
        let mut rig = Rig::new(entry);
        let at = rig.at;
        rig.go(vec![secondary_button(at, true)]);
        rig.go(vec![secondary_button(at, false)]);
        rig.wait(2);
        rig.none("a right click alone");
    });
}

#[test]
fn a_tool_or_a_hidden_layer_under_the_press_sends_nothing() {
    each(|entry| {
        let mut rig = Rig::new(entry);
        rig.down();
        switch_layer(rig.h.state_mut(), ChartLayer::PaperTrading, false);
        rig.wait(2);
        switch_layer(rig.h.state_mut(), ChartLayer::PaperTrading, true);
        rig.wait(1);
        rig.up();
        rig.none("layer hidden and shown");

        let mut rig = Rig::new(entry);
        rig.down();
        let tool = drawing_tool(quantick_drawings::RECTANGLE_TOOL_ID);
        rig.h.state_mut().surfaces.toolrail.arm(Tool::Drawing(tool));
        rig.wait(2);
        rig.h.state_mut().surfaces.toolrail.arm(Tool::Pointer);
        rig.wait(1);
        rig.up();
        rig.none("tool armed and dropped");

        let mut rig = Rig::new(entry);
        rig.down();
        rig.go(vec![key_press_with(egui::Key::Escape, entry.keys())]);
        rig.wait(1);
        rig.up();
        rig.none("Escape");
    });
}

#[test]
fn a_ticket_change_under_the_press_sends_nothing() {
    for entry in [ArmedBuy, ArmedSell] {
        let mut rig = Rig::new(entry);
        rig.down();
        rig.entry = if entry == ArmedBuy {
            ArmedSell
        } else {
            ArmedBuy
        };
        rig.arm();
        rig.wait(1);
        rig.up();
        rig.none("the other side armed under the press");
        let mut rig = Rig::new(entry);
        rig.down();
        rig.h.state_mut().active_tab_mut().paper.desk.armed = None;
        rig.wait(1);
        rig.arm();
        rig.wait(1);
        rig.up();
        rig.none("disarmed and armed again");
    }
}

#[test]
fn a_size_changed_under_the_press_sends_nothing_and_says_so() {
    each(|entry| {
        for (what, sizes) in [
            ("7", vec!["7"]),
            ("7 and back to 3", vec!["7", "3"]),
            ("no size", vec![""]),
        ] {
            let mut rig = Rig::new(entry);
            rig.down();
            for size in sizes {
                let tab = rig.h.state_mut().active_tab_mut();
                tab.paper.desk.ticket.qty_text = size.to_owned();
                rig.wait(1);
            }
            rig.up();
            rig.refused("size changed", what);
        }
    });
}

#[test]
fn a_lock_on_either_end_of_the_click_sends_nothing_then_or_later() {
    use quantick_paper::trading_lock::{LockHandle, TradingLock};
    each(|entry| {
        let now = quantick_shell_runtime::metrics::wall_clock_ms();
        let today =
            quantick_engine::civil::CivilDate::from_ms(now, Rig::new(entry).h.state().runtime.tz);
        let open = || LockHandle::new(TradingLock::new(Default::default(), None));
        let shut = locked(today);
        for (at_press, at_release, sends) in [
            (true, true, 0),
            (true, false, 0),
            (false, true, 0),
            (false, false, 1),
        ] {
            let mut rig = Rig::new(entry);
            let set = |rig: &mut Rig, on: bool| {
                let handle = if on { shut.clone() } else { open() };
                let app = rig.h.state_mut();
                app.runtime.lock.handle = handle;
            };
            set(&mut rig, at_press);
            rig.wait(1);
            set(&mut rig, at_press);
            rig.down();
            set(&mut rig, at_release);
            rig.up();
            let count = rig.orders().len();
            assert_eq!(count, sends, "{entry:?} {at_press} {at_release}");
            // The refused click leaves nothing pending behind it.
            set(&mut rig, false);
            rig.wait(5);
            assert_eq!(rig.orders().len(), sends, "{entry:?} nothing goes late");
        }
    });
}

fn locked(today: quantick_engine::civil::CivilDate) -> quantick_paper::trading_lock::LockHandle {
    use quantick_paper::trading_lock::{ClockTime, LockDay, LockHandle, TradingLock};
    let day: LockDay = serde_json::from_value(serde_json::json!({
        "session_date": today.iso(),
        "rules": { "daily_loss": { "enabled": true } },
        "routes": { "sim": { "net_points": "-1455", "locked": "day loss" } },
    }))
    .expect("a locked day");
    let lock = LockHandle::new(TradingLock::new(day.rules.clone(), Some(day)));
    lock.tell(0, today, ClockTime::hm(9, 0));
    lock
}

#[test]
fn a_floating_chart_clicks_and_one_that_appears_over_the_press_sends_nothing() {
    use quantick_workspace::canvas::FloatHost;
    each(|entry| {
        let float = |h: &mut AppHarness| {
            let before = h.state().active_tab().canvas.state.panes();
            let input = serde_json::json!({ "widget_id": "timeframe-chart" });
            h.state_mut()
                .run_agent_action("canvas.widget.add", input)
                .expect("the chart is added");
            h.run_steps(6);
            let after = h.state().active_tab().canvas.state.panes();
            after.iter().find(|pane| !before.contains(pane)).unwrap().0
        };
        // Pressed on the docked pane where the float is about to open.
        let mut probe = split_rig(entry, PaneSide::Flow);
        let slot = float(&mut probe.h);
        let Some(FloatHost::Canvas { rect }) = probe
            .h
            .state()
            .active_tab()
            .canvas
            .state
            .host(slot)
            .cloned()
        else {
            panic!("it floats");
        };
        let over = egui::pos2(rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
        let mut rig = split_rig(entry, PaneSide::Flow);
        let area = pane_point(rig.h.state(), PaneSide::Flow);
        rig.at = egui::pos2(over.x.max(area.x - 200.0), rig.at.y);
        rig.go(vec![moved(rig.at)]);
        rig.wait(1);
        rig.down();
        let covered =
            egui::Rect::from_min_size(egui::pos2(rect.x, rect.y), egui::vec2(rect.w, rect.h))
                .contains(rig.at);
        float(&mut rig.h);
        rig.up();
        if covered {
            rig.none("a chart opened over the press");
        }
        // A click on the float itself.
        probe.at = over;
        probe.pane = PaneSide::from_index(slot as usize);
        probe.arm();
        probe.go(vec![moved(over)]);
        probe.wait(2);
        let label = probe.label();
        probe.down();
        probe.none("press on the float");
        probe.up();
        let orders = probe.orders();
        assert!(orders.len() <= 1, "{entry:?} float: {orders:?}");
        if let Some(label) = label {
            let sent: Vec<_> = orders.iter().map(|order| order.2).collect();
            assert_eq!(sent, [label], "{entry:?} float: the label's price");
        }
    });
}

#[test]
fn a_press_that_starts_off_the_plot_sends_nothing_on_it() {
    each(|entry| {
        let start = |rig: &Rig| {
            let area = rig.h.state().active_tab().flow_pane.frame.chart_area;
            area.unwrap().egui()
        };
        // On the price gutter, two pixels from the plot, let go on the plot.
        let mut rig = Rig::new(entry);
        let edge = start(&rig).right();
        let y = rig.at.y;
        rig.at = egui::pos2(edge + 2.0, y);
        rig.go(vec![moved(rig.at)]);
        rig.wait(1);
        rig.down();
        rig.up_at(egui::pos2(edge - 2.0, y));
        rig.none("pressed on the gutter");

        // Above the plot, on the window's own bars.
        let mut rig = Rig::new(entry);
        let end = rig.at;
        rig.at = egui::pos2(end.x, start(&rig).top() - 4.0);
        rig.go(vec![moved(rig.at)]);
        rig.wait(1);
        rig.down();
        rig.go(vec![moved(end)]);
        rig.up_at(end);
        rig.none("pressed above the plot");
    });
}

/// Open the Discipline window, which floats over the canvas.
fn open_window(rig: &mut Rig) {
    let ctx = rig.h.ctx.clone();
    crate::app::menu_bar::apply_menu_command_on(
        rig.h.state_mut(),
        &ctx,
        crate::app::menu_bar::MenuCommand::window(quantick_session::window_act::WindowAct::Open(
            "discipline",
        )),
    );
    rig.wait(4);
}

#[test]
fn a_window_over_the_plot_keeps_its_clicks() {
    each(|entry| {
        // Find a point of the plot, above the market, that the window covers.
        let mut rig = Rig::new(entry);
        let area = rig.h.state().active_tab().flow_pane.frame.chart_area;
        let area = area.unwrap().egui();
        let canvas = rig.h.ctx.layer_id_at(rig.at);
        open_window(&mut rig);
        let rows =
            [102.5, 103.0, 101.5, 101.0].map(|price| price_y(rig.h.state(), PaneSide::Flow, price));
        let covered = rows
            .into_iter()
            .flat_map(|y| (1..40).map(move |step| (y, step as f32 / 40.0)))
            .map(|(y, part)| egui::pos2(area.left() + area.width() * part, y))
            .find(|at| rig.h.ctx.layer_id_at(*at) != canvas)
            .expect("the window covers some of the plot");
        rig.at = covered;
        rig.go(vec![moved(covered)]);
        rig.wait(1);
        rig.down();
        rig.up();
        rig.none("clicked on the window");

        // Pressed on the plot; the window opens over the hand.
        let mut rig = Rig::new(entry);
        rig.at = covered;
        rig.go(vec![moved(covered)]);
        rig.wait(1);
        rig.down();
        open_window(&mut rig);
        rig.up();
        rig.none("a window opened over the press");
    });
}

#[test]
fn a_market_exactly_on_the_price_sends_nothing_and_says_so() {
    each(|entry| {
        for (held, what) in [(0, "with the release"), (2, "while held")] {
            let mut rig = Rig::new(entry);
            rig.at.y = price_y(rig.h.state(), PaneSide::Flow, 103.0);
            rig.go(vec![moved(rig.at)]);
            rig.wait(1);
            rig.down();
            rig.wait(1);
            rig.prints(1_000, 1, 103);
            rig.wait(held);
            rig.up();
            rig.refused("reached 103", what);
        }
        // There before the press.
        let mut rig = Rig::new(entry);
        rig.at.y = price_y(rig.h.state(), PaneSide::Flow, 103.0);
        rig.go(vec![moved(rig.at)]);
        rig.prints(1_000, 1, 103);
        rig.wait(2);
        rig.down();
        rig.wait(1);
        rig.up();
        rig.refused("", "the market already there");
    });
}

#[test]
fn a_crossing_and_a_new_size_under_one_press_send_nothing() {
    each(|entry| {
        for crossing_first in [false, true] {
            let mut rig = Rig::new(entry);
            let size = |rig: &mut Rig, text: &str| {
                let tab = rig.h.state_mut().active_tab_mut();
                tab.paper.desk.ticket.qty_text = text.to_owned();
                rig.wait(1);
            };
            let cross = |rig: &mut Rig| {
                rig.prints(1_000, 1, 104);
                rig.wait(1);
            };
            rig.down();
            if crossing_first {
                cross(&mut rig);
                size(&mut rig, "7");
            } else {
                size(&mut rig, "7");
                cross(&mut rig);
            }
            // Both are back as they were at the press.
            size(&mut rig, "3");
            rig.prints(1_100, 1, 100);
            rig.wait(1);
            rig.up();
            let why = if crossing_first {
                "reached"
            } else {
                "size changed"
            };
            rig.refused(why, "the first reason is the one told");
        }
    });
}

#[test]
fn a_line_that_appears_under_a_held_press() {
    each(|entry| {
        for (level, near) in [(102.5, true), (101.0, false)] {
            let mut rig = Rig::new(entry);
            let kind = rig.kind();
            rig.down();
            rig.wait(1);
            let tab = rig.h.state_mut().active_tab_mut();
            let placed = tab.paper.place_resting(entry.side(), kind, level);
            assert!(placed, "the other order rests");
            rig.wait(2);
            rig.up();
            // The held key's aim yields to a line in reach, and the press with
            // it. No message says so today. An armed ticket has no aim to yield.
            let own = usize::from(!near || entry.armed());
            let orders = rig.orders();
            assert_eq!(orders.len(), 1 + own, "{entry:?} at {level}: {orders:?}");
            assert!(
                !rig.toast().contains("nothing sent"),
                "{entry:?} at {level}: {}",
                rig.toast()
            );
        }
    });
}

#[test]
fn another_symbol_under_the_press_sends_nothing() {
    each(|entry| {
        for back in [false, true] {
            let mut rig = Rig::new(entry);
            let symbol = |rig: &mut Rig, name: &str| {
                // Both halves of the selection, so the tab opens no feed of its own.
                let core = &mut rig.h.state_mut().active_tab_mut().core;
                core.symbol = name.to_owned();
                core.active.1 = name.to_owned();
                rig.wait(1);
            };
            let own = rig.h.state().active_tab().core.symbol.clone();
            rig.down();
            symbol(&mut rig, "OTHERUSDT");
            if back {
                symbol(&mut rig, &own);
            }
            rig.up();
            rig.none(&format!("another symbol, back {back}"));
            rig.alive("symbol");
        }
    });
}

#[test]
fn a_timeline_reset_under_the_press_sends_nothing() {
    each(|entry| {
        let history = || FeedEvent::Backfilled((1..=200).map(trade).collect());
        let (mut app, events, _commands, _book) = test_app();
        for layer in [ChartLayer::LiveStrip, ChartLayer::TapeChart] {
            let pane = &mut app.active_tab_mut().flow_pane;
            pane.set_layer_visible(layer, false, &mut Default::default());
        }
        events.try_send(history()).unwrap();
        let mut rig = Rig::on(app_harness(app, TEST_WINDOW), entry, PaneSide::Flow);
        rig.down();
        rig.wait(1);
        // A seek: the tape starts over and the same history comes in again, all
        // before the next frame.
        events.try_send(FeedEvent::Reset).unwrap();
        events.try_send(history()).unwrap();
        rig.wait(1);
        let tab = rig.h.state_mut().active_tab_mut();
        tab.flow_pane.price_view.set_manual_range(98.0, 104.0);
        rig.arm();
        rig.wait(2);
        rig.up();
        rig.none("the timeline started over");
        rig.alive("timeline");
    });
}

fn wheel(rig: &Rig) -> egui::Event {
    egui::Event::MouseWheel {
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, 40.0),
        modifiers: rig.keys,
    }
}

#[test]
fn a_wheel_under_the_press_sends_the_stops_last_shown_or_nothing() {
    for entry in [ShiftBuy, AltSell] {
        let mut rig = Rig::new(entry);
        let pressed = rig.axis_at(rig.at);
        rig.down();
        let roll = wheel(&rig);
        rig.go(vec![roll]);
        rig.wait(1);
        let label = rig.h.state().active_tab().paper.desk.gesture.cmd_preview;
        let label = label.expect("the label stays").bracket;
        let bare = quantick_trading::Bracket::none();
        assert_ne!(label, bare, "{entry:?} the wheel moved the ruler");
        rig.up();
        rig.one_at(pressed, "rolled while held");
        let order = &rig.h.state().active_tab().paper.working_orders()[0];
        assert_eq!(order.bracket, label, "{entry:?} label and order");

        let mut rig = Rig::new(entry);
        rig.down();
        rig.wait(1);
        let (roll, at) = (wheel(&rig), rig.at);
        rig.go(vec![roll, pointer_button(at, false)]);
        rig.wait(3);
        rig.refused("stop or target changed", "rolled with the release");
    }
    // An armed ticket has no ruler: the wheel changes nothing it sends.
    for entry in [ArmedBuy, ArmedSell] {
        let mut rig = Rig::new(entry);
        rig.offsets("1", "2");
        rig.wait(2);
        let pressed = rig.axis_at(rig.at);
        rig.down();
        let roll = wheel(&rig);
        rig.go(vec![roll]);
        rig.wait(1);
        rig.up();
        rig.bracketed(pressed, 1, 2, "rolled under an armed press");
    }
}

#[test]
fn the_release_counts_where_the_button_came_up() {
    // The hand and the key are gone by the end of the release's own frame.
    each(|entry| {
        let mut rig = Rig::new(entry);
        let (at, pressed) = (rig.at, rig.axis_at(rig.at));
        rig.down();
        rig.wait(1);
        rig.go(vec![
            pointer_button(at, false),
            egui::Event::ModifiersChanged(NONE),
            moved(at + egui::vec2(150.0, 90.0)),
        ]);
        rig.wait(3);
        rig.one_at(pressed, "gone after the release, in its frame");
    });
}

#[test]
fn a_new_press_ends_the_old_one() {
    for entry in [ShiftBuy, AltSell] {
        // The old release and a press without the key share a frame; the key is
        // back for the last release.
        let mut rig = Rig::new(entry);
        let at = rig.at;
        rig.down();
        rig.keys = NONE;
        rig.go(vec![pointer_button(at, false), pointer_button(at, true)]);
        rig.keys = entry.keys();
        rig.wait(1);
        rig.up();
        rig.none("pressed again without the key");
    }
}

#[test]
fn a_click_while_the_right_button_is_held_sends_nothing() {
    each(|entry| {
        let mut rig = Rig::new(entry);
        let at = rig.at;
        rig.go(vec![secondary_button(at, true)]);
        rig.wait(1);
        rig.down();
        rig.wait(1);
        rig.up();
        rig.go(vec![secondary_button(at, false)]);
        rig.wait(2);
        rig.none("left click under a held right button");
    });
}
