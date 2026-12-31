use super::*;

/// An agent's entry fills and reads back as the agent's, from the session
/// and from the journal, though it closes by the trader's hand; the trader's
/// own entry after it reads back as the trader's.
#[test]
fn an_agents_round_trip_reads_back_as_the_agents_and_the_traders_as_the_traders() {
    let dir = ScratchDir::new("account-origin");
    let mut account = account(&dir, "ACCTX");
    let agent = TradeOrigin::Agent("claude".to_owned());
    account.seed(&print(0, 100));
    account.set_origin(agent.clone());
    account.market(Side::Buy, Decimal::from(100), Bracket::none(), &plain_env());
    account.set_origin(TradeOrigin::Trader);
    let round_trip = |account: &mut PaperAccount, id: u64, exit: i64| {
        account.on_trade(&print(id, 100));
        let events = account.dispatch(Command::ClosePosition);
        account.handle_events(events);
        account.on_trade(&print(id + 1, exit));
    };
    round_trip(&mut account, 1, 105);
    account.market(
        Side::Sell,
        Decimal::from(105),
        Bracket::none(),
        &plain_env(),
    );
    round_trip(&mut account, 3, 98);

    let origins: Vec<_> = (account.session_trades().iter())
        .map(|trade| trade.origin.clone())
        .collect();
    assert_eq!(origins, [Some(agent), Some(TradeOrigin::Trader)]);
    let file = std::fs::read_dir(dir.path().join("ACCTX"))
        .expect("the symbol folder exists")
        .flatten()
        .next()
        .expect("one journal");
    let text = std::fs::read_to_string(file.path()).expect("readable");
    let reread = quantick_sim::history::parse(&text).expect("the journal parses");
    assert_eq!(reread.trades, account.session_trades().to_vec());
}

/// Leaving an instrument is a switch; arriving at the first one is not.
/// The caller needs the two told apart, because one forgets the ruler
/// and the other must not.
#[test]
fn set_symbol_tells_arriving_apart_from_switching() {
    let dir = ScratchDir::new("account-symbol");
    let mut account = PaperAccount::with_trades_dir(dir.path().to_path_buf());

    assert_eq!(account.set_symbol("FIRST"), Some(true), "arriving");
    assert_eq!(account.set_symbol("SECOND"), Some(false), "a real switch");
    assert_eq!(account.set_symbol("SECOND"), None, "no change at all");
}

/// The report's view of the session reads the account's own state: its
/// folder and symbol, every close with its journal slot, and an open row
/// only while a position stands, marked and aged from the tape.
#[test]
fn the_report_env_reads_the_session_the_account_holds() {
    let dir = ScratchDir::new("account-report-env");
    let mut account = account(&dir, "ENV");
    account.seed(&print(0, 100));
    let env = account.report_env();
    assert_eq!(env.symbol, "ENV");
    assert_eq!(env.dir, dir.path());
    assert!(env.open.is_none(), "flat: no open row");
    assert!(env.session_trades.is_empty());

    ticket_market(&mut account, Side::Buy, &plain_form());
    account.on_trade(&print(1, 100));
    let events = account.dispatch(Command::ClosePosition);
    account.handle_events(events);
    account.on_trade(&print(2, 101));
    ticket_market(&mut account, Side::Buy, &plain_form());
    account.on_trade(&print(5, 103));

    let env = account.report_env();
    assert_eq!(env.session_trades.len(), 1, "the closed round trip");
    assert_eq!(env.session_trade_at.len(), 1, "index-aligned journal slots");
    assert_eq!(env.session_trade_sources.len(), 1, "index-aligned sources");
    let open = env.open.expect("the second entry is open");
    assert_eq!(open.mark_price, Some(Decimal::from(103)));
    assert!(
        open.held_ms.is_some_and(|held| held >= 0),
        "aged from the tape: {:?}",
        open.held_ms
    );
}

