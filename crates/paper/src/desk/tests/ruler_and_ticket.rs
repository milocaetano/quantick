use super::*;

/// The wheel walks the ruler only under a real aim, and the chart is told
/// the travel was spent.
#[test]
fn the_wheel_winds_the_ruler_only_under_a_real_aim() {
    let dir = ScratchDir::new("desk-ruler");
    let account = marked_account(&dir);
    let mut desk = Desk::default();
    let at = Point::new(400.0, 250.0);

    let mut rolled = frame(at, false, false);
    rolled.scroll_y = 40.0;
    desk.handle_input(&account, &rolled, Some(&LinearAxis));
    assert_eq!(desk.ruler.notches, 0, "no aim, no ruler");
    assert!(!desk.gesture.scroll_consumed, "the chart keeps its wheel");

    let mut aimed = frame(at, true, false);
    aimed.scroll_y = 40.0;
    desk.handle_input(&account, &aimed, Some(&LinearAxis));
    assert_eq!(desk.ruler.notches, 1);
    assert!(desk.gesture.scroll_consumed);
    assert!(desk.ruler.rolled);
    let preview = desk.gesture.cmd_preview.expect("still aiming");
    assert!(
        !preview.bracket.is_empty(),
        "the recomputed aim carries the ruler's pair"
    );

    let mut put_away = frame(at, true, false);
    put_away.middle_pressed = true;
    desk.handle_input(&account, &put_away, Some(&LinearAxis));
    assert_eq!(desk.ruler.notches, 0, "pressing the wheel puts it away");
}

/// The notch is the device's: learned from the smallest roll, never
/// assumed, and bounded at both ends.
#[test]
fn the_ruler_learns_its_notch_and_stays_in_range() {
    for notch in [13.0_f32, 40.0, 120.0] {
        let mut ruler = Ruler::default();
        ruler.step(notch);
        assert_eq!(ruler.notches, 1, "one roll of {notch} px is one notch");
        ruler.step(notch * 3.0);
        assert_eq!(ruler.notches, 4);
        ruler.step(-notch * 9.0);
        assert_eq!(ruler.notches, 0, "never below zero");
    }
    let mut ruler = Ruler::default();
    ruler.step(0.5);
    assert_eq!(ruler.notches, 0, "jitter under the floor is not a notch");
    assert!(!ruler.notch_px.is_finite(), "and teaches nothing");
    assert_eq!(ruler.set_ticks(RULER_MAX_NOTCHES + 50), RULER_MAX_NOTCHES);
    assert!(ruler.clear(), "a standing ruler clears");
    assert!(!ruler.clear(), "and a cleared one says so");
}

/// A short step keeps the field's width; a longer one widens it, as far as the
/// row goes.
#[test]
fn the_step_field_grows_only_for_a_step_it_would_cut() {
    for (row, text_px, available_px, width) in [
        ("empty", 0.0, 300.0, 52.0),
        ("the longest that fits", 36.0, 300.0, 52.0),
        ("four decimals", 38.0, 300.0, 62.0),
        ("eight decimals", 68.0, 300.0, 92.0),
        ("a narrow dock", 68.0, 80.0, 80.0),
    ] {
        let got = crate::desk::ruler::step_field_px(text_px, available_px);
        assert_eq!(got, width, "{row}");
    }
}

/// The pair sits the same distance either side, mirrors for a sell, and
/// stands down rather than pricing a stop through zero.
#[test]
fn the_ruler_projects_a_symmetric_pair() {
    let mut ruler = Ruler::default();
    let price = Decimal::from(100);
    let step = Decimal::from(2);
    assert_eq!(
        ruler.levels(Side::Buy, price, step),
        (None, None),
        "off at zero"
    );
    ruler.set_ticks(3);
    assert_eq!(
        ruler.levels(Side::Buy, price, step),
        (Some(Decimal::from(94)), Some(Decimal::from(106)))
    );
    assert_eq!(
        ruler.levels(Side::Sell, price, step),
        (Some(Decimal::from(106)), Some(Decimal::from(94)))
    );
    assert_eq!(
        ruler.levels(Side::Buy, Decimal::from(5), step),
        (None, None),
        "a stop through zero is no stop"
    );
}

