//! The session: when its state counts as read, and when it is lost.

use quantick_broker_plugin::ExecEvent;
use quantick_broker_plugin::machine::{
    ENTRIES_BLOCKED, LINK_DOWN, NO_ACCOUNT, NO_STATE, NOT_NETTING, WAIT_MS,
};
use quantick_plugin_protocol::{
    EntryGate, HostToPluginMsg, MarginMode, PluginToHostMsg, TradeMode,
};
use quantick_trading::{LinkState, VenueNotice};

use crate::rig::{
    LOGIN, OTHER, OTHER_CHART, Rig, SYMBOL, account, account_of, broker_link, config, dec, gate,
    position, position_on, refused, said,
};

#[test]
fn nothing_but_a_watch_and_reads_is_ever_sent() {
    let mut rig = Rig::ready();
    rig.after(WAIT_MS);
    rig.hear(refused(None));
    rig.after(2_000);
    rig.core.set_symbol(OTHER_CHART);
    rig.after(2_000);
    rig.connect(LOGIN + 1);
    for (_, message) in &rig.log {
        assert!(
            matches!(
                message,
                HostToPluginMsg::ExecWatch { .. } | HostToPluginMsg::ExecSnapshotRequest { .. }
            ),
            "{message:?}"
        );
    }
}

#[test]
fn a_first_session_is_up_once_its_account_and_snapshot_are_read() {
    let mut rig = Rig::unconnected(config());
    assert_eq!(rig.core.link_state(), LinkState::NeverConnected);
    rig.connect(LOGIN);
    assert_eq!(rig.core.link_state(), LinkState::NeverConnected);
    assert!(!rig.core.is_read());
    rig.snapshot(0);
    assert_eq!(rig.core.link_state(), LinkState::Up);
    assert!(rig.core.is_read());
    assert_eq!(rig.core.entry_block(), None);
}

#[test]
fn a_snapshot_before_the_account_is_named_is_not_read() {
    let mut rig = Rig::unconnected(config());
    rig.start_session();
    rig.say(broker_link(true));
    rig.snapshot(2);
    assert!(!rig.core.is_read());
    assert_eq!(rig.net(), dec(0));
}

#[test]
fn a_new_session_is_asked_and_told_under_its_own_number() {
    let mut rig = Rig::ready();
    let before = rig.log.len();
    rig.hear(ExecEvent::Disconnected);
    rig.after(2_000);
    assert_eq!(rig.log.len(), before, "nobody is there to send to");
    rig.connect(LOGIN);
    assert!(rig.log[before..].iter().all(|(session, _)| *session == 2));
    assert!(rig.log.len() >= before + 2, "a watch and a read");
}

#[test]
fn an_ended_session_is_lost_at_once_and_its_state_kept_as_last_known() {
    let mut rig = Rig::open(config(), 2);
    let events = rig.hear(ExecEvent::Disconnected);
    assert_eq!(said(&events, |n| *n == VenueNotice::LinkLost), 1);
    assert_eq!(rig.core.link_state(), LinkState::Lost);
    assert_eq!(rig.core.entry_block(), Some(LINK_DOWN));
    assert!(!rig.core.is_read());
    assert_eq!(rig.net(), dec(2));

    rig.connect(LOGIN);
    assert_eq!(rig.core.entry_block(), Some(NO_STATE));
    let events = rig.snapshot(2);
    assert_eq!(said(&events, |n| *n == VenueNotice::LinkRestored), 1);
    assert_eq!(rig.core.entry_block(), None);
}

#[test]
fn a_session_replaced_without_a_goodbye_is_lost_too() {
    let mut rig = Rig::ready();
    let events = rig.start_session();
    assert_eq!(said(&events, |n| *n == VenueNotice::LinkLost), 1);
    assert_eq!(rig.core.entry_block(), Some(LINK_DOWN));
}

#[test]
fn six_silent_seconds_lose_the_session_and_one_word_finds_it_again() {
    let mut rig = Rig::ready();
    rig.after(WAIT_MS - 1);
    assert_eq!(rig.core.link_state(), LinkState::Up);
    let events = rig.after(1);
    assert_eq!(said(&events, |n| *n == VenueNotice::LinkLost), 1);
    assert_eq!(rig.core.entry_block(), Some(LINK_DOWN));

    let before = rig.asked().len();
    rig.say(PluginToHostMsg::Pong { seq: 1 });
    assert_eq!(rig.asked().len(), before + 1, "its state is read anew");
    assert_eq!(rig.core.entry_block(), Some(NO_STATE));
    rig.snapshot(0);
    assert_eq!(rig.core.entry_block(), None);
}

