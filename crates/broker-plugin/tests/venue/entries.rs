//! What holds a new entry back, each with its own sentence.

use quantick_broker_plugin::machine::{
    ENTRIES_BLOCKED, EXPIRED, FOREIGN_ORDERS, INCOMPATIBLE, LINK_DOWN, NO_ACCOUNT, NO_BRACKET,
    NO_CANCEL_AT, NO_FLAT_ONLY, NO_STATE, NO_STATUS, NOT_NETTING, OFF_GRID, PRICE_GAP,
    PRICE_UNCHECKED, UNMAPPED,
};
use quantick_engine::Side;
use quantick_plugin_protocol::{EntryGate, MarginMode, OrderStatus, PluginToHostMsg, StopStyle};
use quantick_trading::reconcile::ACCOUNT_UNREAD;
use quantick_trading::{
    Bracket, BrokerVenue, LinkState, OrderIntent, TradeMode, TradingVenue, VenueEvent, VenueNotice,
};

use crate::rig::{
    CHART, PRICE, Rig, account, blocked, config, dec, execution, foreign, gate, position, quote,
};

#[test]
fn the_link_is_up_only_after_the_account_and_a_complete_snapshot() {
    let mut rig = Rig::unconnected(config());
    let block = |rig: &Rig| rig.venue.entry_block();
    assert_eq!(block(&rig), Some(LINK_DOWN));
    rig.plugin.connect(execution(StopStyle::Market));
    rig.poll();
    let link = |up| PluginToHostMsg::ExecLink {
        up,
        sentence: (!up).then(|| "Broker offline.".to_owned()),
    };
    rig.say(link(true));
    assert_eq!(block(&rig), Some(NO_ACCOUNT));
    rig.say(account(100_200, MarginMode::Netting));
    assert_eq!(block(&rig), Some(NO_STATE));
    rig.answer(&[], position(0), false);
    assert_eq!(rig.venue.link_state(), LinkState::NeverConnected);
    rig.next_snapshot(&[], 0);
    assert_eq!(rig.venue.link_state(), LinkState::Up);
    assert_eq!(block(&rig), Some(NO_STATUS), "it has not said it takes any");
    rig.say(gate(EntryGate::Allowed, None));
    assert_eq!(block(&rig), None);

    let lost = rig.say(link(false));
    assert_eq!(lost, [VenueEvent::Notice(VenueNotice::LinkLost)]);
    assert_eq!(block(&rig), Some(LINK_DOWN));
    assert_eq!(rig.venue.status_line(), Some("Broker offline."));
    rig.say(link(true));
    let back = rig.snapshot(&[], 0);
    assert_eq!(back, [VenueEvent::Notice(VenueNotice::LinkRestored)]);
    assert_eq!(block(&rig), None);
}

#[test]
fn a_silent_session_is_lost_and_comes_back_with_a_fresh_snapshot() {
    let mut rig = Rig::ready();
    rig.after(5_000);
    rig.say(PluginToHostMsg::Pong { seq: 1 });
    rig.after(5_999);
    assert_eq!(rig.venue.link_state(), LinkState::Up, "a pong is a sign");
    let events = rig.after(6_000);
    assert_eq!(events, [VenueEvent::Notice(VenueNotice::LinkLost)]);
    assert_eq!(rig.venue.entry_block(), Some(LINK_DOWN));
    rig.say(PluginToHostMsg::Pong { seq: 2 });
    assert_eq!(rig.venue.entry_block(), Some(NO_STATE));
    rig.snapshot(&[], 0);
    assert_eq!(rig.venue.entry_block(), None);
}

#[test]
fn the_account_is_real_unless_the_config_trusts_the_plugin() {
    for (treat_as_real, mode) in [(true, TradeMode::Real), (false, TradeMode::Demo)] {
        let mut config = config();
        config.treat_as_real = treat_as_real;
        let rig = Rig::open(config, &[], 0);
        assert_eq!(rig.venue.account().map(|a| a.trade_mode), Some(mode));
    }
}