/// A typed step is the trader's, per symbol; a switch forgets the
/// distance but not the first symbol's arrival.
#[test]
fn a_typed_step_is_kept_per_symbol_and_a_switch_resets_the_distance() {
    let mut ruler = Ruler::default();
    let derived = Decimal::new(25, 2);
    ruler.set_step("WIN", Some(Decimal::from(5)));
    assert_eq!(ruler.step_for("WIN", derived), Decimal::from(5));
    assert_eq!(
        ruler.step_for("BTC", derived),
        derived,
        "unnamed follows the instrument"
    );
    ruler.set_step("WIN", Some(Decimal::ZERO));
    assert_eq!(ruler.step_for("WIN", derived), derived, "zero clears it");

    ruler.set_step("WIN", Some(Decimal::from(5)));
    ruler.set_ticks(4);
    ruler.follow_symbol("WIN", true);
    assert_eq!(ruler.notches, 4, "arriving is not a switch");
    assert_eq!(ruler.step_text, "5");
    ruler.follow_symbol("BTC", false);
    assert_eq!(ruler.notches, 0, "a switch puts the ruler away");
    assert_eq!(ruler.step_text, "", "and shows the new symbol's own step");
}

/// The ticket's boxes, read: offsets are positive or empty, a bad one is
/// named in the complaint, and the stepper never goes under the floor.
#[test]
fn the_ticket_reads_its_boxes() {
    assert_eq!(parse_offset("  "), Ok(None));
    assert_eq!(parse_offset(" 2.5 "), Ok(Some(Decimal::new(25, 1))));
    assert_eq!(parse_offset("-1"), Err(PaperError::invalid("-1")));

    let mut ticket = Ticket {
        stop_offset_text: "x".to_owned(),
        ..Ticket::default()
    };
    assert_eq!(
        ticket.parse_bracket(Side::Buy, Decimal::from(100)),
        Err(PaperError::invalid(
            "the stop offset must be a positive number of points - got `x`"
        ))
    );
    ticket.stop_offset_text = "2".to_owned();
    ticket.profit_offset_text = "4".to_owned();
    let bracket = ticket
        .parse_bracket(Side::Buy, Decimal::from(100))
        .expect("both offsets read");
    assert_eq!(bracket.stop_loss(), Some(Decimal::from(98)));
    assert_eq!(bracket.take_profit(), Some(Decimal::from(104)));

    ticket.qty_text = "0".to_owned();
    assert!(ticket.form().quantity.is_err(), "zero is not a size");
    assert_eq!(ticket.quantity_preview(), None);
    ticket.step_quantity(Decimal::ONE, Decimal::ONE, Decimal::ONE);
    assert_eq!(
        ticket.qty_text, "2",
        "an unreadable size steps from the floor"
    );
    ticket.step_quantity(-Decimal::TEN, Decimal::ONE, Decimal::ONE);
    assert_eq!(ticket.qty_text, "2", "and never under it");
}

/// A first declaration keeps what was typed until it is whole, is read from
/// the whole step, and never follows the trader to another symbol.
#[test]
fn money_typed_for_an_undeclared_symbol_survives_until_it_is_whole() {
    let mut boxes = Ticket::default().money;
    boxes.follow("PETR4", None);
    boxes.point_value_text = "1".to_owned();
    boxes.currency_text = "BRL".to_owned();
    let half = boxes.follow("PETR4", None);
    assert_eq!(half, (Decimal::ONE, Decimal::ZERO), "no step is invented");
    assert_eq!(boxes.point_value_text, "1");
    assert_eq!(boxes.declaration(half, None, true, false), None);

    boxes.size_step_text = "100".to_owned();
    let whole = boxes.follow("PETR4", None);
    assert_eq!(
        boxes.declaration(whole, None, true, true),
        None,
        "still typing"
    );
    let money = boxes.declaration(whole, None, false, false).flatten();
    let money = money.expect("whole and left alone");
    assert_eq!(money.min_size, Decimal::ONE_HUNDRED);

    assert_eq!(boxes.follow("VALE3", None), (Decimal::ZERO, Decimal::ZERO));
    assert_eq!(boxes.point_value_text + &boxes.currency_text, "");
}

