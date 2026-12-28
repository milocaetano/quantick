//! Every sentence a broker event leaves for the trader, and what it asks.

use quantick_engine::Side;
use quantick_trading::{FLATTEN_AGAIN, OrderId, TradeMode, VenueEvent, VenueRequest, VenueText};
use rust_decimal::Decimal;

use super::*;
use crate::account::{EXIT_NOT_SENT, POSITION_TURNED, PaperAccount};
use crate::fake_broker::broker;
use crate::scratch::ScratchDir;

fn notices() -> Vec<VenueNotice> {
    let (one, two) = (Decimal::ONE, Decimal::TWO);
    let close = VenueRequest::Close;
    let other = |exit| VenueNotice::OtherAccount {
        request: close,
        made_for: Some("1 at A".to_owned()),
        logged_in: None,
        exit,
    };
    let beside = |covered| VenueNotice::ClosedBeside {
        closing: one,
        covered,
    };
    vec![
        VenueNotice::Acknowledged {
            id: OrderId(1),
            venue_ref: 7,
        },
        VenueNotice::ResetLeftOpen {
            working: 1,
            position: true,
        },
        VenueNotice::LinkLost,
        VenueNotice::LinkRestored,
        VenueNotice::AccountChanged,
        VenueNotice::AccountRefused("this account is not taken"),
        VenueNotice::OutcomeUnknown {
            request: close,
            id: None,
        },
        VenueNotice::NotSent { request: close },
        other(false),
        other(true),
        VenueNotice::CancelNotSent {
            order: "ticket 9".to_owned(),
            made_for: "1 at A".to_owned(),
        },
        VenueNotice::ExitWaits,
        VenueNotice::CloseWhileChanging,
        VenueNotice::ExitDropped,
        VenueNotice::ExitCut { sent: one },
        VenueNotice::ExitUnlisted { cancels: true },
        VenueNotice::UnattributedClose {
            side: Side::Buy,
            volume: one,
            price: two,
            reason: "stop".to_owned(),
            pnl_points: None,
        },
        VenueNotice::CloseNotCounted,
        beside(Decimal::ZERO),
        beside(one),
        VenueNotice::SecondClose,
        VenueNotice::ReversedBeside,
        VenueNotice::CloseTurned {
            side: Side::Sell,
            quantity: two,
        },
        VenueNotice::AdoptedAtConnect {
            net: one,
            orders: 2,
        },
    ]
}

fn refusals() -> Vec<RejectReason> {
    let message = VenueText::new("Market closed");
    vec![
        RejectReason::NoMarketPrice,
        RejectReason::QuantityNotPositive,
        RejectReason::PriceNotPositive,
        RejectReason::LimitOnWrongSide(Side::Buy),
        RejectReason::StopOnWrongSide(Side::Buy),
        RejectReason::CancelAtOnWrongSide(Side::Buy),
        RejectReason::StopLossOnWrongSide(Side::Buy),
        RejectReason::TakeProfitOnWrongSide(Side::Buy),
        RejectReason::LadderWithoutStop,
        RejectReason::NoPosition,
        RejectReason::UnknownOrder(OrderId(1)),
        RejectReason::Venue {
            code: Some(10_018),
            message,
            request: Some(VenueRequest::Close),
        },
        RejectReason::Unclear {
            code: None,
            message,
            request: VenueRequest::Close,
        },
        RejectReason::Blocked("the link is down"),
        RejectReason::Blocked(UNCLEAR_CLOSE),
        RejectReason::Blocked(CLOSE_WARNING),
        RejectReason::Blocked(HALF_WARNING),
        RejectReason::Blocked(REVERSE_WARNING),
        RejectReason::KillHalted,
        RejectReason::KillCloses,
    ]
}

/// Every warning of a button ends in what its next press does.
fn asks_again(words: &str) -> bool {
    let buttons = [
        FLATTEN_AGAIN,
        "- close again to send another",
        "- close 50% again to send another",
        "- reverse again to send it anyway",
    ];
    buttons.iter().any(|again| words.ends_with(again))
}

/// The toast, and the popup's title, that `event` leaves on a flat account.
fn said(event: VenueEvent) -> (Option<String>, Option<String>) {
    let dir = ScratchDir::new("broker-notice");
    let mut account = PaperAccount::with_trades_dir(dir.path().join("paper"));
    account.set_symbol("WINZ26");
    account.attach_broker(broker(TradeMode::Real).0);
    account.take_toast();
    account.handle_events(vec![event]);
    let popup = account.take_lock_close().map(|popup| popup.title);
    let toast = account.take_notice().map(|notice| {
        let asks = asks_again(&notice.words);
        let kind = notice.kind == ToastKind::PressAgain;
        assert_eq!(kind, asks, "{notice:?}");
        notice.words
    });
    (toast, popup)
}

#[test]
fn every_broker_sentence_reaches_its_toast_and_popup() {
    let mut asks = Vec::new();
    for notice in notices() {
        let popup = match &notice {
            VenueNotice::OtherAccount { exit: true, .. } | VenueNotice::CancelNotSent { .. } => {
                Some(EXIT_NOT_SENT.to_owned())
            }
            VenueNotice::CloseTurned { .. } => Some(POSITION_TURNED.to_owned()),
            _ => None,
        };
        let quiet = matches!(notice, VenueNotice::Acknowledged { .. });
        let toast = (!quiet).then(|| format!("REAL: {notice}"));
        let (shown, title) = said(VenueEvent::Notice(notice.clone()));
        assert_eq!((&shown, title), (&toast, popup), "{notice:?}");
        asks.extend(shown.filter(|toast| asks_again(toast)));
    }
    for reason in refusals() {
        let (toast, popup) = said(VenueEvent::Rejected(reason));
        assert_eq!((&toast, popup), (&Some(format!("REAL: {reason}")), None));
        asks.extend(toast.filter(|toast| asks_again(toast)));
        let (toast, popup) = said(VenueEvent::BracketDropped { reason });
        let dropped = format!("REAL: dropped at the fill - {reason}");
        assert_eq!((toast, popup), (Some(dropped), None));
    }
    assert_eq!(
        asks.len(),
        5,
        "one part closed, one refusal a button: {asks:?}"
    );
}
