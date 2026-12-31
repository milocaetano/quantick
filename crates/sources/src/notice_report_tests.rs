use super::*;
/// The report for a bare notice, with nothing inferred on top.
fn plain(notice: &FeedNotice) -> Option<Report<'_>> {
    report(notice, None)
}

/// A feed with nothing of its own to say, so the stall is the whole story.
const CLEAR: FeedNotice = FeedNotice::Clear;

/// The report an inferred stall produces on such a feed.
fn from_stall(stall: &Stall) -> Report<'_> {
    report(&CLEAR, Some(stall)).expect("a stall speaks")
}

/// The stall the tests below escalate into.
fn silent_stall() -> Stall {
    Stall {
        headline: "MetaTrader 5 — B3 has sent nothing for 4 min".to_owned(),
        next_step: "If the market is open, check the terminal.".to_owned(),
        primary: Recovery::Reload,
        needs_attention: false,
    }
}

#[test]
fn a_clear_notice_says_nothing() {
    assert!(plain(&FeedNotice::Clear).is_none());
    assert!(plain(&FeedNotice::Connected).is_none());
}
#[test]
fn progress_never_reaches_the_corner() {
    let working = FeedNotice::working("starting the MetaTrader bridge");
    let report = plain(&working).expect("progress is worth saying");
    assert_eq!(
        report.severity,
        Severity::Progress,
        "a first connection is not an outage"
    );
    assert!(
        !report.is_offline(),
        "the loading overlay owns a wait; the corner would say it twice"
    );

    let reconnecting = FeedNotice::reconnecting("Binance disconnected — reconnecting");
    let report = plain(&reconnecting).expect("a reconnect is worth saying");
    assert!(!report.is_offline());
}
#[test]
fn every_fault_lands_in_the_corner() {
    let attention = FeedNotice::attention("MetaTrader 5 is not running", "Open the terminal.");
    let named = plain(&attention).expect("a named reason is always worth saying");
    assert!(
        named.is_offline(),
        "the reason the provider named is an outage like any other"
    );
    assert!(named.needs_user, "and it needs a person");

    let silent = silent_stall();
    let inferred = from_stall(&silent);
    assert!(
        inferred.is_offline(),
        "so is a tape that stopped without anyone saying why"
    );
}
#[test]
fn a_stall_wins_over_the_progress_it_escalated() {
    let notice = FeedNotice::working("connecting to MetaTrader 5");
    let stall = Stall {
        headline: "MetaTrader 5 — B3 has not connected in 30 s".to_owned(),
        next_step: "Check that MetaTrader 5 is running.".to_owned(),
        primary: Recovery::Reconnect,
        needs_attention: true,
    };
    let report = report(&notice, Some(&stall)).expect("a stall is worth saying");
    assert_eq!(report.headline, stall.headline);
    assert_eq!(report.next_step, Some(stall.next_step.as_str()));
    assert!(
        report.is_offline(),
        "an escalated progress notice is no longer progress"
    );
}
#[test]
fn a_roll_offer_comes_first_and_the_pair_stays_whole() {
    let notice = FeedNotice::attention("MetaTrader does not list WINV26", "Add it.")
        .with_unlisted(Some("WINV26".to_owned()));
    let bare = plain(&notice).expect("an attention speaks");
    assert_eq!(bare.roll, None, "the notice alone offers no roll");
    assert_eq!(bare.next_step_text().as_deref(), Some("Add it."));

    let offered = bare.with_roll(Some(RollNote::To("WINZ26")));
    assert_eq!(offered.roll_target(), Some("WINZ26"));
    assert_eq!(roll_label("WINZ26"), "Roll to WINZ26");
    assert_eq!(offered.next_step_text().as_deref(), Some("Add it."));
    assert_eq!(offered.headline, bare.headline, "today's words stay");
    assert_eq!(
        (offered.primary, offered.primary.other()),
        (Recovery::Reconnect, Recovery::Reload),
        "Reconnect and Reload both stay reachable beside the roll"
    );
    let roll = NoticeAction::Roll("WINZ26".to_owned());
    assert_eq!(roll.label(), "Roll to WINZ26");
    assert_eq!(roll.cost(), ROLL_CAPTION);
    assert_eq!(NoticeAction::Reconnect.label(), "Reconnect");
    assert_eq!(NoticeAction::Reconnect.cost(), Recovery::Reconnect.cost());
    assert_eq!(NoticeAction::Reload.label(), "Reload");

    let refused = bare.with_roll(Some(RollNote::Refused("Finish the drawing gesture first")));
    assert_eq!(
        refused.roll_target(),
        None,
        "a refused roll offers no button"
    );
    assert_eq!(
        refused.next_step_text().as_deref(),
        Some("Add it.\nCannot roll to the next contract: Finish the drawing gesture first.")
    );
    assert_eq!(refused.primary, Recovery::Reconnect);
    assert_eq!(
        RollNote::from(Err("Finish the drawing gesture first")),
        RollNote::Refused("Finish the drawing gesture first")
    );
    assert_eq!(RollNote::from(Ok("WINZ26")), RollNote::To("WINZ26"));
}

/// The popup's filled control: the stall's own pick, Reconnect for a
/// named reason, and Reconnect over a door held open on nothing.
#[test]
fn the_popup_leads_with_the_stall_s_recovery() {
    let silent = silent_stall();
    assert_eq!(popup_primary(&CLEAR, Some(&silent)), Recovery::Reload);
    let attention = FeedNotice::attention("MetaTrader 5 is not running", "Open it.");
    assert_eq!(
        popup_primary(&attention, Some(&silent)),
        Recovery::Reconnect
    );
    let working = FeedNotice::working("starting the MetaTrader bridge");
    assert_eq!(popup_primary(&working, None), Recovery::Reconnect);
}
/// The consequence of the destructive control is on the popup, so a trader
/// learns it before pressing rather than from a journal afterwards.
#[test]
fn the_popup_says_what_reload_costs() {
    assert!(
        RELOAD_CAPTION.contains("paper position") && RELOAD_CAPTION.contains("strateg"),
        "the caption has to name both things Reload ends: {RELOAD_CAPTION}"
    );
    for text in [RELOAD_CAPTION, Recovery::Reload.cost()] {
        assert!(text.contains("erases the recorded L2"), "{text}");
    }
}
/// A roll is a market switch, which disarms the tab's strategies; the
/// control says so before it is pressed, as Reload's does.
#[test]
fn the_roll_says_it_disarms_the_strategies() {
    assert!(
        ROLL_CAPTION.contains("drawings") && ROLL_CAPTION.contains("disarms the tab's strateg"),
        "the caption has to name what Roll keeps and what it ends: {ROLL_CAPTION}"
    );
}
#[test]
fn a_quiet_tape_gets_controls_and_not_an_alarm() {
    let hint = &crate::config::ProviderKind::MetaTrader
        .manifest()
        .recovery_hint;
    let stall = crate::stall::ForcedStall::Silent.stall(hint, "MetaTrader 5");
    let report = from_stall(&stall);
    assert!(!report.needs_user);
    assert_eq!(report.primary, Recovery::Reconnect);
}