/// The entry button says what the press does to the open position.
#[test]
fn the_entry_label_discloses_close_add_and_reverse() {
    let long = Position {
        side: Side::Buy,
        quantity: Decimal::from(2),
        avg_price: Decimal::from(100),
        opened_ms: 0,
        opened_agg_id: 0,
        low_price: Decimal::from(100),
        high_price: Decimal::from(100),
        stop_loss: None,
        take_profit: None,
        origin: None,
    };
    assert_eq!(entry_label(Side::Sell, None, Some(&long)), "SELL");
    assert_eq!(entry_label(Side::Buy, Some(Decimal::ONE), None), "BUY 1");
    assert_eq!(
        entry_label(Side::Buy, Some(Decimal::ONE), Some(&long)),
        "BUY 1 (adds to 3)"
    );
    assert_eq!(
        entry_label(Side::Sell, Some(Decimal::ONE), Some(&long)),
        "SELL 1 (closes 1 of 2)"
    );
    assert_eq!(
        entry_label(Side::Sell, Some(Decimal::from(2)), Some(&long)),
        "SELL 2 (closes)"
    );
    assert_eq!(
        entry_label(Side::Sell, Some(Decimal::from(5)), Some(&long)),
        "SELL 5 (reverses to short 3)"
    );
    assert_eq!(
        offset_price(&long, Decimal::from(3), true),
        Decimal::from(97)
    );
    assert_eq!(
        offset_price(&long, Decimal::from(3), false),
        Decimal::from(103)
    );
}

/// The fixed-width face names side and size only, whatever the position,
/// and a size too long for the face is cut visibly, never silently.
#[test]
fn the_entry_face_is_side_and_size_only_and_capped() {
    assert_eq!(entry_face(Side::Buy, Some(Decimal::from(5))), "BUY 5");
    assert_eq!(entry_face(Side::Sell, None), "SELL");
    assert_eq!(entry_face(Side::Sell, Some(Decimal::from(999))), "SELL 999");
    // A crypto size keeps the digits the display keeps.
    assert_eq!(
        entry_face(Side::Sell, Some(Decimal::new(123, 5))),
        "SELL 0.0012"
    );
    // Too long with the side word: the word goes, never a digit.
    assert_eq!(
        entry_face(Side::Sell, Some(Decimal::from(12_345_678))),
        "12345678"
    );
    // Too long even alone: no partial number at all.
    assert_eq!(
        entry_face(Side::Buy, Some(Decimal::from(123_456_789_012_i64))),
        "BUY …"
    );
    for qty in [Decimal::new(123, 5), Decimal::from(12_345_678)] {
        for side in [Side::Buy, Side::Sell] {
            assert!(entry_face(side, Some(qty)).chars().count() <= ENTRY_FACE_MAX_CHARS);
        }
    }
}

/// The TRADE group's words come from one read: faces without disclosure,
/// the disclosure in the hover and the full label for the menu, and the
/// lock reason honest about which lock it is.
#[test]
fn the_trade_bar_says_why_it_is_locked_and_keeps_faces_short() {
    let dir = ScratchDir::new("desk-trade-bar");
    let desk = Desk::default();
    let mut account = PaperAccount::with_trades_dir(dir.path().to_path_buf());
    account.set_symbol("DESKX");
    let bar = desk.trade_bar(&account, "Shift+R");
    assert_eq!(bar.blocked.as_deref(), Some(super::super::NO_MARKET_YET));
    assert!(bar.close.is_none());
    assert!(bar.reverse_hover.ends_with("· Shift+R"));

    account.seed(&print(0, 100));
    account.place_intent(quantick_trading::OrderIntent::market(
        Side::Buy,
        Decimal::from(2),
    ));
    account.on_trade(&print(1, 100));
    let bar = desk.trade_bar(&account, "Shift+R");
    assert_eq!(bar.blocked, None);
    assert_eq!(bar.sell.face, "SELL 1");
    assert_eq!(bar.sell.label, "SELL 1 (closes 1 of 2)");
    assert!(bar.sell.hover.starts_with("SELL 1 (closes 1 of 2)\n"));
    assert_eq!(bar.close.as_deref(), Some("Close 2 LONG"));

    // The lock: one contract stopped 99 points out risks 19.80 BRL against
    // a 1 BRL budget, so the floor itself is over it.
    let mut book = crate::risk_sizing::InstrumentBook::new();
    book.insert(
        "DESKX".to_owned(),
        quantick_trading::InstrumentMoney {
            point_value: Decimal::new(20, 2),
            size_step: Decimal::ONE,
            min_size: Decimal::ONE,
            max_size: None,
            currency: quantick_trading::Currency::new("BRL").expect("BRL"),
            source: quantick_trading::MoneySource::Declared,
        },
    );
    account.set_instrument_money(book);
    let mut risk = account.risk_settings().clone();
    risk.basis = crate::risk_sizing::RiskBasis::Amount;
    risk.amount = Decimal::from(1);
    account.set_risk_settings(risk);
    let mut desk = desk;
    desk.ticket.stop_offset_text = "99".to_owned();
    let bar = desk.trade_bar(&account, "Shift+R");
    let reason = bar.blocked.expect("the lock blocks");
    assert!(reason.starts_with("the risk lock is on"), "{reason}");
    assert!(!reason.contains("first print"), "{reason}");
}

