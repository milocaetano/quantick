//! A dated contract's day and rules once its feed declares a family: carried
//! from real file text, never a fresh allowance, once a day across restarts.

use super::*;

const FAMILY: RouteAsset<'static> = RouteAsset {
    route: Route::Real,
    asset: "WIN*",
};

/// Every rule a day can lock by, a 1000 point limit and a pause after two.
const RULES: &str = "[daily_loss]\nenabled = true\nlimit_points = \"1000\"\n\
     [pause]\nenabled = true\nafter_losses = 2\nminutes = 10\n";

/// A day file of today with these ledgers, as an earlier build wrote it.
fn day_text(routes: &str) -> String {
    let rules = RULES
        .replace("[daily_loss]", "[day.rules.daily_loss]")
        .replace("[pause]", "[day.rules.pause]");
    format!("version = 1\n\n[day]\nsession_date = \"2026-12-03\"\n\n{rules}\n{routes}")
}

/// One ledger of a day file: its result, gross loss, best and losing run.
fn ledger(key: &str, [net, gross, best, run]: [i64; 4], more: &str) -> String {
    format!(
        "[day.routes.\"{key}\"]\nnet_points = \"{net}\"\ngross_loss_points = \"{gross}\"\n\
         best_points = \"{best}\"\nlosing_streak = {run}\n{more}\n"
    )
}

/// The position a ledger closed last, `minutes` after the open.
fn last(key: &str, minutes: i64, pnl: i64) -> String {
    format!(
        "[day.routes.\"{key}\".last]\nopened_ms = {}\nlong = true\npnl_points = \"{pnl}\"\n\
         streak_before = 0\nspent = false\n",
        at(minutes)
    )
}

/// A feed that declares `WIN*`, asked the way the config answers.
fn win(held: &str) -> BTreeSet<String> {
    let dated = held.starts_with("WIN") && held != "WIN*";
    dated.then(|| "WIN*".to_owned()).into_iter().collect()
}

struct Home {
    _dir: ScratchDir,
    rules: std::path::PathBuf,
    day: std::path::PathBuf,
}

impl Home {
    fn new(name: &str, routes: &str) -> Self {
        let dir = ScratchDir::new(name);
        let rules = dir.path().join(store::RULES_FILE);
        let day = dir.path().join(store::DAY_FILE);
        std::fs::write(&rules, RULES).expect("the rules are written");
        std::fs::write(&day, day_text(routes)).expect("the day is written");
        Self {
            _dir: dir,
            rules,
            day,
        }
    }

    fn open(&self) -> store::HostedLock {
        store::HostedLock::open(self.rules.clone(), self.day.clone())
    }

    /// A launch `minutes` after the open under `families`, its changes saved.
    fn launch(
        &self,
        minutes: i64,
        families: &dyn Fn(&str) -> BTreeSet<String>,
    ) -> store::HostedLock {
        let hosted = self.open();
        (hosted.handle).tell(at(minutes), today(), ClockTime::hm(9, 0));
        hosted.handle.carry_families(families);
        hosted.save();
        hosted
    }

    fn texts(&self) -> [String; 2] {
        [&self.rules, &self.day].map(|path| std::fs::read_to_string(path).expect("reads"))
    }

    /// `key`'s ledger as the file holds it.
    fn saved(&self, key: &str) -> RouteDay {
        let day = store::load_day(&self.day).expect("the day reads");
        day.routes.get(key).cloned().unwrap_or_default()
    }
}

fn points(value: i64) -> Decimal {
    Decimal::from(value)
}

