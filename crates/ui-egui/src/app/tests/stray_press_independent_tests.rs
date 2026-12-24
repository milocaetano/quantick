//! A press whose own frame leaves the hand far from where the button went
//! down: the whole window, against the simulator's own book. It takes no
//! cross, no handle and no line at either end and sends no entry. What an
//! honest grab loses to that rule is counted.
use super::*;
use quantick_paper::desk::geometry::{
    CLICK_TRAVEL_PX, bracket_handle_rect, clamp_tag_center, close_button_rect,
};

/// Shown for a passing test too, unlike `println!`.
macro_rules! tell {
    ($($word:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), $($word)*);
    }};
}

/// `None` is the bare hand.
const HANDS: [Option<Entry>; 5] = [
    None,
    Some(ShiftBuy),
    Some(AltSell),
    Some(ArmedBuy),
    Some(ArmedSell),
];

const RIGHT: egui::Vec2 = egui::vec2(1.0, 0.0);
const DOWN: egui::Vec2 = egui::vec2(0.0, 1.0);

/// A long of 3 from 100, and one hand over it.
struct Scene {
    rig: Rig,
    next: u64,
}

/// Where a press can take something, and its name.
type Place = (&'static str, egui::Pos2);

impl Scene {
    /// With `guarded`: the long's stop at 99 and target at 102, a buy limit
    /// resting at 98.5 and a sell limit at 103.
    fn new(hand: Option<Entry>, guarded: bool, tape: bool) -> Self {
        let h = if tape {
            tape_window()
        } else {
            canvas_harness()
        };
        let mut rig = Rig::on(h, hand.unwrap_or(ArmedBuy), PaneSide::Flow);
        rig.keys = NONE;
        rig.h.state_mut().active_tab_mut().paper.desk.armed = None;
        if guarded {
            rig.offsets("1", "2");
        } else {
            rig.offsets("", "");
        }
        let mut scene = Self { rig, next: 5_000 };
        (scene.rig.h.state_mut()).apply_toolbar_action(ToolbarAction::PaperBuy);
        scene.print();
        scene.rig.offsets("", "");
        if guarded {
            for (side, level) in [(Side::Buy, 98.5), (Side::Sell, 103.0)] {
                let paper = &mut scene.rig.h.state_mut().active_tab_mut().paper;
                assert!(paper.place_resting(side, EntryKind::Limit, level));
            }
        }
        scene.settle();
        let levels = [99.0, 102.0].map(|level| guarded.then_some(level));
        assert_eq!(scene.levels(), levels, "the long's stop and target");
        if let Some(entry) = hand {
            scene.rig.keys = entry.keys();
            scene.rig.arm();
        }
        scene.settle();
        scene
    }
    fn print(&mut self) {
        self.next += 1;
        self.rig.prints(self.next, 1, 100);
    }
    /// The view as it was, and the pointer still for a while.
    fn settle(&mut self) {
        let tab = self.rig.h.state_mut().active_tab_mut();
        let view = &mut tab.pane_mut(PaneSide::Flow).price_view;
        view.set_manual_range(98.0, 104.0);
        self.rig.wait(3);
    }
    fn levels(&self) -> [Option<f64>; 2] {
        let paper = &self.rig.h.state().active_tab().paper;
        let position = paper.account().venue().position().expect("the long");
        let read = |level: Option<Decimal>| level.map(|level| f64::try_from(level).unwrap());
        [read(position.stop_loss), read(position.take_profit)]
    }
    /// Everything a press could change in the book, and the armed ticket.
    fn book(&self) -> String {
        let paper = &self.rig.h.state().active_tab().paper;
        let position = paper.account().venue().position();
        let position = position.map(|open| {
            let levels = (open.stop_loss, open.take_profit);
            (open.side, open.quantity.normalize(), levels)
        });
        format!(
            "{position:?} {:?} {:?}",
            paper.working_orders(),
            paper.desk.armed
        )
    }
    fn plot(&self) -> egui::Rect {
        let pane = &self.rig.h.state().active_tab().flow_pane;
        pane.frame.chart_area.unwrap().egui()
    }
    fn row(&self, price: f64) -> f32 {
        price_y(self.rig.h.state(), PaneSide::Flow, price)
    }
    fn places(&self, guarded: bool) -> Vec<Place> {
        let plot = self.plot();
        let pane = &self.rig.h.state().active_tab().flow_pane;
        let tag_right = pane.frame.candles_right.unwrap_or(plot.right());
        let cross = |price| {
            let y = clamp_tag_center(self.row(price), plot.top(), plot.bottom());
            let at = close_button_rect(tag_right, y).center();
            egui::pos2(at.x, at.y)
        };
        let line = |price| egui::pos2(plot.left() + plot.width() * 0.3, self.row(price));
        if !guarded {
            let handle = |above| {
                let at = bracket_handle_rect(tag_right, self.row(100.0), above).center();
                egui::pos2(at.x, at.y)
            };
            return vec![
                ("close position", cross(100.0)),
                ("target handle", handle(true)),
                ("stop handle", handle(false)),
                ("position line", line(100.0)),
            ];
        }
        vec![
            ("close position", cross(100.0)),
            ("clear stop", cross(99.0)),
            ("clear target", cross(102.0)),
            ("cancel buy", cross(98.5)),
            ("cancel sell", cross(103.0)),
            ("stop line", line(99.0)),
            ("target line", line(102.0)),
            ("buy line", line(98.5)),
            ("sell line", line(103.0)),
        ]
    }
    /// Press at `from`, the hand at `path` within that frame, then let go: in
    /// that frame, on the next, or after a further pull.
    fn press(&mut self, from: egui::Pos2, path: &[egui::Pos2], let_go: LetGo) {
        let end = *path.last().unwrap();
        self.rig.go(vec![moved(from)]);
        self.rig.wait(1);
        let mut events = vec![pointer_button(from, true)];
        events.extend(path.iter().map(|at| moved(*at)));
        if let_go == LetGo::SameFrame {
            events.push(pointer_button(end, false));
        }
        self.rig.go(events);
        match let_go {
            LetGo::SameFrame => {}
            LetGo::Next => self.rig.go(vec![pointer_button(end, false)]),
            LetGo::Back => self.rig.go(vec![moved(from), pointer_button(from, false)]),
            LetGo::Pulled => {
                let on = end + 25.0 * DOWN;
                self.rig.go(vec![moved(on)]);
                self.rig.go(vec![pointer_button(on, false)]);
            }
        }
        self.rig.wait(1);
        self.print();
        self.settle();
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum LetGo {
    SameFrame,
    Next,
    Back,
    Pulled,
}

/// The candles with the native tape beside them, bubbles on it.
fn tape_window() -> AppHarness {
    let (mut app, commands) = app_with_history(200);
    let _ = std::mem::ManuallyDrop::new(commands);
    let preset = (app.active_tab_mut().tape_mut()).apply_preset("mini index regions");
    assert!(preset);
    for agg_id in 201..=400 {
        app.active_tab_mut()
            .ingest_live_trade_at(&trade(agg_id), 10_000 + agg_id as i64);
    }
    let mut h = app_harness(app, TEST_WINDOW);
    h.state_mut().active_tab_mut().tape_mut().flush_for_test();
    h.step();
    h
}

fn none_wrong(wrong: &[String]) {
    let shown = wrong.iter().take(30).cloned().collect::<Vec<_>>();
    assert!(
        wrong.is_empty(),
        "{} wrong\n{}",
        wrong.len(),
        shown.join("\n")
    );
}

/// Every place, from the axis, from empty chart and from the tape's bubbles,
/// and off every place onto each of those.
#[test]
fn a_flick_within_the_press_frame_changes_nothing() {
    let mut wrong = Vec::new();
    let mut pressed = 0;
    for hand in HANDS {
        for (guarded, tape) in [(true, false), (false, false), (true, true)] {
            let mut scene = Scene::new(hand, guarded, tape);
            for index in 0..scene.places(guarded).len() {
                for spot in 0..4 {
                    for off in [false, true] {
                        for let_go in [LetGo::SameFrame, LetGo::Next, LetGo::Pulled] {
                            let plot = scene.plot();
                            let (name, place) = scene.places(guarded)[index];
                            let divider = scene.rig.h.state().active_tab();
                            let divider = divider.flow_pane.frame.lane_divider_x;
                            let (what, beside) = match spot {
                                0 => ("axis", egui::pos2(plot.right() + 8.0, place.y)),
                                1 => ("empty chart", egui::pos2(plot.center().x, scene.row(101.0))),
                                2 => ("7 px beside", place - 7.0 * RIGHT),
                                _ if tape => {
                                    let x = (divider.expect("a tape") + plot.right()) / 2.0;
                                    ("the tape", egui::pos2(x, scene.row(100.4)))
                                }
                                _ => ("above", place - 40.0 * DOWN),
                            };
                            // Sideways on a line is still that line, but no click.
                            let (from, to) = if off {
                                (place, beside)
                            } else {
                                (beside, place)
                            };
                            let before = scene.book();
                            scene.press(from, &[to], let_go);
                            pressed += 1;
                            let after = scene.book();
                            if before != after {
                                wrong.push(format!(
                                    "{hand:?}, tape {tape}, {name} and {what}, off it {off}, {let_go:?}:\n  {before}\n  {after}"
                                ));
                                scene = Scene::new(hand, guarded, tape);
                            }
                        }
                    }
                }
            }
        }
    }
    tell!("FLICKS: {pressed} pressed, {} wrong", wrong.len());
    none_wrong(&wrong);
}

/// The press began on a drawing's handle: whatever the drawing does, no order,
/// stop, target or position changes.
#[test]
fn a_flick_from_a_drawing_onto_an_order_changes_no_order() {
    let mut wrong = Vec::new();
    for hand in HANDS {
        for index in 0..9 {
            for let_go in [LetGo::SameFrame, LetGo::Next, LetGo::Pulled] {
                let mut scene = Scene::new(hand, true, false);
                let anchor = draw(&mut scene.rig);
                scene.settle();
                let (name, place) = scene.places(true)[index];
                let before = scene.book();
                scene.press(anchor, &[place], let_go);
                if before != scene.book() {
                    let after = scene.book();
                    wrong.push(format!(
                        "{hand:?}, {name}, {let_go:?}:\n  {before}\n  {after}"
                    ));
                }
            }
        }
    }
    none_wrong(&wrong);
}

/// A trend line with a handle above the market, drawn by a bare hand; where
/// that handle is.
fn draw(rig: &mut Rig) -> egui::Pos2 {
    let (keys, armed) = (rig.keys, rig.h.state().active_tab().paper.desk.armed);
    rig.keys = NONE;
    rig.h.state_mut().active_tab_mut().paper.desk.armed = None;
    rig.go(vec![]);
    let y = price_y(rig.h.state(), PaneSide::Flow, 101.4);
    let anchor = egui::pos2(rig.at.x, y);
    let end = anchor + egui::vec2(120.0, -20.0);
    let _ = place_drawing(&mut rig.h, "trend-line", &[anchor, end]);
    rig.h.state_mut().surfaces.toolrail.arm(Tool::Pointer);
    rig.wait(30);
    rig.keys = keys;
    rig.h.state_mut().active_tab_mut().paper.desk.armed = armed;
    rig.wait(2);
    anchor
}

/// The press goes down on a drawing's handle with a key held and drifts off it
/// within the frame, by less than a click: the drawing's, never an entry.
#[test]
fn a_press_on_a_drawings_handle_that_drifts_off_it_is_no_entry() {
    let mut wrong = Vec::new();
    for hand in [ShiftBuy, AltSell] {
        for (reach, drift) in [
            (0.0, 0.0),
            (0.0, 6.0),
            (9.0, 2.0),
            (9.0, 5.0),
            (11.0, 0.0),
            (11.0, 5.0),
        ] {
            for toward in [-1.0 * RIGHT, -1.0 * DOWN] {
                for let_go in [LetGo::SameFrame, LetGo::Next] {
                    let mut rig = Rig::new(hand);
                    let anchor = draw(&mut rig);
                    let from = anchor + reach * toward;
                    let to = from + drift * toward;
                    rig.go(vec![moved(from)]);
                    rig.wait(2);
                    let label = rig.label();
                    let mut events = vec![pointer_button(from, true), moved(to)];
                    if let_go == LetGo::SameFrame {
                        events.push(pointer_button(to, false));
                    }
                    rig.go(events);
                    if let_go == LetGo::Next {
                        rig.go(vec![pointer_button(to, false)]);
                    }
                    rig.wait(3);
                    let orders = rig.orders();
                    let row = format!(
                        "HANDLE {hand:?}, pressed {reach} px from it, drift {drift} px {toward:?}, {let_go:?}: label before {label:?}, orders {orders:?}"
                    );
                    tell!("{row}");
                    if !orders.is_empty() {
                        wrong.push(row);
                    }
                }
            }
        }
    }
    none_wrong(&wrong);
}

/// A small generator, so that a printed seed is the whole case.
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) % n
    }
    fn within(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.below(10_000) as f32 / 10_000.0
    }
}