/// On a day it did not trip on, and with no trading lock at all: the latch
/// alone holds the entries, so the buttons say so.
#[test]
fn the_kill_switch_holds_the_trade_bar_without_a_day_lock() {
    let dir = ScratchDir::new("desk-kill");
    let mut account = marked_account(&dir);
    let desk = Desk::default();
    assert_eq!(desk.trade_bar(&account, "").blocked, None);
    account.halt_all();
    let why = "the kill switch is on - no entries until it is cleared";
    assert_eq!(desk.trade_bar(&account, "").blocked.as_deref(), Some(why));
    let reverse = desk.position_actions(&account).reverse_block;
    assert_eq!(reverse.as_deref(), Some(why));
}

/// The editor opens on the armed strategy, follows the list through an
/// add and a delete, and saves once, on close.
#[test]
fn the_strategy_editor_follows_the_list_and_saves_on_close() {
    let mut editor = StrategyEditor::default();
    editor.open_on(None, 0);
    assert!(editor.open);
    assert_eq!(editor.editing, None, "an empty list opens on nothing");
    editor.added(1);
    assert_eq!(editor.editing, Some(0));
    editor.open_on(Some(2), 3);
    assert_eq!(editor.editing, Some(2), "it opens on the armed one");
    editor.removed(2, 2);
    assert_eq!(editor.editing, Some(1), "a delete lands on the last left");
    editor.removed(0, 0);
    assert_eq!(editor.editing, None);
    editor.settle_editing(Some(1), 2);
    assert_eq!(
        editor.editing,
        Some(1),
        "a blank pane opens on the armed one"
    );
    assert!(editor.close(), "the edits reach disk once");
    assert!(!editor.close(), "and only once");
    assert!(!editor.open);
}

/// A new strategy is one whole rung; a new row takes what is left, or
/// halves the last rather than arriving broken.
#[test]
fn a_new_row_takes_what_is_left_or_halves_the_last() {
    let mut strategy = OrderStrategy::starter(2, None);
    assert_eq!(strategy.name, "Plan 3");
    assert_eq!(
        strategy.hint(Some(Decimal::from(5))),
        format!("{0} / {0}", NEW_RUNG_TICKS * 5)
    );
    strategy.push_row(None);
    assert_eq!(strategy.rows[0].share_percent, Decimal::from(50));
    assert_eq!(strategy.rows[1].share_percent, Decimal::from(50));
    assert!(strategy.validate().is_ok(), "still a whole position");

    strategy.rows = vec![StrategyRow {
        share_percent: Decimal::from(60),
        gain_ticks: None,
        loss_ticks: Some(5),
        gain_points: None,
        loss_points: None,
    }];
    strategy.push_row(None);
    assert_eq!(
        strategy.rows[1].share_percent,
        Decimal::from(40),
        "what is left"
    );
    assert_eq!(strategy.hint(None), "2 exits");
}

