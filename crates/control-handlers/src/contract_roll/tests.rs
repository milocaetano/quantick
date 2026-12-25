#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(clippy::unreachable)]
use super::*;
use crate::market_tab::FeedSelection;
use crate::market_tab::RecoveredFeed;
use crate::market_tab::{LentTab, MarketTab, MarketTabHost, SourceOutcome};
use crate::test_support::run_call;
use crate::test_support::{FAKE_DEFAULT_REACH, FakeAccess, FakeWindow, fake_config};
use quantick_session::{HistoryAct, HistoryOutcome, SessionSnapshot};
use quantick_sources::history_reach::HistoryReach;
use quantick_sources::recovery::Recovery;
use quantick_stores::config::AppConfig;

/// The one tab and what its feed does on a switch.
struct Contract {
    symbol: String,
    replay: bool,
    paper_open: bool,
    /// Why the tab may not leave its asset.
    held: Option<String>,
    switches: usize,
    /// What the venue does not list: the feed reports one of these as
    /// unlisted as soon as the tab is on it, and connects on anything else.
    delisted: Vec<String>,
    auto: AutoRoll,
    /// What the last attach explained: the roll the link's notice now names.
    explained: Option<(String, String)>,
    /// The tab's switch snaps the selection back, as one whose feed left
    /// the config does.
    stuck: bool,
}

/// A window of one tab, id 7.
struct Window {
    tab: Contract,
    config: AppConfig,
    gesture: bool,
    carries: Vec<(String, String, String)>,
    default: HistoryReach,
}

impl Window {
    fn on(symbol: &str) -> Self {
        Self {
            tab: Contract {
                symbol: symbol.into(),
                replay: false,
                paper_open: false,
                held: None,
                switches: 0,
                delisted: Vec::new(),
                auto: AutoRoll::default(),
                explained: None,
                stuck: false,
            },
            config: fake_config(&[(
                "venue",
                &["AAAZ26", "AAAG27", "AAAJ27"],
                &[("AAAZ26", "AAAG27"), ("AAAG27", "AAAJ27")],
            )]),
            gesture: false,
            carries: Vec::new(),
            default: FAKE_DEFAULT_REACH,
        }
    }
}
crate::test_support::fake_tab_directory!(Window, |_host| [7]);
impl MarketTab for Contract {
    fn market(&self) -> FeedSelection {
        FeedSelection {
            feed_id: "venue".into(),
            symbol: self.symbol.clone(),
            replay: self.replay,
        }
    }
    fn switch_market(
        &mut self,
        _config: &AppConfig,
        _feed_id: &str,
        symbol: &str,
    ) -> SourceOutcome {
        self.switches += 1;
        if self.stuck {
            return SourceOutcome::SnappedBack;
        }
        self.symbol = symbol.into();
        // The tab's switch, then the link's attach and drain: the licence
        // follows only its own roll, the attach explains a roll, and a listed
        // contract connects, which disarms.
        self.auto.switched_to(symbol);
        self.explained = self.auto.take_rolled();
        if !self.delisted.contains(&self.symbol) {
            self.auto.disarm();
        }
        SourceOutcome::Applied
    }
    fn paper_open(&self) -> bool {
        self.paper_open
    }
    fn leave_block(&self) -> Option<String> {
        self.held.clone()
    }
    fn unlisted(&self) -> Option<String> {
        (!self.replay && self.delisted.contains(&self.symbol)).then(|| self.symbol.clone())
    }
    fn roll_memory(&mut self) -> &mut AutoRoll {
        &mut self.auto
    }
    fn recover(&mut self, _config: &AppConfig, _recovery: Recovery) -> RecoveredFeed {
        unreachable!("a roll never recovers the feed")
    }
    fn pages_history(&self, _config: &AppConfig) -> bool {
        false
    }
    fn history(&mut self, _config: &AppConfig, _act: HistoryAct) -> HistoryOutcome {
        unreachable!("a roll never presses History")
    }
    fn load_older_candles(
        &mut self,
        _: &AppConfig,
        _: u64,
    ) -> (bool, quantick_sources::candles::OlderCandles) {
        unreachable!("a roll never asks for candles")
    }
    fn session(&self) -> SessionSnapshot {
        unreachable!("a roll never presses History")
    }
}
impl crate::OpenTabs for Window {
    type Tab = Contract;
    type Workspace = Self;
    fn workspace_reads(&self) -> &Self {
        self
    }
    fn tab_count(&self) -> usize {
        1
    }
    fn open_tab(&self, _index: usize) -> Option<&Contract> {
        Some(&self.tab)
    }
    fn config(&self) -> &AppConfig {
        &self.config
    }
    fn rail_magnet(&self) -> bool {
        false
    }
}
impl MarketTabHost for Window {
    fn market_tab_mut(&mut self, _index: usize) -> Option<LentTab<'_>> {
        Some(LentTab {
            tab: &mut self.tab,
            config: &self.config,
            history_default: &mut self.default,
        })
    }
    fn drawing_gesture_on(&self, _feed_id: &str, _from: &str, _to: &str) -> bool {
        self.gesture
    }
    fn carry_market_drawings(&mut self, feed_id: &str, from: &str, to: &str) -> usize {
        // Like the real copy: the second time adds nothing.
        let carry = (feed_id.to_owned(), from.to_owned(), to.to_owned());
        let first = !self.carries.contains(&carry);
        self.carries.push(carry);
        if first { 3 } else { 0 }
    }
}

