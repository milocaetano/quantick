//! The lamps over a real lock, whose day is its saved day file, and beside a
//! made-up plugin's.

use quantick_control_handlers::built_in::TRADING_LOCK;
use quantick_paper::plugin_api::top_bar::{Act, Card, LOCK_OPEN, TopBar};
use quantick_paper::route::{KillState, Route};
use quantick_paper::trading_lock::{LockMode, LockReport, LockRules, Preset, RouteAsset};

use super::*;
use crate::discipline::tests::{OPEN_MS, lock};

/// The lock alone, whatever else is built in.
const LOCK_ONLY: &[Plugin] = &[TRADING_LOCK];

/// The lock's lamp on a simulator chart of `asset`.
pub(crate) fn lamp_of(report: &LockReport, asset: &str) -> Option<Lamp> {
    let day = report.day_on("sim", asset);
    of(LOCK_ONLY, &Facts { day }, None).pop()
}

fn view(rules: &LockRules, sim: &str) -> Option<Lamp> {
    lamp_of(&lock(rules, sim).report(), "")
}

/// A day's name, rules and SIM table, then the lamp's tone, word, fill
/// and figures.
type Case<'a> = (
    &'a str,
    &'a LockRules,
    &'a str,
    Tone,
    &'a str,
    Option<f32>,
    &'a str,
);

#[test]
fn the_lamp_follows_the_day_through_its_four_states() {
    let standard = Preset::Standard.rules(LockMode::Refuse);
    let warn = Preset::Standard.rules(LockMode::Warn);
    let pause = format!("losing_streak = 0\npause_until_ms = {}", OPEN_MS + 161_000);
    let locked =
        "net_points = \"-1240\"\nlocked = \"day loss -1240 passed your limit of -1200 pts\"";
    let both = format!("{locked}\n{pause}");
    let cases: [Case<'_>; 7] = [
        (
            "calm",
            &standard,
            "net_points = \"-300\"",
            Tone::Calm,
            "DAY",
            Some(0.3),
            "-300 / -1000",
        ),
        (
            "untouched",
            &standard,
            "",
            Tone::Calm,
            "DAY",
            Some(0.0),
            "0 / -1000",
        ),
        (
            "near",
            &standard,
            "net_points = \"-900\"",
            Tone::Near,
            "DAY",
            Some(0.9),
            "-900 / -1000",
        ),
        (
            "pause",
            &standard,
            &pause,
            Tone::Wait,
            "PAUSE 02:41",
            Some(0.0),
            "0 / -1000",
        ),
        (
            "locked",
            &standard,
            locked,
            Tone::Stop,
            "LOCKED",
            None,
            "day -1240 / -1000",
        ),
        (
            "locked while a pause runs",
            &standard,
            &both,
            Tone::Stop,
            "LOCKED",
            None,
            "day -1240 / -1000",
        ),
        (
            "warned",
            &warn,
            locked,
            Tone::Stop,
            "WARNING",
            None,
            "day -1240 / -1000",
        ),
    ];
    for (name, rules, sim, tone, word, fill, figures) in cases {
        let lamp = view(rules, sim).expect("a rule is on");
        assert_eq!(lamp.tone, tone, "{name}");
        assert_eq!(lamp.word, word, "{name}");
        assert_eq!(lamp.fill, fill, "{name}");
        assert_eq!(lamp.figures, figures, "{name}");
        let shut = if tone == Tone::Stop { LOCK } else { LOCK_OPEN };
        assert_eq!(lamp.icon, shut, "{name}");
    }
}

#[test]
fn the_lamp_hides_only_while_every_rule_is_off_today_and_next() {
    let off = LockRules::default();
    assert_eq!(view(&off, ""), None);

    let edited = lock(&off, "net_points = \"120\"");
    edited
        .set_rules(Preset::Light.rules(LockMode::Refuse))
        .expect("valid rules");
    let shown = lamp_of(&edited.report(), "").expect("the next session has a rule");
    assert_eq!(shown.tone, Tone::Calm);
    assert_eq!(shown.figures, "day +120", "no limit in force today");
    assert!(
        shown
            .card
            .expect("rules on")
            .note
            .starts_with("Your edited rules")
    );

    let mut size_only = LockRules::default();
    size_only.max_size.enabled = true;
    let lamp = view(&size_only, "net_points = \"-50\"").expect("shown");
    assert_eq!((lamp.fill, lamp.figures.as_str()), (None, "day -50"));
}