#[test]
fn a_day_locked_under_a_dated_symbol_stays_locked_under_the_family() {
    let flattened = format!("flattened = {{ at_ms = {OPEN_MS}, loss_points = \"1100\" }}");
    let cases: [(&str, LockRule); 5] = [
        ("locked = \"day loss\"", DailyLoss),
        (&flattened, DailyLoss),
        ("cutoff = \"from 12:00\"", LockRule::Cutoff),
        ("manual = true", LockRule::Manual),
        (&format!("pause_until_ms = {}", at(30)), Pause),
    ];
    for (row, (flag, rule)) in cases.iter().enumerate() {
        let routes = ledger("real:WINZ26", [-10, 10, 0, 0], flag);
        let home = Home::new(&format!("lock-family-flag-{row}"), &routes);
        let before = home.saved("real:WINZ26");
        let hosted = home.launch(20, &win);
        let verdict = hosted.handle.judge(FAMILY, Some(&flat_entry(1, None)));
        assert_eq!(seen(&verdict), Refuse(*rule), "{flag}");
        assert_eq!(home.saved("real:WINZ26"), before, "{flag}: the original");
    }
}

#[test]
fn two_partial_losses_add_up_to_the_limit_and_lock() {
    let routes = ledger("real:WINZ26", [-600, 700, 100, 0], "")
        + &ledger("real:WING27", [-400, 450, 50, 0], "");
    let home = Home::new("lock-family-adds-up", &routes);
    let hosted = home.launch(20, &win);
    assert_eq!(seen(&hosted.handle.judge(FAMILY, None)), Refuse(DailyLoss));
    let joined = home.saved("real:WIN*");
    assert_eq!(joined.net_points, points(-1000));
    assert_eq!(joined.gross_loss_points, points(1150));
    assert_eq!(joined.best_points, points(150));
    assert_eq!(
        joined.loss_points(LossBasis::Peak),
        points(700 + 450),
        "the fall from the best is the sum of both"
    );
    assert!(joined.locked.is_some());
}

#[test]
fn a_restart_counts_a_folded_day_once_and_only_what_it_lost_since() {
    let home = Home::new(
        "lock-family-once",
        &ledger("real:WINZ26", [-400, 400, 0, 1], ""),
    );
    drop(home.launch(20, &win));
    let once = home.texts();
    assert_eq!(home.saved("real:WIN*").net_points, points(-400));
    for minutes in [21, 22] {
        drop(home.launch(minutes, &win));
        assert_eq!(home.texts(), once, "a restart changes no byte");
    }

    // A launch with no family in between trades the dated symbol again.
    let dated = RouteAsset {
        asset: "WINZ26",
        ..FAMILY
    };
    for (minutes, pnl, net) in [(30, -300, -700), (40, 200, -700)] {
        let between = home.launch(minutes, &|_| BTreeSet::new());
        (between.handle).record_close(dated, &closed(at(minutes), 1, pnl));
        between.save();
        drop(home.launch(minutes + 5, &win));
        let day = home.saved("real:WIN*");
        assert_eq!(day.net_points, points(net), "a later {pnl}");
    }

    // The next session date starts clean and drops the note.
    let hosted = home.open();
    (hosted.handle).tell(at(60), tomorrow(), ClockTime::hm(9, 0));
    hosted.handle.carry_families(&win);
    hosted.save();
    assert_eq!(home.saved("real:WIN*"), RouteDay::default());
    assert!(!home.day.with_file_name(store::FOLDED_FILE).exists());
}

#[test]
fn another_asset_another_route_and_the_bare_day_are_left_alone() {
    let kept = ["real:WDOZ26", "sim:WINZ26", "demo", "real:WIN*"];
    let routes = ledger("real:WINZ26", [-400, 400, 0, 0], "")
        + &ledger(kept[0], [-100, 100, 0, 1], "")
        + &ledger(kept[1], [-900, 900, 0, 0], "")
        + &ledger(kept[2], [-50, 50, 0, 0], "")
        + &ledger(kept[3], [200, 0, 200, 0], "");
    let home = Home::new("lock-family-others", &routes);
    let before = kept.map(|key| home.saved(key));
    drop(home.launch(20, &win));
    for (key, was) in kept.iter().zip(&before).take(3) {
        assert_eq!(&home.saved(key), was, "{key}");
    }
    assert_eq!(home.saved("real:WIN*").net_points, points(-200));
    assert_eq!(home.saved("sim:WIN*").net_points, points(-900), "its route");
}