fn call(window: &mut Window, from: &str) -> Result<Value, ControlError> {
    run_call::<ContractRollInput, _>(
        window,
        &mut FakeAccess::with_budget(0),
        &FakeWindow::assistant(),
        &json!({ "tab_id": "7", "from_symbol": from }),
    )
}

fn precondition(error: &ControlError) -> String {
    error
        .context
        .violated_precondition
        .as_ref()
        .expect("a roll refusal names its precondition")
        .to_string()
}

#[test]
fn a_roll_lands_on_the_configured_contract_after_carrying_the_drawings() {
    let mut window = Window::on("AAAZ26");
    let result = call(&mut window, "AAAZ26").unwrap();
    assert_eq!(result["symbol"], "AAAG27");
    assert_eq!(result["from_symbol"], "AAAZ26");
    assert_eq!(result["changed"], true);
    assert_eq!(result["drawings_carried"], 3);
    assert_eq!(window.tab.switches, 1);
    assert_eq!(
        window.carries,
        [("venue".to_owned(), "AAAZ26".to_owned(), "AAAG27".to_owned())]
    );
}

#[test]
fn a_retry_after_a_lost_answer_does_not_roll_a_contract_further() {
    let mut window = Window::on("AAAZ26");
    call(&mut window, "AAAZ26").unwrap();
    let again = call(&mut window, "AAAZ26").unwrap();
    assert_eq!(again["symbol"], "AAAG27");
    assert_eq!(again["changed"], false);
    assert_eq!(again["drawings_carried"], 0);
    assert_eq!(window.tab.switches, 1, "the retry rolled again");
}

#[test]
fn a_tab_switched_to_the_target_by_hand_still_gets_its_drawings() {
    let mut window = Window::on("AAAG27");
    let result = call(&mut window, "AAAZ26").unwrap();
    assert_eq!(result["changed"], false);
    assert_eq!(result["drawings_carried"], 3);
    assert_eq!(window.tab.switches, 0);
}

#[test]
fn every_refusal_names_its_precondition_and_touches_nothing() {
    let refused = |window: &mut Window, from: &str, expected: &str| {
        let error = call(window, from).unwrap_err();
        assert_eq!(precondition(&error), expected);
        assert_eq!(window.tab.switches, 0);
        assert!(window.carries.is_empty());
    };
    refused(
        &mut Window::on("AAAJ27"),
        "AAAJ27",
        ROLL_CONFIGURED_PRECONDITION,
    );
    refused(&mut Window::on("AAAJ27"), "OTHER", FROM_SYMBOL_PRECONDITION);
    let mut window = Window::on("AAAZ26");
    window.config.feeds[0]
        .symbols
        .retain(|symbol| symbol != "AAAG27");
    refused(&mut window, "AAAZ26", TARGET_OFFERED_PRECONDITION);
    let mut window = Window::on("AAAZ26");
    window.tab.paper_open = true;
    refused(&mut window, "AAAZ26", PAPER_FLAT_PRECONDITION);
    let mut window = Window::on("AAAZ26");
    window.gesture = true;
    refused(&mut window, "AAAZ26", NO_GESTURE_PRECONDITION);
    let mut window = Window::on("AAAZ26");
    window.tab.replay = true;
    refused(&mut window, "AAAZ26", LIVE_SOURCE_PRECONDITION);
}