fn seed() -> u64 {
    if let Ok(seed) = std::env::var("QUANTICK_TEST_SEED") {
        return seed.parse().unwrap();
    }
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.unwrap().as_nanos() as u64
}

/// Any press near any place, ending anywhere more than a click away.
#[test]
fn any_flick_changes_nothing() {
    let first = seed();
    let mut wrong = Vec::new();
    for (index, hand) in HANDS.into_iter().enumerate() {
        for guarded in [true, false] {
            let seed = first + 2 * index as u64 + u64::from(guarded);
            let mut dice = Dice(seed);
            let mut scene = Scene::new(hand, guarded, false);
            for case in 0..500 {
                let plot = scene.plot().expand(12.0);
                let places = scene.places(guarded);
                let (name, place) = places[dice.below(places.len() as u64) as usize];
                let near = |dice: &mut Dice| {
                    place + egui::vec2(dice.within(-16.0, 16.0), dice.within(-16.0, 16.0))
                };
                let far = |dice: &mut Dice| {
                    let x = dice.within(plot.left() + 40.0, plot.right());
                    egui::pos2(x, dice.within(plot.top() + 40.0, plot.bottom() - 40.0))
                };
                let (mut from, mut to) = (near(&mut dice), near(&mut dice));
                match dice.below(3) {
                    0 => from = far(&mut dice),
                    1 => to = far(&mut dice),
                    _ => {}
                }
                if from.distance(to) <= CLICK_TRAVEL_PX + 0.01 {
                    continue;
                }
                let middle = far(&mut dice);
                let path = if dice.below(4) == 0 {
                    vec![middle, to]
                } else {
                    vec![to]
                };
                let let_go = [LetGo::SameFrame, LetGo::Next, LetGo::Pulled, LetGo::Back]
                    [dice.below(4) as usize];
                let before = scene.book();
                scene.press(from, &path, let_go);
                let after = scene.book();
                if before != after {
                    wrong.push(format!(
                        "seed {seed} case {case}: {hand:?}, near {name}, {from:?} to {path:?}, {let_go:?}:\n  {before}\n  {after}"
                    ));
                    scene = Scene::new(hand, guarded, false);
                }
            }
        }
    }
    tell!(
        "RANDOM flicks: seeds {first} to {}, 500 cases each, {} failed",
        first + 9,
        wrong.len()
    );
    none_wrong(&wrong);
}