/// Removing a kept strategy keeps the selection on the strategy it named,
/// not on the slot that shifted under it - and removing the selected one
/// selects nothing rather than its neighbour.
#[test]
fn removing_a_strategy_keeps_the_selection_on_its_name() {
    let dir = ScratchDir::new("account-strategies");
    let mut account = account(&dir, "LADDER");
    let named = |name: &str| OrderStrategy {
        name: name.to_owned(),
        rows: Vec::new(),
    };
    for name in ["first", "second", "third"] {
        account.add_order_strategy(named(name));
    }
    account.choose_exit(ExitChoice::Plan(2));

    assert_eq!(
        account.remove_order_strategy(0).map(|s| s.name),
        Some("first".to_owned())
    );
    assert_eq!(
        account.selected_order_strategy().map(|s| s.name.as_str()),
        Some("third"),
        "the selection followed its strategy down a slot"
    );
    assert_eq!(
        account.remove_order_strategy(1).map(|s| s.name),
        Some("third".to_owned())
    );
    assert_eq!(
        account.exit_choice(),
        ExitChoice::Manual,
        "no neighbour is armed"
    );
    assert!(
        account.remove_order_strategy(5).is_none(),
        "an index past the end is nothing"
    );
}

/// The venue the host hands over is the one the account trades on.
#[test]
fn the_account_trades_on_the_venue_it_is_handed() {
    let dir = ScratchDir::new("account-with-venue");
    let mut seeded = Simulator::new();
    seeded.seed(&print(0, 250));
    let account = PaperAccount::with_venue(dir.path().to_path_buf(), Box::new(seeded));
    assert_eq!(
        account.mark_price(),
        Some(Decimal::from(250)),
        "the mark came from the handed simulator, not a fresh one"
    );
}

#[test]
fn the_account_reads_the_shipped_catalog_whatever_the_tab_feed() {
    let dir = ScratchDir::new("catalog-feed");
    let mut account = account(&dir, "BTCUSDT");
    account.set_pnl_settings(shipped_settings());
    for feed in TAB_FEEDS {
        account.set_feed(feed);
        let money = account.symbol_money().cloned().expect("BTCUSDT");
        assert_eq!(
            money.size_step,
            Decimal::new(1, 5),
            "the ticket steps 0.00001"
        );
        assert_eq!(
            money.currency.code(),
            "USDT",
            "a risk amount is stamped USDT"
        );
        let seeded = account.seeded_money();
        assert_eq!(seeded.as_ref(), Some(&money));
        assert!(
            crate::risk_sizing::money_note(seeded.as_ref()).contains("from instruments.toml"),
            "the risk block names where the value came from"
        );
    }
    // A WIN replay opened on a tab whose live feed is Binance still reads
    // the mini index's money; Binance's WINUSDT never does.
    account.set_feed("binance");
    account.set_symbol("WINV26");
    let win = account
        .symbol_money()
        .cloned()
        .expect("WINV26 on a binance tab");
    assert_eq!(win.point_value, Decimal::new(20, 2));
    assert_eq!(win.currency.code(), "BRL");
    for symbol in ["WINUSDT", "DOLOUSDT"] {
        account.set_symbol(symbol);
        assert_eq!(account.symbol_money(), None, "{symbol} is no B3 contract");
    }
    assert!(crate::risk_sizing::money_note(None).contains("No feed reports"));
}