#[test]
fn the_toolbar_asks_the_same_rule_the_capability_answers_with() {
    assert_eq!(
        target(&Window::on("AAAZ26"), 0),
        Some(Ok("AAAG27".to_owned()))
    );
    assert_eq!(
        target(&Window::on("AAAJ27"), 0),
        Some(Err(RollRefusal::NotConfigured))
    );
    let mut open = Window::on("AAAZ26");
    open.tab.paper_open = true;
    assert_eq!(target(&open, 0), Some(Err(RollRefusal::PaperNotFlat)));
    let mut held = Window::on("AAAZ26");
    held.tab.held = Some("AAAZ26 may have an open position".to_owned());
    assert_eq!(target(&held, 0), Some(Err(RollRefusal::PaperNotFlat)));
}

/// A tab on `symbol`, which the venue no longer lists, with `more` unlisted too.
fn unlisted_on(symbol: &str, more: &[&str]) -> Window {
    let mut window = Window::on(symbol);
    window.tab.delisted = std::iter::once(symbol)
        .chain(more.iter().copied())
        .map(str::to_owned)
        .collect();
    window
}

fn rolled(from: &str, to: &str) -> Option<(String, String)> {
    Some((from.to_owned(), to.to_owned()))
}

#[test]
fn an_unlisted_contract_offers_its_configured_roll_and_the_click_lands_there() {
    let mut window = unlisted_on("AAAZ26", &[]);
    assert_eq!(notice_roll(&window, 0), Some(Ok("AAAG27".to_owned())));
    let (toast, payload) = roll_from_notice(&mut window, 0, "AAAG27").unwrap();
    assert_eq!(toast, "AAAZ26 is no longer listed; rolled to AAAG27");
    assert_eq!(window.tab.symbol, "AAAG27");
    assert_eq!(
        window.carries,
        [("venue".to_owned(), "AAAZ26".to_owned(), "AAAG27".to_owned())],
        "the same roll the palette runs: the drawings come along"
    );
    assert_eq!(
        window.tab.explained,
        rolled("AAAZ26", "AAAG27"),
        "the attach leaves the explanation, not a blank notice"
    );
    assert_eq!(
        payload,
        json!({
            "contract_roll": {
                "tab_id": "7",
                "feed_id": "venue",
                "symbol": "AAAG27",
                "from_symbol": "AAAZ26",
                "changed": true,
                "drawings_carried": 3,
            },
            "trigger": PRESSED_TRIGGER,
        }),
        "feed.contract.roll's own result, and what asked for it"
    );
    assert_eq!(
        roll_from_notice(&mut window, 0, "AAAG27"),
        Err(MarketError::NoUnlistedContract),
        "a second press on a stale popup rolls nothing further"
    );
    assert_eq!(window.tab.switches, 1);
}

/// What a stuck tab's roll to AAAG27 answers: the switch it could not make,
/// and the source owner's reason.
fn snapped_back_toast() -> String {
    refused_switch_toast(
        "AAAG27",
        crate::feed_source::SourceSwitchRefusal::SnappedBack,
    )
}

/// A switch that snaps back rolled nothing: the press and the restored tab
/// both say so, naming the owner's reason, and the roll memory is as it was
/// before the attempt.
#[test]
fn a_switch_that_does_not_land_says_so_and_decides_nothing() {
    let mut window = unlisted_on("AAAZ26", &[]);
    window.tab.stuck = true;
    settle_auto_rolls(&mut window);
    let before = window.tab.auto.clone();
    window.tab.auto.press("AAAG27");
    let settled = settle_auto_rolls(&mut window);
    assert_eq!(settled.notes, [snapped_back_toast()]);
    assert!(settled.rolls.is_empty(), "nothing is journaled");
    assert_eq!(window.tab.auto, before, "nothing decided, the offer kept");
    assert_eq!(window.tab.auto.take_rolled(), None, "no attach explains it");

    let mut window = unlisted_on("AAAZ26", &[]);
    window.tab.stuck = true;
    window.tab.auto.arm("AAAZ26");
    let settled = settle_auto_rolls(&mut window);
    assert_eq!(settled.notes, [snapped_back_toast()]);
    assert!(settled.rolls.is_empty());
    assert!(!window.tab.auto.is_armed(), "it does not retry every frame");
    assert_eq!(
        window.tab.auto.offer().map(|offer| offer.to.clone()),
        Some(Ok("AAAG27".to_owned())),
        "the roll stays on offer for a hand"
    );
    assert!(settle_auto_rolls(&mut window).is_empty(), "said once");
}

