//! What a broker said, in the log: every refusal and every notice once, at
//! the one place the account handles the venue's events. A toast is gone in
//! seconds; the log is what is left to read after the session.

use quantick_trading::{RejectReason, VenueEvent, VenueNotice};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BrokerLog {
    /// The venue, or its adapter before it, refused.
    Refused {
        /// The venue's own return code; `None` when it never answered one.
        retcode: Option<i64>,
        /// The venue's words, or the adapter's sentence, verbatim.
        comment: String,
        request: Option<&'static str>,
        /// A protective price dropped at the fill rather than a request
        /// refused outright.
        at_fill: bool,
    },
    /// The venue answered without saying whether it carried the request out.
    Unclear {
        retcode: Option<i64>,
        comment: String,
        request: &'static str,
    },
    /// The venue said something about itself: its link, its account.
    Notice(String),
    /// A close left the other side open.
    Turned(String),
}

/// The line `event` earns, or `None` for an event that is no refusal and
/// no notice.
pub(crate) fn broker_log(event: &VenueEvent) -> Option<BrokerLog> {
    let (reason, at_fill) = match event {
        VenueEvent::Rejected(reason) => (reason, false),
        VenueEvent::BracketDropped { reason } => (reason, true),
        VenueEvent::Notice(VenueNotice::Acknowledged { .. }) => return None,
        VenueEvent::Notice(notice @ VenueNotice::CloseTurned { .. }) => {
            return Some(BrokerLog::Turned(notice.to_string()));
        }
        VenueEvent::Notice(notice) => return Some(BrokerLog::Notice(notice.to_string())),
        _ => return None,
    };
    Some(match reason {
        RejectReason::Venue {
            code,
            message,
            request,
        } => BrokerLog::Refused {
            retcode: *code,
            comment: message.to_string(),
            request: request.map(|request| request.as_str()),
            at_fill,
        },
        RejectReason::Unclear {
            code,
            message,
            request,
        } => BrokerLog::Unclear {
            retcode: *code,
            comment: message.to_string(),
            request: request.as_str(),
        },
        other => BrokerLog::Refused {
            retcode: None,
            comment: other.to_string(),
            request: None,
            at_fill,
        },
    })
}

pub(crate) fn log_broker_event(event: &VenueEvent, route: &str, symbol: &str) {
    match broker_log(event) {
        Some(BrokerLog::Refused {
            retcode,
            comment,
            request,
            at_fill,
        }) => tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "BROKER_ORDER_REFUSED",
            route,
            symbol,
            retcode,
            comment = %comment,
            request,
            at_fill,
            "the broker refused"
        ),
        Some(BrokerLog::Unclear {
            retcode,
            comment,
            request,
        }) => tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "BROKER_ANSWER_UNCLEAR",
            route,
            symbol,
            retcode,
            comment = %comment,
            request,
            "the broker did not say whether it was carried out"
        ),
        Some(BrokerLog::Notice(notice)) => tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "BROKER_NOTICE",
            route,
            symbol,
            notice = %notice,
            "the broker said"
        ),
        Some(BrokerLog::Turned(notice)) => tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "BROKER_POSITION_TURNED",
            route,
            symbol,
            notice = %notice,
            "a late close opened the other side"
        ),
        None => {}
    }
}

#[cfg(test)]
#[path = "broker_log_tests.rs"]
mod broker_log_tests;
