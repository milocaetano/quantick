use crate::trade_display::{TradeDisplay, TradeScope};

#[test]
fn the_scope_round_trips_and_none_keeps_the_journaled_wish() {
    let mut display = TradeDisplay::default();
    assert_eq!(display.scope(), TradeScope::All, "the default scope");
    for scope in [TradeScope::Session, TradeScope::None, TradeScope::All] {
        assert!(display.set_scope(scope), "{scope:?} moves the display");
        assert_eq!(display.scope(), scope, "{scope:?} reads back");
        assert!(!display.set_scope(scope), "{scope:?} again changes nothing");
    }
    display.set_scope(TradeScope::Session);
    display.set_scope(TradeScope::None);
    assert!(
        !display.journaled,
        "None leaves the Session choice in place"
    );
    display.shown = true;
    assert_eq!(
        display.scope(),
        TradeScope::Session,
        "shown again, as before"
    );
}