#[test]
fn no_usable_successor_leaves_the_notice_as_it_was() {
    // Nothing reported unlisted.
    assert_eq!(notice_roll(&Window::on("AAAZ26"), 0), None);
    // The last configured contract has no successor.
    assert_eq!(notice_roll(&unlisted_on("AAAJ27", &[]), 0), None);
    // The successor is not offered on this feed.
    let mut window = unlisted_on("AAAZ26", &[]);
    window.config.feeds[0]
        .symbols
        .retain(|symbol| symbol != "AAAG27");
    assert_eq!(notice_roll(&window, 0), None);
    assert!(settle_auto_rolls(&mut window).is_empty());
    assert_eq!(window.tab.auto.offer(), None, "nothing is offered either");
    // A report about a contract the tab no longer shows.
    assert_eq!(unlisted_roll(&Window::on("AAAG27"), 0, "AAAZ26"), None);
    // A recording never rolls.
    let mut window = unlisted_on("AAAZ26", &[]);
    window.tab.replay = true;
    assert_eq!(unlisted_roll(&window, 0, "AAAZ26"), None);
}

#[test]
fn a_refused_roll_names_its_reason_and_moves_nothing() {
    let mut window = unlisted_on("AAAZ26", &[]);
    window.tab.paper_open = true;
    assert_eq!(
        notice_roll(&window, 0),
        Some(Err(RollRefusal::PaperNotFlat))
    );
    assert_eq!(
        roll_from_notice(&mut window, 0, "AAAG27"),
        Err(MarketError::Roll(RollRefusal::PaperNotFlat))
    );
    assert_eq!(window.tab.switches, 0);
    assert!(window.carries.is_empty());
}

#[test]
fn every_settle_records_the_offer_the_surfaces_read() {
    let mut window = unlisted_on("AAAZ26", &[]);
    assert!(
        settle_auto_rolls(&mut window).is_empty(),
        "a hand tab waits"
    );
    assert_eq!(
        window.tab.auto.offer(),
        Some(&RollOffer {
            from: "AAAZ26".to_owned(),
            to: Ok("AAAG27".to_owned()),
        })
    );
    window.gesture = true;
    settle_auto_rolls(&mut window);
    assert_eq!(
        window.tab.auto.offer().map(|offer| offer.to.clone()),
        Some(Err(RollRefusal::GestureInFlight.reason())),
        "a refusal is on offer too, with its reason"
    );
}

#[test]
fn a_restored_tab_rolls_itself_along_the_chain_once_per_contract() {
    let mut window = unlisted_on("AAAZ26", &["AAAG27"]);
    window.tab.auto.arm("AAAZ26");
    let settled = settle_auto_rolls(&mut window);
    assert_eq!(
        settled.notes,
        ["AAAZ26 is no longer listed; rolled to AAAG27"]
    );
    assert_eq!(settled.rolls[0]["trigger"], AUTOMATIC_TRIGGER);
    assert_eq!(window.tab.explained, rolled("AAAZ26", "AAAG27"));
    // The next contract is unlisted too: the next report rolls one more step.
    assert_eq!(
        settle_auto_rolls(&mut window).notes,
        ["AAAG27 is no longer listed; rolled to AAAJ27"]
    );
    assert_eq!(window.tab.symbol, "AAAJ27");
    assert!(settle_auto_rolls(&mut window).is_empty());
    assert!(
        !window.tab.auto.is_armed(),
        "a feed that connected disarms the tab"
    );
    assert_eq!(window.tab.switches, 2);
}