#[test]
fn a_hedging_account_is_refused_and_another_account_carries_nothing_over() {
    let mut rig = Rig::long(2);
    let events = rig.say(account(777, MarginMode::Hedging));
    assert_eq!(
        events,
        [
            VenueEvent::Notice(VenueNotice::AccountChanged),
            VenueEvent::Notice(VenueNotice::AccountRefused(NOT_NETTING)),
        ]
    );
    assert_eq!(rig.net(), 0);
    assert_eq!(rig.venue.entry_block(), Some(NOT_NETTING));
}

#[test]
fn a_plugin_of_another_version_is_never_written_to() {
    let mut rig = Rig::unconnected(config());
    let mut hello = execution(StopStyle::Limit);
    hello.version = 2;
    rig.plugin.connect(hello);
    rig.poll();
    assert_eq!(rig.venue.entry_block(), Some(INCOMPATIBLE));
    assert_eq!(rig.venue.flatten(), blocked(INCOMPATIBLE));
    assert!(rig.sent().is_empty());
}

#[test]
fn each_block_has_its_sentence_and_ends_with_its_cause() {
    let mut rig = Rig::ready();
    let mut inferred = position(0);
    inferred.inferred = true;
    let said = PluginToHostMsg::PositionReport;
    let order = |status| PluginToHostMsg::OrderReport(foreign(None, status, 0));
    let rows = [
        (
            gate(EntryGate::Blocked, None),
            ENTRIES_BLOCKED,
            gate(EntryGate::Allowed, None),
        ),
        (
            order(OrderStatus::Working),
            FOREIGN_ORDERS,
            order(OrderStatus::Cancelled),
        ),
        (said(inferred), ACCOUNT_UNREAD, said(position(0))),
    ];
    for (cause, sentence, end) in rows {
        rig.say(cause);
        assert_eq!(rig.venue.entry_block(), Some(sentence));
        rig.say(end);
        assert_eq!(rig.venue.entry_block(), None, "after: {sentence}");
    }
}

#[test]
fn the_symbol_map_decides_what_an_entry_may_trade() {
    let mut mapped = config();
    let until = 10_000;
    mapped.symbols.get_mut(CHART).unwrap().until_ms = Some(until);
    let mut rig = Rig::open(mapped, &[], 2);
    rig.poll();
    assert_eq!(rig.venue.entry_block(), None);
    rig.now_ms = until;
    rig.say(PluginToHostMsg::Pong { seq: 1 });
    rig.after(0);
    assert_eq!(rig.venue.entry_block(), Some(EXPIRED));
    assert_eq!(rig.net(), 2, "an open position never leaves the screen");

    rig.venue.set_symbol("PETR4");
    assert_eq!(rig.venue.entry_block(), Some(UNMAPPED));
    assert_eq!(rig.net(), 0);
    assert_eq!(
        rig.venue.link_state(),
        LinkState::Up,
        "a chart is not a link"
    );
}

#[test]
fn the_two_prices_must_be_near_for_an_entry() {
    let mut checked = config();
    checked.max_price_gap_percent = Some(dec(1));
    let mut rig = Rig::open(checked, &[], 0);
    let rows = [
        (None, Some(PRICE_UNCHECKED)),
        (Some(PRICE), None),
        (Some(PRICE + 1_600), None),
        (Some(PRICE + 1_700), Some(PRICE_GAP)),
        (Some(PRICE - 1_700), Some(PRICE_GAP)),
    ];
    for (last, block) in rows {
        if let Some(last) = last {
            rig.say(quote(last));
        }
        assert_eq!(rig.venue.entry_block(), block, "last {last:?}");
    }
}

#[test]
fn what_the_venue_cannot_hold_is_refused_in_words() {
    let limit = OrderIntent::limit(Side::Buy, dec(1), dec(PRICE - 100));
    let stopped = Bracket::whole(Some(dec(PRICE - 200)), None);
    let rows = [
        (limit.with_bracket(stopped), NO_BRACKET),
        (limit.with_cancel_at(Some(dec(PRICE + 100))), NO_CANCEL_AT),
        (limit.only_when_flat(), NO_FLAT_ONLY),
        (
            OrderIntent::limit(Side::Buy, dec(1), dec(PRICE - 101)),
            OFF_GRID,
        ),
    ];
    let mut rig = Rig::ready();
    rig.sent();
    for (intent, sentence) in rows {
        assert_eq!(rig.venue.submit(intent), blocked(sentence));
    }
    assert!(rig.sent().is_empty());
}
