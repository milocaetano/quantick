use super::*;

#[test]
fn each_sentence_reads_as_the_toast_it_replaced() {
    assert_eq!(
        MarketError::Unavailable.to_string(),
        "markets cannot be opened here"
    );
    assert_eq!(
        MarketError::SwitchFailed {
            to: "WINZ26".into()
        }
        .to_string(),
        "Could not switch to WINZ26"
    );
    assert_eq!(
        MarketError::RollNotOnOffer {
            target: "WINZ26".into()
        }
        .to_string(),
        "WINZ26 is no longer the roll on offer"
    );
    assert_eq!(
        MarketError::BadBar {
            bar: "x".into(),
            reason: "nope".into()
        }
        .to_string(),
        "Bars x: nope"
    );
}

#[test]
fn a_refused_take_back_names_the_market_that_stays_listed() {
    let error = MarketError::StaysListed {
        cause: Box::new(MarketError::SwitchFailed { to: "SOL".into() }),
        symbol: "SOL".into(),
        refusal: "a tab shows it".into(),
    };
    assert_eq!(
        error.to_string(),
        "Could not switch to SOL; SOL stays listed: a tab shows it"
    );
}
