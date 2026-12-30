//! The gates of an entry, one closed at a time.

use quantick_broker_plugin::machine::{
    CANCELS_EVERY_ORDER, ENTRIES_BLOCKED, EXPIRED, LINK_DOWN, MODE_REFUSED, NO_STATE, NOT_NETTING,
    POSITION_UNKNOWN, PRICE_GAP, PRICE_UNCHECKED, QUOTE_RECENT_MS, UNMAPPED,
};
use quantick_plugin_protocol::{EntryGate, FlattenCancels, MarginMode, PluginToHostMsg, TradeMode};
use quantick_trading::fake::print_at;
use quantick_trading::{LinkState, VenueEvent, VenueNotice};

use crate::rig::{
    CHART, LOGIN, OTHER, PRICE, Rig, SYMBOL, account_of, broker_link, config, dec, gate, no_net,
    quote,
};

#[test]
fn with_every_gate_open_nothing_blocks() {
    assert_eq!(Rig::ready().core.entry_block(), None);
}

#[test]
fn no_session_blocks() {
    let rig = Rig::unconnected(config());
    assert_eq!(rig.core.entry_block(), Some(LINK_DOWN));
}

#[test]
fn a_plugin_without_its_broker_blocks() {
    let mut rig = Rig::ready();
    rig.say(broker_link(false));
    assert_eq!(rig.core.entry_block(), Some(LINK_DOWN));
}

#[test]
fn a_chart_outside_the_symbol_map_blocks_and_the_link_is_up() {
    let mut rig = Rig::ready();
    rig.core.set_symbol("PETR4");
    rig.after(1_000);
    assert_eq!(rig.core.entry_block(), Some(UNMAPPED));
    assert_eq!(rig.core.link_state(), LinkState::Up);
}

#[test]
fn an_unread_state_blocks() {
    let mut rig = Rig::unconnected(config());
    rig.connect(LOGIN);
    assert_eq!(rig.core.entry_block(), Some(NO_STATE));
}

#[test]
fn an_incomplete_snapshot_leaves_the_state_unread() {
    let mut rig = Rig::unconnected(config());
    rig.connect(LOGIN);
    rig.answer(&[], crate::rig::position(0), false);
    assert_eq!(rig.core.entry_block(), Some(NO_STATE));
}

#[test]
fn an_account_not_known_to_net_blocks() {
    for mode in [MarginMode::Hedging, MarginMode::Unknown] {
        let mut rig = Rig::ready();
        rig.say(account_of(LOGIN, "example-demo", TradeMode::Demo, mode));
        assert_eq!(rig.core.entry_block(), Some(NOT_NETTING), "{mode:?}");
    }
}

#[test]
fn an_account_not_known_to_be_a_demo_blocks() {
    for mode in [TradeMode::Real, TradeMode::Contest, TradeMode::Unknown] {
        let mut rig = Rig::ready();
        rig.say(account_of(LOGIN, "example-demo", mode, MarginMode::Netting));
        rig.next_snapshot(0);
        assert_eq!(rig.core.entry_block(), Some(MODE_REFUSED), "{mode:?}");
    }
}

#[test]
fn a_demo_configured_as_real_blocks() {
    let mut as_real = config();
    as_real.treat_as_real = true;
    assert_eq!(Rig::open(as_real, 0).core.entry_block(), Some(MODE_REFUSED));
}

#[test]
fn a_grant_for_real_accounts_takes_them_and_never_a_contest_or_unread_one() {
    for (treat_as_real, mode, blocked) in [
        (false, TradeMode::Real, None),
        (false, TradeMode::Demo, None),
        (false, TradeMode::Contest, Some(MODE_REFUSED)),
        (false, TradeMode::Unknown, Some(MODE_REFUSED)),
        (true, TradeMode::Real, None),
        (true, TradeMode::Demo, None),
        (true, TradeMode::Contest, Some(MODE_REFUSED)),
        (true, TradeMode::Unknown, Some(MODE_REFUSED)),
    ] {
        let mut allowed = config();
        allowed.allow_real_account = true;
        allowed.treat_as_real = treat_as_real;
        let mut rig = Rig::open(allowed, 0);
        rig.say(account_of(LOGIN, "example-demo", mode, MarginMode::Netting));
        rig.next_snapshot(0);
        let row = format!("{mode:?}, treat_as_real = {treat_as_real}");
        assert_eq!(rig.core.entry_block(), blocked, "{row}");
        let counted = rig.core.account().map(|account| account.trade_mode);
        let expected = if treat_as_real { TradeMode::Real } else { mode };
        // The engine's mode and the wire's are two enums with the same names.
        let counted = counted.map(|mode| format!("{mode:?}"));
        assert_eq!(counted, Some(format!("{expected:?}")), "{row}");
    }
}