#[test]
fn a_pong_is_a_sign_of_life() {
    let mut rig = Rig::ready();
    for seq in 0..5 {
        rig.after(WAIT_MS - 1);
        rig.say(PluginToHostMsg::Pong { seq });
    }
    assert_eq!(rig.core.link_state(), LinkState::Up);
}

#[test]
fn what_waited_while_the_caller_was_away_was_not_silence() {
    let mut rig = Rig::ready();
    rig.now_ms += 60_000;
    rig.core.tell_time(rig.now_ms);
    rig.say(PluginToHostMsg::Pong { seq: 1 });
    rig.after(0);
    assert_eq!(rig.core.link_state(), LinkState::Up);
}

#[test]
fn a_clock_set_back_counts_as_silence() {
    let mut rig = Rig::ready();
    rig.after(-500);
    assert_eq!(rig.core.link_state(), LinkState::Lost);
}

#[test]
fn a_broker_the_plugin_lost_is_read_again_once_it_is_back() {
    let mut rig = Rig::open(config(), 2);
    rig.say(broker_link(false));
    assert_eq!(rig.core.link_state(), LinkState::Lost);
    let before = rig.asked().len();
    rig.after(2_000);
    assert_eq!(rig.asked().len(), before, "it would not know");
    rig.say(broker_link(true));
    assert_eq!(rig.asked().len(), before + 1);
    assert_eq!(rig.core.entry_block(), Some(NO_STATE));
    rig.snapshot(2);
    assert_eq!(rig.core.link_state(), LinkState::Up);
}

#[test]
fn an_answer_asked_for_before_the_loss_says_nothing_after_it() {
    let mut rig = Rig::ready();
    rig.after(1_000);
    rig.core.ask();
    rig.after(0);
    let old = *rig.asked().last().unwrap();
    rig.say(broker_link(false));
    rig.say(broker_link(true));
    rig.answer_to(old, SYMBOL, &[], position(9), true);
    assert!(!rig.core.is_read());
    assert_eq!(rig.net(), dec(0));
}

#[test]
fn a_snapshot_nobody_asked_for_is_not_read() {
    let mut rig = Rig::ready();
    let never = rig.asked().last().unwrap() + 1;
    rig.answer_to(never, SYMBOL, &[], position(9), true);
    assert_eq!(rig.net(), dec(0));
}

#[test]
fn another_login_takes_nothing_over_from_the_last() {
    let mut rig = Rig::open(config(), 2);
    let old = *rig.asked().last().unwrap();
    let events = rig.say(account(LOGIN + 1));
    assert_eq!(said(&events, |n| *n == VenueNotice::AccountChanged), 1);
    assert_eq!(rig.net(), dec(0));
    assert_eq!(rig.core.entry_block(), Some(NO_STATE));
    rig.answer_to(old, SYMBOL, &[], position(2), true);
    assert_eq!(rig.net(), dec(0), "asked for on the other login");
    rig.next_snapshot(-1);
    assert_eq!(rig.net(), dec(-1));
    assert_eq!(rig.core.account().unwrap().login, LOGIN + 1);
}

#[test]
fn the_same_login_on_another_server_or_with_other_money_is_another_account() {
    let mut as_real = config();
    as_real.treat_as_real = true;
    for (config, server, mode) in [
        (config(), "example-other", TradeMode::Demo),
        (config(), "example-demo", TradeMode::Real),
        (as_real, "example-demo", TradeMode::Real),
    ] {
        let mut rig = Rig::open(config, 2);
        let events = rig.say(account_of(LOGIN, server, mode, MarginMode::Netting));
        assert_eq!(said(&events, |n| *n == VenueNotice::AccountChanged), 1);
        assert_eq!(rig.net(), dec(0));
        assert_eq!(rig.core.entry_block(), Some(NO_STATE));
    }
}

#[test]
fn another_login_after_a_reconnect_is_noticed() {
    let mut rig = Rig::open(config(), 2);
    rig.hear(ExecEvent::Disconnected);
    let events = rig.connect(LOGIN + 1);
    assert_eq!(said(&events, |n| *n == VenueNotice::AccountChanged), 1);
    assert_eq!(rig.net(), dec(0));
}