#[test]
fn the_card_says_the_day_rule_by_rule_and_every_route() {
    let standard = Preset::Standard.rules(LockMode::Refuse);
    let card = view(
        &standard,
        "net_points = \"-1240\"\nlosing_streak = 1\nlocked = \"day loss -1240 passed your limit of -1200 pts\"",
    )
    .expect("shown")
    .card
    .expect("rules on");
    assert_eq!(card.place, "SIM");
    let rows: Vec<(&str, &str, &str)> = (card.rows.iter())
        .map(|row| (row.label, row.value.as_str(), row.detail.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            ("Result", "-1240", "pts x contracts, today"),
            (
                "Day loss",
                "-1240 of -1000 pts",
                "0 pts left before the day locks - counted as net result"
            ),
            (
                "Size now",
                "no entries",
                "a rule stands against every entry"
            ),
            (
                "Stop",
                "required, at most 500 pts per contract",
                "an entry without one is refused"
            ),
            (
                "Pause after losses",
                "10 min after 2 losing positions",
                "none running"
            ),
            (
                "Losing run",
                "1 in a row",
                "losing closes in a row; a win or a pause starts it over"
            ),
            (
                "When a rule trips",
                "refuse the order",
                "a breach refuses the order whole"
            ),
        ]
    );
    assert_eq!(
        card.why.as_deref(),
        Some("day loss -1240 passed your limit of -1200 pts")
    );
    assert_eq!(
        card.lines,
        ["SIM  day -1240 - locked", "DEMO  day 0", "REAL  day 0"]
    );
    assert_eq!(card.note, "Rule changes start tomorrow.");
}

#[test]
fn the_card_shows_the_accounts_asset_under_its_own_rules_and_a_traders_lock() {
    // Warn mode: the trader's own lock still refuses, so it reads LOCKED.
    let mut rules = LockRules {
        mode: LockMode::Warn,
        ..LockRules::default()
    };
    let mut btc = LockRules::default();
    btc.daily_loss.enabled = true;
    rules.assets.insert("BTC".to_owned(), btc);
    let lock = lock(&rules, "");
    lock.lock_now(RouteAsset {
        route: Route::Sim,
        asset: "WIN",
    })
    .expect("a date is told");
    // A tab showing BTC holds a seat there.
    let seat = lock.seat();
    seat.tell_open(
        RouteAsset {
            route: Route::Sim,
            asset: "BTC",
        },
        None,
    );
    let report = lock.report();
    let btc = lamp_of(&report, "BTC").expect("BTC's rules are on");
    let card = btc.card.expect("rules on");
    assert_eq!(card.place, "SIM BTC");
    assert_ne!(card.rows[1].value, "off", "BTC's day loss limit");
    let win = lamp_of(&report, "WIN").expect("locked by the trader");
    assert_eq!((win.tone, win.word.as_str()), (Tone::Stop, "LOCKED"));
    let card = win.card.expect("rules on");
    assert!(card.why.is_some_and(|why| why.contains("you locked")));
    assert!(
        card.lines
            .iter()
            .any(|line| line.starts_with("SIM WIN") && line.ends_with("locked"))
    );
}

/// What is left of the day's rules: when an edit counts, and a recording's day.
#[test]
fn the_card_says_when_an_edit_counts_and_that_the_day_is_a_recordings() {
    let mut report = lock(&Preset::Standard.rules(LockMode::Refuse), "").report();
    let card = |report: &LockReport| lamp_of(report, "").and_then(|lamp| lamp.card);
    let now = card(&report).expect("rules on");
    assert_eq!(
        now.note,
        "Rule changes apply now, while flat until the day's first trade."
    );
    report.replay = true;
    assert_eq!(card(&report).expect("rules on").place, "SIM · replay");
}

fn kill() -> KillNotice {
    KillNotice {
        state: KillState::Closing,
        status: "kill switch on · orders blocked · closing".to_owned(),
        sentence: "Kill switch on: orders are blocked.".to_owned(),
        row: None,
    }
}

/// The kill switch stands over a day and over none, the day's own rows kept;
/// it shows with no plugin in the build too.
#[test]
fn the_kill_switch_takes_the_lamp_with_or_without_a_day() {
    let report = lock(&Preset::Standard.rules(LockMode::Refuse), "").report();
    let mut day = report.day_on("sim", "").expect("rules on");
    day.here.why = Some("The day is locked.".to_owned());
    let facts = Facts { day: Some(day) };
    assert_eq!(of(LOCK_ONLY, &Facts::default(), None), []);
    let both = "Kill switch on: orders are blocked. The day is locked.";
    for (plugins, facts, id, why) in [
        (LOCK_ONLY, &facts, "trading-lock", Some(both)),
        (LOCK_ONLY, &Facts::default(), "kill-switch", None),
        (&[], &facts, "kill-switch", None),
    ] {
        let shown = of(plugins, facts, Some(&kill()));
        let [lamp] = shown.as_slice() else {
            panic!("one lamp: {shown:?}")
        };
        assert_eq!((lamp.id, lamp.tone, lamp.fill), (id, Tone::Stop, None));
        assert_eq!((&*lamp.word, &*lamp.figures), ("KILL SWITCH", "closing"));
        assert_eq!((lamp.icon, &*lamp.hover), (LOCK, &*kill().sentence));
        let card = lamp.card.as_ref();
        assert_eq!(card.and_then(|card| card.why.as_deref()), why);
        assert_eq!(
            card.map(|card| card.rows.len()),
            why.map(|_| 7),
            "the day's own rows stay"
        );
    }
}

