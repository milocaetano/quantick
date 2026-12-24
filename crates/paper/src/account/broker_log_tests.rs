use quantick_trading::{OrderId, VenueRequest, VenueText};

use super::*;

#[test]
fn a_venue_refusal_is_logged_with_its_code_words_and_request() {
    let refused = VenueEvent::Rejected(RejectReason::Venue {
        code: Some(10016),
        message: VenueText::new("Invalid stops"),
        request: Some(VenueRequest::Stops),
    });
    assert_eq!(
        broker_log(&refused),
        Some(BrokerLog::Refused {
            retcode: Some(10016),
            comment: "Invalid stops".to_owned(),
            request: Some("stops"),
            at_fill: false,
        })
    );
}

#[test]
fn an_unclear_answer_is_not_logged_as_a_refusal() {
    let unclear = VenueEvent::Rejected(RejectReason::Unclear {
        code: Some(10012),
        message: VenueText::new("Request timed out"),
        request: VenueRequest::Close,
    });
    assert_eq!(
        broker_log(&unclear),
        Some(BrokerLog::Unclear {
            retcode: Some(10012),
            comment: "Request timed out".to_owned(),
            request: "close",
        })
    );
}

#[test]
fn an_adapter_refusal_and_a_dropped_bracket_are_refusals_too() {
    let blocked = VenueEvent::Rejected(RejectReason::Blocked("no link with the broker"));
    assert_eq!(
        broker_log(&blocked),
        Some(BrokerLog::Refused {
            retcode: None,
            comment: "no link with the broker".to_owned(),
            request: None,
            at_fill: false,
        })
    );
    let dropped = VenueEvent::BracketDropped {
        reason: RejectReason::NoPosition,
    };
    assert!(matches!(
        broker_log(&dropped),
        Some(BrokerLog::Refused { at_fill: true, .. })
    ));
}

#[test]
fn a_notice_is_logged_and_an_acknowledgement_is_not() {
    assert_eq!(
        broker_log(&VenueEvent::Notice(VenueNotice::LinkLost)),
        Some(BrokerLog::Notice(VenueNotice::LinkLost.to_string()))
    );
    let ack = VenueEvent::Notice(VenueNotice::Acknowledged {
        id: OrderId(1),
        venue_ref: 501,
    });
    assert_eq!(broker_log(&ack), None);
}