#[test]
fn no_family_changes_no_byte() {
    let home = Home::new(
        "lock-family-none",
        &ledger("real:WINZ26", [-400, 400, 0, 1], ""),
    );
    let before = home.texts();
    drop(home.launch(20, &|_| BTreeSet::new()));
    assert_eq!(home.texts(), before);
    assert!(!home.day.with_file_name(store::FOLDED_FILE).exists());
}

/// The day's shape did not change, so a build that refuses a field it does
/// not know still reads the lock.
#[test]
fn the_day_file_gains_no_field_an_older_build_would_refuse() {
    let home = Home::new(
        "lock-family-older",
        &ledger("real:WINZ26", [-1200, 1200, 0, 0], ""),
    );
    drop(home.launch(20, &win));
    let [_, text] = home.texts();
    let file: toml::Table = text.parse().expect("toml");
    let day = file["day"].as_table().expect("a day");
    let named = |table: &toml::Table| table.keys().cloned().collect::<BTreeSet<String>>();
    let fields = ["routes", "rules", "session_date"];
    assert_eq!(named(day), fields.map(str::to_owned).into());
    let known = [
        "best_points",
        "gross_loss_points",
        "locked",
        "losing_streak",
        "net_points",
    ];
    let family = day["routes"]["real:WIN*"].as_table().expect("the family");
    assert_eq!(named(family), known.map(str::to_owned).into());
}

/// Which loss came last cannot be told, so the two runs count as one and a
/// losing last position stands before a later winning one.
#[test]
fn two_losing_runs_count_as_one() {
    let routes = ledger("real:WINZ26", [-100, 100, 0, 1], "")
        + &last("real:WINZ26", 5, -100)
        + &ledger("real:WING27", [-100, 100, 0, 1], "")
        + &last("real:WING27", 10, -100);
    let home = Home::new("lock-family-runs", &routes);
    let hosted = home.launch(20, &win);
    assert_eq!(seen(&hosted.handle.judge(FAMILY, None)), Refuse(Pause));
    assert_eq!(home.saved("real:WIN*").pause_until_ms, Some(at(30)));

    // A run of one goes on, through a later partial of the same position.
    let one = ledger("real:WINZ26", [-100, 100, 0, 1], "") + &last("real:WINZ26", 5, -100);
    let home = Home::new("lock-family-run-goes-on", &one);
    let hosted = home.launch(20, &win);
    let run = |hosted: &store::HostedLock| {
        hosted.save();
        home.saved("real:WIN*").losing_streak
    };
    assert_eq!(run(&hosted), 1);
    (hosted.handle).record_close(FAMILY, &closed(at(5), 1, 40));
    assert_eq!(run(&hosted), 1, "still one losing position");
    (hosted.handle).record_close(FAMILY, &closed(at(25), 1, -40));
    assert_eq!(seen(&hosted.handle.judge(FAMILY, None)), Refuse(Pause));

    let routes = ledger("real:WINZ26", [-100, 100, 0, 1], "")
        + &last("real:WINZ26", 5, -100)
        + &ledger("real:WING27", [300, 0, 300, 0], "")
        + &last("real:WING27", 10, 300);
    let home = Home::new("lock-family-last-lost", &routes);
    let mut rules = only(LockRule::Cutoff);
    rules.cutoff.when_day_negative = false;
    rules.cutoff.at = ClockTime::hm(12, 0);
    let mut day = store::load_day(&home.day).expect("the day reads");
    day.rules = rules;
    store::save_day(&home.day, &day);
    let hosted = home.launch(20, &win);
    (hosted.handle).tell(at(180), today(), ClockTime::hm(12, 0));
    assert_eq!(
        seen(&hosted.handle.judge(FAMILY, None)),
        Refuse(LockRule::Cutoff)
    );
}