/// The close toast words the trade in the figure the ticket leads with —
/// the trader's chosen mode, its honest second figure and their units —
/// never a bare points total that ignores the switch.
#[test]
fn the_close_toast_reads_in_the_chosen_figure() {
    let dir = ScratchDir::new("close-toast-pnl");
    let mut account = account(&dir, "WINZ26");
    account.set_pnl_settings(shipped_settings());
    let close_two = |account: &mut PaperAccount, first: u64| {
        account.seed(&print(first, 100));
        let env = AccountEnv {
            ruler_levels: None,
            form: TicketForm {
                quantity: Ok(Decimal::from(2)),
                offsets: Some((None, None)),
            },
        };
        account.market(Side::Buy, Decimal::from(100), Bracket::none(), &env);
        account.on_trade(&print(first + 1, 100));
        let events = account.dispatch(Command::ClosePosition);
        account.handle_events(events);
        account.on_trade(&print(first + 2, 105));
        account.take_toast().expect("the close is said")
    };
    account.set_pnl_primary(crate::pnl::PnlPrimary::PointsPerContract);
    assert_eq!(
        close_two(&mut account, 0),
        "SIM closed: LONG 2 for +5 pts × 2 · +2.00 BRL (manual)",
        "pts/ct leads, money keeps it honest"
    );
    account.set_pnl_primary(crate::pnl::PnlPrimary::Money);
    assert_eq!(
        close_two(&mut account, 10),
        "SIM closed: LONG 2 for +2.00 BRL · +5 pts × 2 (manual)"
    );
}

/// A selection naming a strategy the list no longer carries arms nothing
/// rather than a different ladder.
#[test]
fn a_selection_naming_a_missing_strategy_selects_nothing() {
    let dir = ScratchDir::new("account-missing-strategy");
    let mut account = account(&dir, "STRATX");
    account.set_order_strategies(
        vec![OrderStrategy::starter(0, None)],
        Some("a strategy that was deleted"),
    );
    assert!(account.selected_order_strategy().is_none());
    assert_eq!(account.order_strategies().len(), 1, "the list is intact");
}

/// The tick is the finest step the tape has shown: trailing zeros are
/// decoration, a rounder print never coarsens it, and a symbol switch
/// forgets it until the new market prints.
#[test]
fn the_tick_is_the_finest_step_the_tape_has_shown() {
    let dir = ScratchDir::new("account-tick");
    let mut account = account(&dir, "BTCUSDT");
    account.seed(&decimal_print(0, Decimal::new(7_811_257_000_000, 8)));
    assert_eq!(account.tick(), Decimal::new(1, 2), "two places, not eight");
    account.on_trade(&print(1, 78_100));
    assert_eq!(account.tick(), Decimal::new(1, 2), "never coarser");
    account.on_trade(&decimal_print(2, Decimal::new(78_100_123, 3)));
    assert_eq!(
        account.tick(),
        Decimal::new(1, 3),
        "a finer print refines it"
    );

    account.set_symbol("WIN$N");
    assert_eq!(
        account.tick(),
        Decimal::ONE,
        "the old precision stays behind"
    );
    account.on_trade(&decimal_print(9, Decimal::new(1_380_055, 1)));
    assert_eq!(account.tick(), Decimal::new(1, 1));
}

/// Prices snap to the precision the instrument has shown, and a round
/// print does not take cents away.
#[test]
fn snapping_uses_the_instruments_learned_precision() {
    let dir = ScratchDir::new("account-snap");
    let mut cents = unnamed(&dir);
    cents.seed(&decimal_print(1, Decimal::new(10_325, 2)));
    assert_eq!(cents.snap(101.234_56), Decimal::new(10_123, 2));
    cents.on_trade(&print(2, 103));
    assert_eq!(cents.snap(101.234_56), Decimal::new(10_123, 2));

    let mut whole = unnamed(&dir);
    whole.seed(&print(1, 182_035));
    assert_eq!(whole.snap(182_036.7), Decimal::from(182_037));
}

/// The ruler's default notch scales with the instrument, so the first
/// roll feels right with nothing configured.
#[test]
fn the_default_ruler_step_scales_with_the_instrument() {
    let dir = ScratchDir::new("account-ruler-step");
    let mut btc = unnamed(&dir);
    btc.seed(&decimal_print(0, Decimal::new(7_800_057, 2)));
    assert_eq!(btc.tick(), Decimal::new(1, 2));
    assert_eq!(btc.derived_ruler_step(), Decimal::from(5));

    let mut win = unnamed(&dir);
    win.seed(&print(0, 138_000));
    win.on_trade(&print(1, 138_005));
    assert_eq!(win.derived_ruler_step(), Decimal::from(10), "two ticks");
}