#[test]
fn a_contract_past_its_date_blocks_from_that_millisecond() {
    let mut dated = config();
    dated.symbols.get_mut(CHART).unwrap().until_ms = Some(2_000);
    let mut rig = Rig::open(dated, 0);
    rig.after(999);
    assert_eq!(rig.core.entry_block(), None);
    rig.after(1);
    assert_eq!(rig.core.entry_block(), Some(EXPIRED));
}

#[test]
fn a_plugin_that_has_not_said_or_says_no_blocks() {
    let mut rig = Rig::unconnected(config());
    rig.start_session();
    rig.say(broker_link(true));
    rig.say(crate::rig::account(LOGIN));
    rig.after(1_000);
    rig.snapshot(0);
    assert_eq!(rig.core.entry_block(), Some(ENTRIES_BLOCKED));
    rig.say(gate(EntryGate::Allowed));
    assert_eq!(rig.core.entry_block(), None);
    rig.say(gate(EntryGate::Blocked));
    assert_eq!(rig.core.entry_block(), Some(ENTRIES_BLOCKED));
}

#[test]
fn an_unknown_position_blocks() {
    let mut rig = Rig::ready();
    rig.say(PluginToHostMsg::PositionReport(no_net()));
    assert_eq!(rig.core.entry_block(), Some(POSITION_UNKNOWN));
}

fn with_price_check() -> Rig {
    let mut checked = config();
    checked.max_price_gap_percent = Some(dec(1));
    Rig::open(checked, 0)
}

#[test]
fn without_a_price_of_the_contract_the_check_blocks() {
    let mut rig = with_price_check();
    assert_eq!(rig.core.entry_block(), Some(PRICE_UNCHECKED));
    rig.say(quote(OTHER, PRICE));
    assert_eq!(rig.core.entry_block(), Some(PRICE_UNCHECKED));
    rig.say(quote(SYMBOL, PRICE));
    assert_eq!(rig.core.entry_block(), None);
}

#[test]
fn a_price_of_the_contract_older_than_a_minute_blocks() {
    let mut rig = with_price_check();
    rig.say(quote(SYMBOL, PRICE));
    for seq in 0..(QUOTE_RECENT_MS / 5_000) {
        rig.after(5_000);
        rig.say(PluginToHostMsg::Pong {
            seq: seq.unsigned_abs(),
        });
    }
    assert_eq!(rig.core.entry_block(), None);
    rig.after(1);
    assert_eq!(rig.core.entry_block(), Some(PRICE_UNCHECKED));
}

#[test]
fn a_chart_price_further_away_than_allowed_blocks() {
    let mut rig = with_price_check();
    rig.say(quote(SYMBOL, 100_000));
    rig.core.seed(&print_at(2, dec(101_000), 900));
    assert_eq!(rig.core.entry_block(), None, "exactly 1 percent");
    rig.core.seed(&print_at(3, dec(101_001), 901));
    assert_eq!(rig.core.entry_block(), Some(PRICE_GAP));
    rig.core.seed(&print_at(4, dec(98_999), 902));
    assert_eq!(rig.core.entry_block(), Some(PRICE_GAP));
}

#[test]
fn a_contract_price_of_nothing_never_passes_the_check() {
    let mut rig = with_price_check();
    rig.say(quote(SYMBOL, 0));
    assert_eq!(rig.core.entry_block(), Some(PRICE_GAP));
}

#[test]
fn a_plugin_whose_flatten_cancels_every_order_takes_exits_and_no_entry() {
    let mut rig = Rig::unconnected(config());
    rig.execution.flatten_cancels = FlattenCancels::All;
    rig.connect(LOGIN);
    rig.snapshot(2);
    assert_eq!(rig.core.entry_block(), Some(CANCELS_EVERY_ORDER));
    let warning = VenueEvent::Notice(VenueNotice::FlattenCancelsByHand);
    let flatten = rig.press(|core| core.flatten());
    assert_eq!(flatten.first(), Some(&warning));
    assert_eq!(rig.flattens().len(), 1);
}
