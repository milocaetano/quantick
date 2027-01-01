// The broker lists a position whose line does not read: the account is not
// flat, takes no entry, sizes no close, and still flattens.

use std::cmp::Ordering;

use quantick_trading::POSITION_UNKNOWN;

use super::*;

#[test]
fn a_position_that_does_not_read_is_never_flat() {
    let dir = ScratchDir::new("account-position-unknown");
    let (mut account, _lock, script) = long_on(&dir, TradeMode::Real);
    script.borrow_mut().position_unknown = true;
    let venue = account.venue();
    assert!(venue.position().is_none(), "nothing to calculate with");
    assert!(venue.position_unknown() && !venue.is_idle());
    assert!(!account.is_flat());
    let chip = "REAL POSITION UNKNOWN".to_owned();
    assert_eq!(account.position_chip().as_ref(), Some(&chip));
    assert_eq!(account.status_cell(), Some((chip, Ordering::Equal)));
    assert!(account.lock_marks(Some(Decimal::ONE)).is_none());
    let stays = account.leave_block().expect("it may be open");
    assert!(stays.contains("may have an open position"), "{stays}");

    assert_eq!(account.entry_block(), Some(POSITION_UNKNOWN));
    let sent = script.borrow().submits;
    let _ = account.market(Side::Buy, Decimal::from(10_000), Bracket::none(), &env(1));
    assert_eq!(script.borrow().submits, sent, "no entry");
    let refused = VenueEvent::Rejected(RejectReason::Blocked(POSITION_UNKNOWN));
    assert_eq!(account.close_position(), [refused], "no size to close by");
}

/// Right after a log-in too, when nothing else of the account was read.
#[test]
fn a_flatten_goes_out_while_the_position_does_not_read() {
    for unread in [false, true] {
        let dir = ScratchDir::new("account-position-unknown-flatten");
        let (mut account, _lock, script) = long_on(&dir, TradeMode::Real);
        {
            let mut script = script.borrow_mut();
            (script.position_unknown, script.unread) = (true, unread);
        }
        let _ = account.flatten();
        assert_eq!(script.borrow().flattens, 1, "unread: {unread}");
        account.on_trade(&print(3, 10_000));
        assert!(!account.is_flat(), "only a line that reads ends it");
        {
            let mut script = script.borrow_mut();
            (script.position_unknown, script.unread) = (false, false);
        }
        assert!(account.is_flat() && account.entry_block().is_none());
    }
}

#[test]
fn a_position_that_does_not_read_counts_no_result_until_it_reads() {
    let dir = ScratchDir::new("account-position-unknown-no-result");
    let (mut account, _lock, script) = long_on(&dir, TradeMode::Real);
    script.borrow_mut().position_unknown = true;
    for at in 3..7_u32 {
        account.on_trade(&print(u64::from(at), 8_900));
        let _ = frame(&mut account, i64::from(at) * 100);
    }
    assert_eq!(script.borrow().flattens, 0, "no result to judge");
    script.borrow_mut().position_unknown = false;
    for at in 7..20_u32 {
        account.on_trade(&print(u64::from(at), 8_900));
        let _ = frame(&mut account, i64::from(at) * 100);
    }
    assert_eq!(script.borrow().flattens, 1, "fires once it reads");
}