#[test]
fn only_the_restored_contract_rolls_by_itself() {
    // Armed for another contract: this one is the trader's.
    let mut window = unlisted_on("AAAZ26", &[]);
    window.tab.auto.arm("AAAJ27");
    assert!(settle_auto_rolls(&mut window).is_empty());
    assert_eq!(window.tab.symbol, "AAAZ26");

    // A restored tab that never connected, switched by hand: the contract it
    // was switched to waits for a press, and so does coming back.
    let mut window = unlisted_on("AAAZ26", &["AAAG27"]);
    window.tab.auto.arm("AAAZ26");
    crate::market_tab::switch_market(&mut window, 0, "venue", "AAAG27");
    assert!(
        !window.tab.auto.is_armed(),
        "a hand switch takes the tab over"
    );
    assert!(settle_auto_rolls(&mut window).is_empty());
    crate::market_tab::switch_market(&mut window, 0, "venue", "AAAZ26");
    assert!(settle_auto_rolls(&mut window).is_empty());
    assert_eq!(window.tab.symbol, "AAAZ26", "no roll without a press");
}

#[test]
fn a_refused_automatic_roll_waits_for_its_reason_to_clear() {
    let mut window = unlisted_on("AAAZ26", &[]);
    window.tab.auto.arm("AAAZ26");
    window.gesture = true;
    assert_eq!(
        settle_auto_rolls(&mut window).notes,
        [waiting_toast(
            "AAAZ26",
            RollRefusal::GestureInFlight.reason()
        )],
        "the refusal is said once"
    );
    assert!(
        settle_auto_rolls(&mut window).is_empty(),
        "and not every frame"
    );
    window.gesture = false;
    window.tab.paper_open = true;
    assert_eq!(
        settle_auto_rolls(&mut window).notes,
        [waiting_toast("AAAZ26", RollRefusal::PaperNotFlat.reason())],
        "another reason is news"
    );
    assert_eq!(window.tab.switches, 0);
    window.tab.paper_open = false;
    assert_eq!(
        settle_auto_rolls(&mut window).notes,
        ["AAAZ26 is no longer listed; rolled to AAAG27"],
        "a refusal decided nothing: the roll runs once it clears"
    );
    assert_eq!(window.tab.symbol, "AAAG27");
}

#[test]
fn arming_again_rolls_a_contract_decided_before() {
    // A restored tab rolled AAAZ26 away; the trader went back to it by hand.
    let mut window = unlisted_on("AAAZ26", &["AAAG27"]);
    window.tab.auto.arm("AAAZ26");
    settle_auto_rolls(&mut window);
    crate::market_tab::switch_market(&mut window, 0, "venue", "AAAZ26");
    // A workspace restored onto this runtime tab again arms it afresh.
    window.tab.auto.arm("AAAZ26");
    assert_eq!(
        settle_auto_rolls(&mut window).notes,
        ["AAAZ26 is no longer listed; rolled to AAAG27"]
    );
}

#[test]
fn a_recording_never_rolls_by_itself() {
    let mut window = unlisted_on("AAAZ26", &[]);
    window.tab.auto.arm("AAAZ26");
    window.tab.replay = true;
    assert!(settle_auto_rolls(&mut window).is_empty());
    assert_eq!(unlisted_roll(&window, 0, "AAAZ26"), None);
    assert_eq!(window.tab.switches, 0);
}