/// The main bracket's tag and the ticket word a leg in one figure: with
/// money chosen, the tag reads the HUD's compact money, never points.
#[test]
fn a_leg_tag_reads_the_figure_the_ticket_leads_with() {
    let paint = LegPaint {
        owner: BracketTarget::Position,
        owner_ref: None,
        leg: Leg::StopLoss,
        side: Side::Buy,
        reference: Decimal::from(100),
        quantity: Decimal::from(2),
        level: Some(Decimal::from(90)),
        other_level: None,
        pending: false,
    };
    let declared: InstrumentBook = [(
        "WINV26".to_owned(),
        InstrumentMoney {
            point_value: Decimal::new(20, 2),
            size_step: Decimal::ONE,
            min_size: Decimal::ONE,
            max_size: None,
            currency: Currency::new("BRL").expect("BRL"),
            source: MoneySource::Declared,
        },
    )]
    .into_iter()
    .collect();
    let settings = PnlSettings {
        chosen: Some(PnlPrimary::Money),
        ..PnlSettings::default()
    };
    let reader = PnlReader {
        book: PnlBook::declared_only(&declared),
        settings: &settings,
    };
    let stop = Decimal::from(90);
    let at = signed_points(paint.side, paint.reference, stop, paint.quantity);
    let compact = reader.compact("WINV26", at, paint.quantity);
    assert_eq!(compact, "-4.00 BRL", "ten points on two contracts at 0.20");
    assert_eq!(
        leg_tag_text(
            &paint,
            stop,
            false,
            false,
            reader.of("WINV26"),
            (Prices::default(), true)
        ),
        format!("SL {compact}")
    );
}

/// The wheel's distance is for one trade: the order it was rolled for
/// carries it, and the next order - or the aim let go - starts bare.
#[test]
fn the_wheel_distance_is_spent_by_one_trade() {
    let dir = ScratchDir::new("desk-ruler-spent");
    let mut account = marked_account(&dir);
    let mut desk = Desk::default();
    let at = Point::new(400.0, 250.0);
    let mut rolled = frame(at, true, false);
    rolled.scroll_y = 40.0;

    desk.handle_input(&account, &rolled, Some(&LinearAxis));
    assert_eq!(desk.ruler.notches, 1);
    desk.handle_input(&account, &frame(at, false, false), Some(&LinearAxis));
    assert_eq!(desk.ruler.notches, 0, "letting go of the aim puts it away");

    desk.handle_input(&account, &rolled, Some(&LinearAxis));
    let pressed = desk.handle_input(&account, &frame(at, true, true), Some(&LinearAxis));
    let command = pressed.command.expect("the aimed click places");
    desk.carry_out(&mut account, command)
        .expect("the default ticket has no offsets to refuse");
    let order = account.working_orders()[0].clone();
    assert!(
        order
            .bracket
            .parts()
            .next()
            .is_some_and(|part| part.stop_loss.is_some()),
        "the order it was rolled for carries the pair"
    );
    assert_eq!(desk.ruler.notches, 0, "and spends it");
    assert_eq!(
        desk.account_env(&account, Side::Buy, Decimal::from(100))
            .ruler_levels,
        None,
        "a market press after it rests bare"
    );
}

/// Breakeven moves the stop to the average entry only while the position is
/// in profit at the last print - at or past the entry it would widen the
/// risk - and Close 50% exits half the open quantity, on either side.
#[test]
fn breakeven_waits_for_profit_and_close_half_takes_half() {
    let desk = Desk::default();
    for (side, profit, loss) in [(Side::Buy, 101, 99), (Side::Sell, 99, 101)] {
        let dir = ScratchDir::new("desk-position-actions");
        let mut account = marked_account(&dir);
        let flat = desk.position_actions(&account);
        assert_eq!((flat.breakeven, flat.close_half), (None, None), "flat");
        account.place_intent(quantick_trading::OrderIntent::market(
            side,
            Decimal::from(3),
        ));
        account.on_trade(&print(1, 100));
        let rows = [
            ("at the entry", 100, None),
            ("past it", loss, None),
            ("in profit", profit, Some(Decimal::from(100))),
        ];
        for (agg_id, (name, mark, breakeven)) in (2..).zip(rows) {
            account.on_trade(&print(agg_id, mark));
            let actions = desk.position_actions(&account);
            assert_eq!(actions.breakeven, breakeven, "{side:?} {name}");
            assert_eq!(
                actions.close_half,
                Some(Decimal::new(15, 1)),
                "{side:?} {name}"
            );
        }
    }
}

#[test]
fn a_list_that_shrinks_under_the_editor_leaves_it_on_a_strategy() {
    let mut editor = StrategyEditor::default();
    editor.settle_editing(Some(1), 2);
    editor.settle_editing(None, 1);
    assert_eq!(editor.editing, Some(0));
    editor.settle_editing(None, 0);
    assert_eq!(editor.editing, None);
}