/// A second plugin's lamp, whose card asks for a call it lists and one it does
/// not.
struct Notes(Tone);

impl TopBar for Notes {
    fn lamp(&self, _: &Facts) -> Option<Lamp> {
        let act = |call| Act {
            label: "Act",
            hover: None,
            call,
            input: &[],
        };
        Some(Lamp {
            id: "notes",
            tone: self.0,
            icon: "",
            word: "NOTES".to_owned(),
            figures: "3".to_owned(),
            fill: None,
            hover: String::new(),
            card: Some(Card {
                title: "NOTES",
                place: String::new(),
                rows: Vec::new(),
                why: None,
                lines: Vec::new(),
                note: String::new(),
                acts: vec![act("window.open"), act("trade.order.place")],
            }),
        })
    }
}

fn notes(tone: Tone) -> Plugin {
    Plugin::new("notes", "Notes", "1")
        .top_bar(Box::leak(Box::new(Notes(tone))))
        .calls(&["window.open"])
}

#[test]
fn two_lamps_stand_worst_first_and_a_card_sends_only_the_calls_listed() {
    let report = lock(&Preset::Standard.rules(LockMode::Refuse), "").report();
    let facts = Facts {
        day: report.day_on("sim", ""),
    };
    let ids = |tone, kill: Option<&KillNotice>| -> Vec<&str> {
        let lamps = of(&[TRADING_LOCK, notes(tone)], &facts, kill);
        lamps.iter().map(|lamp| lamp.id).collect()
    };
    assert_eq!(ids(Tone::Calm, None), ["trading-lock", "notes"]);
    assert_eq!(ids(Tone::Near, None), ["notes", "trading-lock"]);
    assert_eq!(ids(Tone::Calm, Some(&kill())), ["trading-lock", "notes"]);

    let calls = |plugin: Plugin| -> Vec<&str> {
        let lamp = of(&[plugin], &facts, None).remove(0);
        let card = lamp.card.expect("a card");
        card.acts.iter().map(|act| act.call).collect()
    };
    assert_eq!(calls(notes(Tone::Calm)), ["window.open"]);
    assert_eq!(calls(TRADING_LOCK), ["window.open", "trade.lock.lock_now"]);
}

/// The first lamp keeps its room; a second shows only in free room and is
/// counted without it, so BUY and SELL fold no earlier for it than its count.
#[test]
fn a_second_lamp_takes_free_room_or_is_counted() {
    let card = Notes(Tone::Calm).lamp(&Facts::default()).expect("a lamp");
    let bare = RowLamp::Own(Lamp {
        card: None,
        ..card.clone()
    });
    let card = RowLamp::Own(card);
    let two = [card.clone(), card.clone()];
    let rows = [
        reserved(&[]),
        reserved(std::slice::from_ref(&bare)),
        reserved(&two[..1]),
    ];
    assert_eq!(rows, [0.0, 0.0, 206.0]);
    assert_eq!(reserved(&two), 234.0);
    for (at, lamp, free, shows) in [
        (0, &card, 0.0, true),
        (0, &bare, 205.0, false),
        (0, &bare, 206.0, true),
        (1, &card, 233.0, false),
        (1, &card, 234.0, true),
    ] {
        assert_eq!(fits(at, lamp, free), shows, "lamp {at} in {free}");
    }
}

#[test]
fn script_lamps_never_move_quanticks_own_nor_take_the_kill_switch() {
    let script = |id: &str, tone: &str| {
        let button = Button {
            id: id.to_owned(),
            name: id.to_owned(),
            glyph: String::new(),
            more: Vec::new(),
        };
        ScriptLamp::read(&button, Ok(&serde_json::json!({ "tone": tone }))).expect("a lamp")
    };
    let report = lock(&Preset::Standard.rules(LockMode::Refuse), "").report();
    let facts = Facts {
        day: report.day_on("sim", ""),
    };
    let scripts = vec![script("calm", "calm"), script("urgent", "stop")];
    let own = of(&[TRADING_LOCK, notes(Tone::Calm)], &facts, Some(&kill()));
    let rows = row(own, scripts.clone());
    let ids: Vec<&str> = (rows.iter())
        .map(|lamp| match lamp {
            RowLamp::Own(lamp) => lamp.id,
            RowLamp::Script(lamp) => lamp.plugin.as_str(),
        })
        .collect();
    assert_eq!(ids, ["trading-lock", "notes", "urgent", "calm"]);
    assert_eq!(rows[0].scene(false).word, "KILL SWITCH");
    // With no lamp of quantick's own, the kill switch stands alone.
    let alone = row(of(&[], &facts, Some(&kill())), scripts);
    assert_eq!(alone.len(), 3);
    assert_eq!(alone[0].scene(false).word, "KILL SWITCH");
}