#[test]
fn a_pressed_roll_runs_on_the_next_settle_once_and_is_journaled() {
    let mut window = unlisted_on("AAAZ26", &[]);
    window.tab.auto.arm("AAAZ26");
    window.tab.paper_open = true;
    settle_auto_rolls(&mut window);
    window.tab.paper_open = false;
    window.tab.auto.press("AAAG27");
    let settled = settle_auto_rolls(&mut window);
    assert_eq!(
        settled.notes,
        ["AAAZ26 is no longer listed; rolled to AAAG27"],
        "a hand needs no armed tab"
    );
    assert_eq!(window.tab.symbol, "AAAG27");
    assert!(!window.tab.auto.is_armed(), "a press is a hand");
    let mut access = FakeAccess::with_budget(0);
    let actor = FakeWindow::trader();
    assert_eq!(
        settled.journal(Some((&mut access, &actor))),
        ["AAAZ26 is no longer listed; rolled to AAAG27"]
    );
    assert_eq!(access.events.len(), 1);
    assert_eq!(access.events[0].kind.as_str(), CONTRACT_ROLL_EVENT_KIND);
    assert_eq!(access.events[0].payload["trigger"], PRESSED_TRIGGER);
    assert_eq!(
        access.events[0].payload["contract_roll"]["symbol"],
        "AAAG27"
    );
    assert!(
        settle_auto_rolls(&mut window).is_empty(),
        "the press ran once"
    );

    let mut refused = unlisted_on("AAAZ26", &[]);
    refused.tab.paper_open = true;
    refused.tab.auto.press("AAAG27");
    let settled = settle_auto_rolls(&mut refused);
    assert_eq!(
        settled.notes,
        [RollRefusal::PaperNotFlat.reason()],
        "a refused press says why instead"
    );
    assert!(settled.rolls.is_empty());
    assert_eq!(refused.tab.switches, 0);
}

fn call_journaled(window: &mut Window, from: &str) -> (Result<Value, ControlError>, FakeAccess) {
    let mut access = FakeAccess::with_budget(0);
    let result = run_call::<ContractRollInput, _>(
        window,
        &mut access,
        &FakeWindow::assistant(),
        &json!({ "tab_id": "7", "from_symbol": from }),
    );
    (result, access)
}

/// A capability roll whose switch the source owner does not apply claims no
/// roll: the call fails naming the contract it could not reach and the
/// owner's reason, the tab stays where it was, and nothing is journaled.
#[test]
fn a_capability_roll_the_source_owner_does_not_apply_claims_nothing() {
    let mut window = Window::on("AAAZ26");
    window.tab.stuck = true;
    let (result, access) = call_journaled(&mut window, "AAAZ26");
    assert_eq!(result.unwrap_err().message, snapped_back_toast());
    assert_eq!(window.tab.symbol, "AAAZ26");
    assert_eq!(window.tab.switches, 1);
    assert!(access.events.is_empty(), "nothing is journaled");
}

/// An agent's roll off the contract the feed reports unlisted is the
/// notice's Roll under the caller's name: the attach explains it and the
/// journal says a call asked. A plain calendar roll explains nothing.
#[test]
fn a_capability_roll_off_an_unlisted_contract_leaves_the_notices_note() {
    let mut window = unlisted_on("AAAZ26", &[]);
    window.tab.auto.arm("AAAZ26");
    let (result, access) = call_journaled(&mut window, "AAAZ26");
    let result = result.unwrap();
    assert_eq!(result["symbol"], "AAAG27");
    assert_eq!(result["changed"], true);
    assert_eq!(result["drawings_carried"], 3);
    assert_eq!(
        window.tab.explained,
        rolled("AAAZ26", "AAAG27"),
        "the attach explains the roll, as after a press"
    );
    assert!(
        !window.tab.auto.is_armed(),
        "a call is a hand: the licence ends"
    );
    assert_eq!(access.events.len(), 1);
    assert_eq!(access.events[0].kind.as_str(), CONTRACT_ROLL_EVENT_KIND);
    assert_eq!(
        access.events[0].payload,
        json!({ "contract_roll": result, "trigger": CAPABILITY_TRIGGER })
    );

    let mut plain = Window::on("AAAZ26");
    let (result, access) = call_journaled(&mut plain, "AAAZ26");
    let result = result.unwrap();
    assert_eq!(result["symbol"], "AAAG27");
    assert_eq!(
        plain.tab.explained, None,
        "a listed contract leaves no note"
    );
    assert_eq!(
        access.events[0].payload,
        json!({ "contract_roll": result }),
        "and no trigger"
    );

    let mut stuck = unlisted_on("AAAZ26", &[]);
    stuck.tab.stuck = true;
    let before = stuck.tab.auto.clone();
    let (result, access) = call_journaled(&mut stuck, "AAAZ26");
    assert_eq!(result.unwrap_err().message, snapped_back_toast());
    assert!(access.events.is_empty(), "nothing is journaled");
    assert_eq!(stuck.tab.auto, before, "nothing decided");
}