/// A press that trembles within a click does what a still press there does, or
/// nothing where the tremble met chrome.
#[test]
fn a_press_that_trembles_does_what_a_still_one_does() {
    let first = seed();
    let mut wrong = Vec::new();
    let (mut same, mut nothing, mut changed) = (0, 0, 0);
    for (index, hand) in HANDS.into_iter().enumerate() {
        let seed = first + index as u64;
        let mut dice = Dice(seed);
        for case in 0..24 {
            let mut scene = Scene::new(hand, true, false);
            let start = scene.book();
            let places = scene.places(true);
            let (name, place) = places[dice.below(places.len() as u64) as usize];
            let from = place + egui::vec2(dice.within(-14.0, 14.0), dice.within(-14.0, 14.0));
            let angle = dice.within(0.0, std::f32::consts::TAU);
            let travel = dice.within(0.0, CLICK_TRAVEL_PX - 0.1);
            let to = from + travel * egui::Vec2::angled(angle);
            scene.press(from, &[to], LetGo::Back);
            let trembled = scene.book();
            let mut scene = Scene::new(hand, true, false);
            scene.press(from, &[from], LetGo::Back);
            let still = scene.book();
            if trembled == still {
                same += 1;
                changed += u32::from(still != start);
            } else if trembled == start {
                nothing += 1;
                tell!("TREMBLE took nothing: {hand:?}, {name}, {from:?} to {to:?}");
            } else {
                wrong.push(format!(
                    "seed {seed} case {case}: {hand:?}, {name}, {from:?} to {to:?}:\n  still {still}\n  trembled {trembled}"
                ));
            }
        }
    }
    tell!(
        "RANDOM trembles: seeds {first} to {}, 24 cases each: {same} as a still press ({changed} of them did something), {nothing} took nothing, {} wrong",
        first + 4,
        wrong.len()
    );
    assert!(changed > 0, "some still press did something");
    none_wrong(&wrong);
}

