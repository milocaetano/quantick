use super::*;

#[test]
fn a_venue_refusal_keeps_the_brokers_words_and_stays_copy() {
    let reason = RejectReason::Venue {
        code: Some(10016),
        message: VenueText::new("Invalid stops"),
        request: Some(VenueRequest::Stops),
    };
    let copied = reason;
    assert_eq!(copied, reason);
    assert_eq!(
        reason.to_string(),
        "the broker refused: Invalid stops (code 10016)"
    );
    assert_eq!(VenueRequest::Stops.as_str(), "stops");
}

#[test]
fn long_venue_text_is_cut_at_a_character_and_says_so() {
    let long = "é".repeat(VENUE_TEXT_BYTES);
    let text = VenueText::new(&long);
    assert!(text.is_truncated());
    assert_eq!(text.as_str().len(), VENUE_TEXT_BYTES);
    assert!(text.to_string().ends_with("..."));
    // Under clippy's large-error bound: refusals travel in `Result`s.
    assert!(std::mem::size_of::<RejectReason>() < 128);
    let short = VenueText::new("No money");
    assert!(!short.is_truncated());
    assert_eq!(short.to_string(), "No money");
}

#[test]
fn an_unclear_or_unsent_request_is_never_worded_as_refused() {
    for request in [
        VenueRequest::Submit,
        VenueRequest::Cancel,
        VenueRequest::Modify,
        VenueRequest::Stops,
        VenueRequest::Close,
    ] {
        let unclear = RejectReason::Unclear {
            code: Some(10012),
            message: VenueText::new("Request refused"),
            request,
        };
        let id = None;
        let unknown = VenueNotice::OutcomeUnknown { request, id }.to_string();
        assert_eq!(unclear.to_string(), unknown);
        assert!(unknown.starts_with("no answer: ") && unknown.contains("check the terminal"));
        let not_sent = VenueNotice::NotSent { request }.to_string();
        assert!(not_sent.starts_with("nothing was sent: "));
        assert!(!unknown.contains("refused") && !not_sent.contains("may"));
        for (logged_in, end) in [
            (Some("7 at B"), "account 1 at A, and 7 at B is logged in"),
            (None, "the terminal did not say which account is logged in"),
        ] {
            let other = VenueNotice::OtherAccount {
                request,
                made_for: Some("1 at A".into()),
                logged_in: logged_in.map(str::to_owned),
                exit: true,
            }
            .to_string();
            assert!(
                other.starts_with(&not_sent) && other.ends_with(end),
                "{other}"
            );
        }
    }
}

/// Both warnings of a flatten ask for the next press in the same words.
#[test]
fn every_flatten_warning_ends_alike() {
    let part = VenueNotice::ClosedBeside {
        closing: Decimal::ONE,
        covered: Decimal::ONE,
    };
    for said in [part.to_string(), crate::broker::UNCLEAR_CLOSE.to_owned()] {
        assert!(said.ends_with(FLATTEN_AGAIN), "{said}");
    }
}