#[test]
fn a_refused_line_that_may_have_changed_the_place_closes_the_gate() {
    for (kind, sentence) in [
        (None, LINK_DOWN),
        (Some("exec_link"), LINK_DOWN),
        (Some("exec_account"), NO_ACCOUNT),
    ] {
        let mut rig = Rig::ready();
        let events = rig.hear(refused(kind));
        let told = |n: &VenueNotice| *n == VenueNotice::AccountRefused(NO_ACCOUNT);
        let of_account = usize::from(kind != Some("exec_link"));
        assert_eq!(said(&events, told), of_account, "{kind:?}");
        rig.after(1_000);
        rig.snapshot(0);
        assert_eq!(rig.core.entry_block(), Some(sentence), "{kind:?}");

        rig.say(broker_link(true));
        rig.say(account(LOGIN));
        rig.say(gate(EntryGate::Allowed));
        rig.after(1_000);
        rig.snapshot(0);
        assert_eq!(rig.core.entry_block(), None, "{kind:?}: said again");
    }
}

#[test]
fn an_account_whose_server_breaks_the_rules_is_not_taken() {
    for server in ["", " example-demo"] {
        let mut rig = Rig::ready();
        let broken = account_of(LOGIN, server, TradeMode::Demo, MarginMode::Netting);
        let events = rig.say(broken);
        let told = |n: &VenueNotice| *n == VenueNotice::AccountRefused(NO_ACCOUNT);
        assert_eq!(said(&events, told), 1, "{server:?}");
        rig.next_snapshot(0);
        assert_eq!(rig.core.entry_block(), Some(NO_ACCOUNT), "{server:?}");
        rig.say(account(LOGIN));
        rig.next_snapshot(0);
        assert_eq!(rig.core.entry_block(), None, "{server:?}: said again");
    }
}

#[test]
fn an_account_left_and_come_back_to_is_read_from_the_start() {
    let mut rig = Rig::open(config(), 2);
    rig.say(account(LOGIN + 1));
    rig.say(account(LOGIN));
    assert_eq!(rig.net(), dec(0));
    assert_eq!(rig.core.entry_block(), Some(NO_STATE));
    rig.next_snapshot(3);
    assert_eq!(rig.net(), dec(3));
}

#[test]
fn a_refused_line_that_may_have_blocked_entries_blocks_them() {
    let mut rig = Rig::ready();
    rig.hear(refused(Some("exec_status")));
    rig.after(1_000);
    rig.snapshot(0);
    assert_eq!(rig.core.entry_block(), Some(ENTRIES_BLOCKED));
}

#[test]
fn a_silence_blocks_before_the_tick_that_notes_it() {
    let mut rig = Rig::ready();
    rig.core.tell_time(rig.now_ms + 60_000);
    assert_eq!(rig.core.entry_block(), Some(LINK_DOWN));
}

#[test]
fn a_new_balance_changes_nothing_else() {
    let mut rig = Rig::open(config(), 2);
    assert!(rig.say(account(LOGIN)).is_empty());
    assert_eq!(rig.net(), dec(2));
    assert!(rig.core.is_read());
}

#[test]
fn an_account_that_does_not_net_is_refused_in_words_once_a_session() {
    let hedges = || account_of(LOGIN, "example-demo", TradeMode::Demo, MarginMode::Hedging);
    let mut rig = Rig::unconnected(config());
    rig.start_session();
    rig.say(broker_link(true));
    let refused = |n: &VenueNotice| *n == VenueNotice::AccountRefused(NOT_NETTING);
    assert_eq!(said(&rig.say(hedges()), refused), 1);
    assert_eq!(said(&rig.say(hedges()), refused), 0);
}

#[test]
fn another_symbol_is_watched_and_read_from_the_start() {
    let mut rig = Rig::open(config(), 2);
    let old = *rig.asked().last().unwrap();
    rig.core.set_symbol(OTHER_CHART);
    assert_eq!(rig.net(), dec(0));
    assert_eq!(rig.core.mark_price(), None);
    assert_eq!(rig.core.entry_block(), Some(NO_STATE));
    rig.after(1_000);
    let watched = HostToPluginMsg::ExecWatch {
        symbol: OTHER.to_owned(),
    };
    assert!(rig.log.contains(&(1, watched)));

    rig.answer_to(old, SYMBOL, &[], position(2), true);
    assert!(!rig.core.is_read(), "the symbol left behind");
    let asked = *rig.asked().last().unwrap();
    rig.answer_to(asked, OTHER, &[], position_on(OTHER, 1), true);
    assert_eq!(rig.net(), dec(1));
}

#[test]
fn request_numbers_only_rise_and_start_above_the_time() {
    let mut rig = Rig::ready();
    rig.after(5_000);
    rig.core.ask();
    rig.core.ask();
    rig.after(-3_000);
    rig.core.ask();
    rig.after(0);
    let asked = rig.asked();
    assert!(asked[0] > 1_000, "{asked:?}");
    assert!(asked.windows(2).all(|pair| pair[0] < pair[1]), "{asked:?}");
}