/// How a hand moves after the button goes down, in pixels at `ms`.
#[derive(Debug, Clone, Copy)]
enum Pull {
    /// From rest: 40 px in this many ms, easing in and out.
    Rest(f32),
    /// Already moving when the button goes down: this many px a second.
    Moving(f32),
}

impl Pull {
    const FAR: f32 = 40.0;
    fn lasts(self) -> f32 {
        match self {
            Self::Rest(ms) => ms,
            Self::Moving(speed) => Self::FAR / speed * 1_000.0,
        }
    }
    fn at(self, ms: f32) -> f32 {
        let t = (ms / self.lasts()).clamp(0.0, 1.0);
        match self {
            Self::Rest(_) => Self::FAR * t * t * t * (10.0 - 15.0 * t + 6.0 * t * t),
            Self::Moving(_) => Self::FAR * t,
        }
    }
}

/// The long's stop dragged by an honest hand, the button going down at every
/// tenth of a frame: how often the line stays behind.
#[test]
fn how_often_an_honest_grab_of_the_stop_is_lost() {
    const PHASES: u16 = 10;
    let mut wrong = Vec::new();
    let mut scene = Scene::new(None, true, false);
    let pulls = [
        Pull::Rest(400.0),
        Pull::Rest(200.0),
        Pull::Rest(120.0),
        Pull::Moving(100.0),
        Pull::Moving(200.0),
        Pull::Moving(400.0),
        Pull::Moving(800.0),
    ];
    for frame_ms in [16.7_f32, 33.3, 50.0, 100.0, 200.0] {
        for pull in pulls {
            let (mut lost, mut kept_view) = (0, 0);
            let mut in_press_frame = Vec::new();
            for phase in 0..PHASES {
                let stop = scene.levels()[0].expect("a stop");
                let way = if stop > 98.7 { DOWN } else { -1.0 * DOWN };
                let from = egui::pos2(scene.places(true)[5].1.x, scene.row(stop));
                // What is left of the frame once the button is down.
                let left = frame_ms * (f32::from(phase) + 0.5) / f32::from(PHASES);
                scene.rig.go(vec![moved(from)]);
                scene.rig.wait(1);
                let mut events = vec![pointer_button(from, true)];
                let (mut now, mut ends) = (0.0_f32, left);
                while now < pull.lasts() {
                    // A mouse that reports 500 times a second.
                    now += 2.0;
                    if now > ends {
                        scene.rig.go(std::mem::take(&mut events));
                        ends += frame_ms;
                    }
                    events.push(moved(from + pull.at(now) * way));
                }
                let end = from + Pull::FAR * way;
                scene.rig.go(events);
                let range = scene.rig.view();
                scene.rig.go(vec![pointer_button(end, false)]);
                kept_view += u32::from(range.0 == (98.0, 104.0));
                scene.rig.wait(1);
                scene.print();
                scene.settle();
                let travel = pull.at((left / 2.0).floor() * 2.0);
                in_press_frame.push(travel);
                let stayed = scene.levels()[0] == Some(stop);
                lost += u32::from(stayed);
                if stayed && travel <= CLICK_TRAVEL_PX - 0.5 {
                    wrong.push(format!(
                        "{frame_ms} ms, {pull:?}, phase {phase}: {travel} px in the press's frame, and the stop stayed"
                    ));
                }
            }
            let most = in_press_frame.iter().copied().fold(0.0, f32::max);
            tell!(
                "HONEST GRAB frame {frame_ms} ms, {pull:?}: lost {lost} of {PHASES}, at most {most:.1} px in the press's frame, the prices held still {kept_view} of {PHASES}"
            );
        }
    }
    none_wrong(&wrong);
}