#[test]
fn a_stricter_rule_of_a_dated_symbol_judges_the_family_and_no_file_is_rewritten() {
    let home = Home::new("lock-family-rules", "");
    let shared = "[daily_loss]\nenabled = true\nlimit_points = \"1000\"\nbasis = \"net\"\n\
         [stop]\nenabled = true\nmax_points_per_contract = \"300\"\n";
    let dated = "[assets.WINZ26.daily_loss]\nenabled = true\nlimit_points = \"400\"\n\
         basis = \"gross\"\n[assets.WINZ26.max_size]\nenabled = true\ncontracts = \"1\"\n\
         [assets.WING27.daily_loss]\nenabled = true\nlimit_points = \"2000\"\n\
         [assets.WING27.pause]\nenabled = true\nafter_losses = 1\n";
    let own = "[assets.\"WIN*\".daily_loss]\nenabled = true\nlimit_points = \"900\"\n";
    for (name, text, limit) in [
        ("tightened", format!("{shared}{dated}"), 400),
        ("the family's own", format!("{shared}{dated}{own}"), 900),
        ("no dated section", shared.to_owned(), 1000),
    ] {
        std::fs::remove_file(&home.day).ok();
        std::fs::write(&home.rules, &text).expect("written");
        let hosted = home.launch(20, &win);
        let report = hosted.handle.report();
        let rules = report.rules.for_asset("WIN*");
        assert_eq!(rules.daily_loss.limit_points, points(limit), "{name}");
        assert_eq!(report.next_rules, None, "{name}: tomorrow's too");
        assert_eq!(home.texts()[0], text, "{name}: the trader's file");
        report.rules.validate().expect("rules that can be kept");
        if name == "tightened" {
            assert_eq!(rules.daily_loss.basis, LossBasis::Gross);
            assert_eq!(rules.max_size.contracts, points(1));
            assert_eq!(rules.stop.max_points_per_contract, points(300), "shared");
            assert!(rules.max_size.enabled && rules.stop.enabled);
            assert_eq!((rules.pause.enabled, rules.pause.after_losses), (true, 1));
        }
    }
}

/// The note of what was folded is lost or never reached the disk: a loss
/// counts again, a gain does not.
#[test]
fn a_lost_note_never_counts_a_gain_twice() {
    for (row, net, gross, again) in [("gain", 800, 0, 800), ("loss", -300, 300, -600)] {
        let home = Home::new(
            &format!("lock-family-note-{row}"),
            &ledger("real:WINZ26", [net, gross, net.max(0), 0], ""),
        );
        drop(home.launch(20, &win));
        assert_eq!(home.saved("real:WIN*").net_points, points(net), "{row}");
        std::fs::write(home.day.with_file_name(store::FOLDED_FILE), "?").expect("broken");
        drop(home.launch(21, &win));
        let day = home.saved("real:WIN*");
        assert_eq!(day.net_points, points(again), "{row}");
        assert_eq!(day.loss_points(LossBasis::Peak), points(-again.min(0)));
    }
}

/// One contract was flattened today; the other's position still has the
/// family's own auto-flatten to close it.
#[test]
fn a_flattened_contract_leaves_the_familys_auto_flatten_armed() {
    let flattened = format!("flattened = {{ at_ms = {OPEN_MS}, loss_points = \"1100\" }}");
    let home = Home::new(
        "lock-family-flatten",
        &ledger("real:WINZ26", [-1100, 1100, 0, 0], &flattened),
    );
    let hosted = home.launch(20, &win);
    let seat = hosted.handle.seat();
    seat.tell_open(FAMILY, Some(points(-10)));
    assert!(hosted.handle.check_flatten(FAMILY).is_some(), "it fires");
    assert_eq!(hosted.handle.check_flatten(FAMILY), None, "once");
    hosted.save();
    let again = home.launch(21, &win);
    assert_eq!(again.handle.check_flatten(FAMILY), None, "nor after");
}