/// The status cell answers "am I in a trade?", and the close button names
/// the position it exits.
#[test]
fn the_status_cell_and_the_close_button_name_the_position() {
    let dir = ScratchDir::new("account-status");
    let mut account = unnamed(&dir);
    assert!(account.status_cell().is_none(), "untouched owes no line");
    account.seed(&print(0, 100));
    ticket_market(&mut account, Side::Buy, &plain_form());
    account.on_trade(&print(1, 100));
    let (text, _) = account.status_cell().expect("open");
    assert_eq!(text, "SIM LONG 1 · 0 pts × 1 · — set pt value");
    account.on_trade(&print(2, 105));
    let (text, sign) = account.status_cell().expect("open");
    assert_eq!(text, "SIM LONG 1 · +5 pts × 1 · — set pt value");
    assert_eq!(sign, std::cmp::Ordering::Greater);

    account.close_position();
    account.on_trade(&print(3, 107));
    let (text, sign) = account.status_cell().expect("history keeps it");
    assert_eq!(text, "SIM flat · +7 pts/ct · — set pt value");
    assert_eq!(sign, std::cmp::Ordering::Greater);
    assert!(account.close_button_label().is_none(), "flat has no close");

    let three = TicketForm {
        quantity: Ok(Decimal::from(3)),
        offsets: Some((None, None)),
    };
    ticket_market(&mut account, Side::Sell, &three);
    account.on_trade(&print(4, 100));
    assert_eq!(
        account.close_button_label().as_deref(),
        Some("Close 3 SHORT")
    );
    let summary = account.position_summary().expect("open");
    assert_eq!(summary.side, Side::Sell);
    assert_eq!(summary.quantity, Decimal::from(3));
    assert_eq!(summary.avg_price, Decimal::from(100));
}

/// The kill switch on the simulator, for a rehearsal: working orders go at
/// once, the position closes on the next print and is journaled as the kill
/// switch's, and no entry is taken until it is cleared.
#[test]
fn a_halt_sweeps_the_simulator_and_refuses_entries_until_resumed() {
    let dir = ScratchDir::new("account-halt");
    let mut account = account(&dir, "HALTX");
    account.seed(&print(0, 100));
    account.market(Side::Buy, Decimal::from(100), Bracket::none(), &plain_env());
    account.on_trade(&print(1, 100));
    let events = account.dispatch(Command::PlaceLimit {
        side: Side::Buy,
        quantity: Decimal::ONE,
        price: Decimal::from(95),
        bracket: Bracket::none(),
        cancel_at: None,
        flat_only: false,
    });
    account.handle_events(events);
    assert_eq!(account.working_orders().len(), 1);

    account.halt_all();
    assert!(account.halted());
    assert!(account.working_orders().is_empty(), "cancelled at once");
    let entry = Command::PlaceMarket {
        side: Side::Buy,
        quantity: Decimal::ONE,
        bracket: Bracket::none(),
    };
    assert_eq!(
        account.dispatch(entry),
        [VenueEvent::Rejected(
            quantick_trading::RejectReason::KillHalted
        )]
    );
    account.on_trade(&print(2, 97));
    assert!(account.venue().position().is_none(), "closed at the market");
    let reasons: Vec<_> = (account.session_trades().iter())
        .map(|trade| trade.exit_reason)
        .collect();
    assert_eq!(reasons, [quantick_trading::ExitReason::KillSwitch]);
    let file = std::fs::read_dir(dir.path().join("HALTX"))
        .expect("the symbol folder exists")
        .flatten()
        .next()
        .expect("one journal");
    let text = std::fs::read_to_string(file.path()).expect("readable");
    assert!(text.contains(",kill_switch,"), "{text}");

    account.clear_sim_halt();
    assert!(!account.halted());
    assert!(matches!(
        account.dispatch(entry).as_slice(),
        [VenueEvent::Placed(_)]
    ));
}