/// The rules a family is given follow every edit and restore, and an edit of
/// the form they were shown in never writes them as the trader's own.
#[test]
fn the_rules_a_family_was_given_follow_the_traders_edits() {
    let shared = |limit: i64| loss_on(LossBasis::Net, limit);
    let mut set = shared(1000);
    set.assets.insert("WINZ26".to_owned(), only(MaxSize));
    let limit = |rules: &LockRules| rules.for_asset("WIN*").daily_loss.limit_points;

    let home = Home::new("lock-family-edit", "");
    std::fs::remove_file(&home.day).expect("no day yet");
    std::fs::write(&home.rules, toml::to_string(&set).expect("toml")).expect("written");
    let hosted = home.launch(20, &win);
    let report = hosted.handle.report();
    assert!(report.rules.for_asset("WIN*").max_size.enabled, "given");
    let mut form = report.wanted().clone();
    assert!(!form.assets.contains_key("WIN*"), "an edit starts without");
    form.daily_loss.limit_points = points(600);
    hosted.handle.set_rules(form).expect("a tighter limit");
    let rules = hosted.handle.report().rules;
    assert_eq!(limit(&rules), points(600), "the shared edit reaches it");
    assert!(rules.for_asset("WIN*").max_size.enabled);
    hosted.save();
    let file = store::load_rules(&home.rules);
    assert!(!file.assets.contains_key("WIN*"), "never the trader's own");
    assert_eq!(limit(&file), points(600));

    let mut own = hosted.handle.report().wanted().clone();
    own.assets.insert("WIN*".to_owned(), shared(900));
    hosted.handle.set_rules(own).expect("his own section");
    assert_eq!(limit(&hosted.handle.report().rules), points(900));

    // A contract's section set later is asked for, and today's while quiet.
    let mut added = shared(1000);
    added.assets.insert("WING27".to_owned(), shared(400));
    hosted.handle.set_rules(added).expect("a new section");
    assert!(hosted.handle.families_stale(), "the host is asked again");
    let seat = hosted.handle.seat();
    seat.tell_open(FAMILY, None);
    hosted.handle.carry_families(&win);
    (hosted.handle).tell(at(21), today(), ClockTime::hm(9, 0));
    assert!(!hosted.handle.families_stale());
    assert_eq!(limit(&hosted.handle.report().rules), points(400));
}

/// Restoring the rules that last read brings back what judged the family,
/// given or written for it, and the trader's own section stays in his file.
#[test]
fn a_restore_brings_back_the_familys_rules() {
    let mut given = loss_on(LossBasis::Net, 1000);
    (given.assets).insert("WINZ26".to_owned(), loss_on(LossBasis::Net, 400));
    let mut own = loss_on(LossBasis::Net, 1000);
    (own.assets).insert("WIN*".to_owned(), loss_on(LossBasis::Net, 400));
    for (row, set) in [("given", given), ("own", own)] {
        let home = Home::new(&format!("lock-family-restore-{row}"), "");
        std::fs::remove_file(&home.day).expect("no day yet");
        std::fs::write(&home.rules, toml::to_string(&set).expect("toml")).expect("written");
        let first = home.launch(20, &win);
        let dated = RouteAsset {
            asset: "WINZ26",
            ..FAMILY
        };
        (first.handle).record_close(dated, &closed(at(20), 1, -10));
        first.save();
        drop(first);
        std::fs::write(&home.rules, "?").expect("broken by hand");
        let hosted = home.launch(21, &win);
        (hosted.handle.restore_last_good(Actor::Trader)).expect("restored");
        hosted.save();
        assert_eq!(store::load_rules(&home.rules), set, "{row}: his file");
        let limit = |rules: &LockRules| rules.for_asset("WIN*").daily_loss.limit_points;
        assert_eq!(limit(&hosted.handle.report().rules), points(400), "{row}");
        (hosted.handle).tell(at(22), tomorrow(), ClockTime::hm(9, 0));
        let next = hosted.handle.report().rules;
        assert_eq!(limit(&next), points(400), "{row}: the next session");
    }
}
