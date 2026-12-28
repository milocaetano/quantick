use super::*;

/// A leg's tag: the pill at rest, the whole statement open, the R:R while
/// dragging, and the order's id while it has not filled.
#[test]
fn a_leg_tag_says_what_it_is_and_what_it_is_worth() {
    let mut paint = LegPaint {
        owner: BracketTarget::Position,
        owner_ref: None,
        leg: Leg::StopLoss,
        side: Side::Buy,
        reference: Decimal::from(100),
        quantity: Decimal::ONE,
        level: Some(Decimal::from(95)),
        other_level: Some(Decimal::from(110)),
        pending: false,
    };
    let stop = Decimal::from(95);
    let pnl = PnlReader::plain().of("WIN$N");
    assert_eq!(
        leg_tag_text(&paint, stop, false, false, pnl, (Prices::default(), true)),
        "SL -5 pts × 1"
    );
    assert_eq!(
        leg_tag_text(&paint, stop, true, false, pnl, (Prices::default(), true)),
        "SL -5 pts × 1"
    );
    // Between two ticks the axis chip rounds, so the tag says the price.
    let between = Decimal::new(975, 1);
    assert_eq!(
        leg_tag_text(
            &paint,
            between,
            false,
            false,
            pnl,
            (Prices::default(), true)
        ),
        "SL @ 97.5 -2.5 pts × 1"
    );
    assert_eq!(
        leg_tag_text(&paint, stop, true, true, pnl, (Prices::default(), true)),
        "SL -5 pts × 1 · R:R 2"
    );
    paint.owner = BracketTarget::Order(OrderId(3));
    paint.pending = true;
    assert_eq!(
        leg_tag_text(&paint, stop, false, false, pnl, (Prices::default(), true)),
        "#3 SL -5 pts × 1"
    );
    assert_eq!(
        leg_tag_text(&paint, stop, true, false, pnl, (Prices::default(), true)),
        "#3 SL -5 pts × 1 · on fill"
    );
}

/// The cancel the chart's cross asks for reaches the venue: the order it
/// names is gone from the working list, and its neighbour is untouched.
#[test]
fn a_chart_cancel_removes_exactly_the_order_it_names() {
    let dir = ScratchDir::new("desk-cancel-carry");
    let mut account = marked_account(&dir);
    let mut desk = Desk::default();
    let (first, second) = rest_two_limits(&mut desk, &mut account);

    assert_eq!(
        desk.carry_out(&mut account, ChartCommand::CancelOrder(first)),
        Ok(())
    );

    let left: Vec<_> = account.working_orders().iter().collect();
    assert_eq!(left.len(), 1, "one order is left");
    assert_eq!(left[0].id, second, "the other order is the one that stays");
    assert_eq!(
        left[0].price,
        Some(Decimal::from(90)),
        "and it still rests where it was placed"
    );

    // A stale id, such as a second click on a cross already acted on,
    // changes nothing.
    assert_eq!(
        desk.carry_out(&mut account, ChartCommand::CancelOrder(first)),
        Ok(())
    );
    assert_eq!(account.working_orders().len(), 1, "a stale cancel is inert");
}

/// The drop of an order line's drag reaches the venue: the order keeps its
/// id and moves to the dropped price, and no other order is touched.
#[test]
fn a_chart_reprice_moves_the_order_it_names_and_no_other() {
    let dir = ScratchDir::new("desk-amend-carry");
    let mut account = marked_account(&dir);
    let mut desk = Desk::default();
    let (first, second) = rest_two_limits(&mut desk, &mut account);
    let before: Vec<_> = account.working_orders().to_vec();

    assert_eq!(
        desk.carry_out(
            &mut account,
            ChartCommand::AmendOrder {
                id: first,
                price: Decimal::from(97),
            },
        ),
        Ok(())
    );

    let after = account.working_orders();
    assert_eq!(after.len(), 2, "a reprice neither adds nor removes");
    let moved = after.iter().find(|o| o.id == first).expect("same id");
    assert_eq!(moved.price, Some(Decimal::from(97)), "the line moved");
    assert_eq!(moved.quantity, before[0].quantity, "nothing else changed");
    let other = after.iter().find(|o| o.id == second).expect("neighbour");
    assert_eq!(
        *other, before[1],
        "the other order is byte for byte as it was"
    );
}

/// A drag begun beside the plot, on an open price axis's divider, or on the
/// chrome over a closed one's edge, asks the desk for nothing wherever it goes
/// and is released: over an order, over its ✕ or on open canvas, with a ticket
/// armed and with the aim key held.
#[test]
fn a_drag_begun_on_a_price_axis_never_places_moves_or_cancels_an_order() {
    let dir = ScratchDir::new("desk-axis-drag");
    let mut account = marked_account(&dir);
    let mut desk = Desk::default();
    rest_two_limits(&mut desk, &mut account);
    let resting = account.working_orders();
    let axis = Some(&LinearAxis as &dyn PriceAxis);
    let line = LinearAxis.y(95.0);
    let cross = close_button_rect(600.0, clamp_tag_center(line, 0.0, 400.0)).center();
    let path = [Point::new(700.0, line), cross, Point::new(300.0, 50.0)];
    for (from, on_chrome) in [(803.0, false), (795.0, true)] {
        for (armed, aiming) in [(true, false), (false, true), (true, true)] {
            desk.armed = armed.then_some(ArmedPlacement {
                side: Side::Buy,
                kind: EntryKind::Limit,
            });
            let press = ChartFrame {
                on_chrome,
                primary_down: true,
                ..beside_tape(Point::new(from, line), aiming, true)
            };
            let moves = path.map(|at| ChartFrame {
                primary_down: true,
                ..beside_tape(at, aiming, false)
            });
            let releases = path.map(|at| ChartFrame {
                primary_released: true,
                ..beside_tape(at, aiming, false)
            });
            for frame in [press].iter().chain(&moves).chain(&releases) {
                let told = desk.handle_input(&account, frame, axis);
                assert_eq!(told.command, None, "{from} {armed} {aiming}");
                assert!(!told.owned && desk.gesture.drag == PaperDrag::None);
            }
            assert_eq!(desk.armed.is_some(), armed, "the ticket stays as it was");
        }
    }
    assert_eq!(account.working_orders(), resting);
}

/// On the pane's chrome (the tape chip, the lane divider, a floating
/// control) no paper press starts and no paper cursor shows: the aim, its
/// press, a line grab, an armed click and a ✕ all stand down. A drag
/// already in the hand keeps following across it.
#[test]
fn the_panes_chrome_stands_every_paper_press_down() {
    let dir = ScratchDir::new("desk-on-chrome");
    let mut account = marked_account(&dir);
    let mut desk = Desk::default();
    let (first, _) = rest_two_limits(&mut desk, &mut account);
    let on_chrome = |pointer, aiming, pressed| ChartFrame {
        on_chrome: true,
        ..beside_tape(pointer, aiming, pressed)
    };
    let axis = Some(&LinearAxis as &dyn PriceAxis);

    let below = Point::new(700.0, LinearAxis.y(85.0));
    desk.handle_input(&account, &on_chrome(below, true, false), axis);
    assert_eq!(desk.gesture.cmd_preview, None, "no aim on the chrome");
    let aimed = desk.handle_input(&account, &on_chrome(below, true, true), axis);
    assert_eq!(aimed.command, None, "the held key's press rests nothing");

    let on_line = Point::new(700.0, LinearAxis.y(95.0));
    desk.handle_input(&account, &on_chrome(on_line, false, false), axis);
    let band = beside_tape(on_line, false, false).tag_band();
    assert_eq!(
        desk.gesture
            .hover_cursor(&account, on_line, band, &LinearAxis),
        None,
        "the chrome's cursor stands over the line"
    );
    let grabbed = desk.handle_input(&account, &on_chrome(on_line, false, true), axis);
    assert!(!grabbed.owned, "the press on the chrome grabs no line");
    assert_eq!(desk.gesture.drag, PaperDrag::None);

    desk.armed = Some(ArmedPlacement {
        side: Side::Sell,
        kind: EntryKind::Limit,
    });
    let armed = desk.handle_input(
        &account,
        &on_chrome(Point::new(700.0, 50.0), false, true),
        axis,
    );
    assert_eq!(armed.command, None, "the armed click is the chrome's");
    assert!(desk.armed.is_some(), "and the ticket stays armed");
    desk.armed = None;

    let cross = close_button_rect(600.0, clamp_tag_center(on_line.y, 0.0, 400.0)).center();
    let closed = desk.handle_input(&account, &on_chrome(cross, false, true), axis);
    assert_eq!(
        closed.command, None,
        "the ✕ under the chrome cancels nothing"
    );

    desk.handle_input(&account, &beside_tape(on_line, false, true), axis);
    assert_eq!(desk.gesture.drag, PaperDrag::Order(first), "grabbed off it");
    let held = ChartFrame {
        primary_down: true,
        ..on_chrome(Point::new(700.0, LinearAxis.y(92.0)), false, false)
    };
    assert!(desk.handle_input(&account, &held, axis).owned);
    assert!(
        desk.gesture
            .drag_price
            .is_some_and(|price| (price - 92.4).abs() < 1e-4),
        "the drag follows across the chrome, less the 4 px that made it one"
    );

    let released = ChartFrame {
        primary_released: true,
        ..beside_tape(on_line, false, false)
    };
    desk.handle_input(&account, &released, axis);
    let off = desk.handle_input(&account, &beside_tape(cross, false, true), axis);
    assert_eq!(
        off.command,
        Some(ChartCommand::CancelOrder(first)),
        "off the chrome the same ✕ cancels"
    );
}

/// The aim's chips say what each leg is worth if the order fills and the
/// leg is hit, money and points both, and never the price the gutter chip
/// already shows - the trader's own B3 numbers from the request.
#[test]
fn the_aim_says_what_each_leg_is_worth_and_never_its_price() {
    let (declared, settings) = win_reader_parts();
    let reader = PnlReader {
        book: PnlBook::declared_only(&declared),
        settings: &settings,
    };
    let pnl = reader.of("WINV26");
    let aim = |leg, level: i64, quantity: Option<i64>| AimLeg {
        leg,
        side: Side::Buy,
        entry: Decimal::from(209_755),
        level: Decimal::from(level),
        quantity: quantity.map(Decimal::from),
    };
    assert_eq!(
        aim_leg_text(
            &aim(Leg::TakeProfit, 210_215, Some(1)),
            None,
            None,
            true,
            pnl
        ),
        "TP +92.00 BRL · +460 pts × 1 · 1:1"
    );
    assert_eq!(
        aim_leg_text(&aim(Leg::StopLoss, 209_295, Some(1)), None, None, true, pnl),
        "SL -92.00 BRL · -460 pts × 1 · 1:1"
    );
    assert_eq!(
        aim_leg_text(
            &aim(Leg::TakeProfit, 210_215, Some(2)),
            None,
            Some("2"),
            false,
            pnl
        ),
        "TP +184.00 BRL · +460 pts × 2 · 2",
        "a rung is worth its own slice, and names it"
    );
    assert_eq!(
        aim_leg_text(&aim(Leg::TakeProfit, 210_215, None), None, None, true, pnl),
        "TP · 1:1",
        "no size to read, no worth to invent"
    );
    assert_eq!(
        aim_leg_text(
            &aim(Leg::TakeProfit, 210_215, Some(1)),
            Some("210215"),
            None,
            false,
            pnl
        ),
        "TP @ 210215 +92.00 BRL · +460 pts × 1",
        "its price, where the axis is closed"
    );
}

/// A click that never travels, on the position's line or on a leg, flips
/// money and points; a pull from the same line still makes a leg, and the
/// entry line offers the hand, not a refusal.
#[test]
fn a_click_on_the_position_or_a_leg_flips_money_and_points() {
    let dir = ScratchDir::new("desk-flip");
    let mut account = marked_account(&dir);
    let mut desk = Desk::default();
    account.place_intent(quantick_trading::OrderIntent::market(
        Side::Buy,
        Decimal::ONE,
    ));
    account.on_trade(&print(1, 100));
    let entry = Point::new(400.0, 200.0);
    assert_eq!(
        desk.gesture
            .hover_cursor(&account, entry, chart(), &LinearAxis),
        Some(CursorHint::PointingHand)
    );

    let before = account.pnl_primary();
    desk.handle_input(&account, &frame(entry, false, true), Some(&LinearAxis));
    let click = desk.handle_input(&account, &held(entry, false, true), Some(&LinearAxis));
    assert_eq!(click.command, Some(ChartCommand::FlipPnl));
    desk.carry_out(&mut account, ChartCommand::FlipPnl)
        .expect("a flip has nothing to refuse");
    assert_ne!(account.pnl_primary(), before, "the leading figure flipped");
    assert!(desk.take_pnl_flip(), "the host is told to save it");
    assert!(!desk.take_pnl_flip(), "once");

    // The same press, pulled: a take profit is born, nothing flips.
    let target = Point::new(400.0, 150.0);
    desk.handle_input(&account, &frame(entry, false, true), Some(&LinearAxis));
    desk.handle_input(&account, &held(target, true, false), Some(&LinearAxis));
    let pulled = desk.handle_input(&account, &held(target, false, true), Some(&LinearAxis));
    let Some(
        command @ ChartCommand::AmendLeg {
            leg: Leg::TakeProfit,
            ..
        },
    ) = pulled.command
    else {
        panic!("a pull makes a leg, not a flip: {:?}", pulled.command);
    };
    desk.carry_out(&mut account, command).expect("a leg takes");

    // A click on the leg it made flips back.
    desk.handle_input(&account, &frame(target, false, true), Some(&LinearAxis));
    let click = desk.handle_input(&account, &held(target, false, true), Some(&LinearAxis));
    assert_eq!(click.command, Some(ChartCommand::FlipPnl));
    desk.carry_out(&mut account, ChartCommand::FlipPnl)
        .expect("a flip has nothing to refuse");
    assert_eq!(account.pnl_primary(), before, "and back");
}

/// A line in the hand sits on the snapped price it says; a line
/// at rest, or one beside the dragged one, keeps its own level.
#[test]
fn a_dragged_line_sits_on_the_snapped_price_it_says() {
    let dir = ScratchDir::new("desk-shown-level");
    let mut account = marked_account(&dir);
    let mut desk = Desk::default();
    let (first, second) = rest_two_limits(&mut desk, &mut account);
    let rung = |order| PaperDrag::Rung {
        order,
        index: 0,
        leg: Leg::TakeProfit,
    };
    let level = Decimal::from(95);
    for (row, held, line) in [
        ("order", PaperDrag::Order(first), PaperDrag::Order(first)),
        ("rung", rung(first), rung(first)),
    ] {
        let gesture = Gesture {
            drag: held,
            drag_price: Some(97.4),
            ..Gesture::default()
        };
        let shown = gesture
            .shown_level(line, Some(level), &account)
            .expect("a held line shows");
        assert!(shown.held, "{row}: the hand holds it");
        assert!(
            (shown.price - 97.0).abs() < 1e-9,
            "{row}: it sits on the price it says"
        );
        assert_eq!(
            shown.level,
            Decimal::from(97),
            "{row}: it says the snapped price"
        );

        let beside = match line {
            PaperDrag::Order(_) => PaperDrag::Order(second),
            _ => rung(second),
        };
        let resting = gesture
            .shown_level(beside, Some(level), &account)
            .expect("a resting line shows");
        assert!(!resting.held, "{row}: the line beside it is not held");
        assert_eq!(resting.level, level, "{row}: and keeps its own level");
        assert!(
            (resting.price - 95.0).abs() < 1e-9,
            "{row}: at its own price"
        );
    }
    let idle = Gesture::default();
    assert!(
        !idle
            .shown_level(PaperDrag::None, Some(level), &account)
            .expect("a level shows")
            .held,
        "no line is held while nothing is dragged"
    );
}

/// A create-drag holds its leg only while that leg does not exist: the
/// preview rides the pointer, and a leg that already rests keeps its level.
#[test]
fn a_creating_leg_shows_only_while_absent() {
    let dir = ScratchDir::new("desk-creating-leg");
    let account = marked_account(&dir);
    let owner = BracketTarget::Position;
    let line = PaperDrag::Leg {
        owner,
        leg: Leg::StopLoss,
    };
    let creating = Gesture {
        drag: PaperDrag::CreateLeg {
            owner,
            leg: Leg::StopLoss,
        },
        drag_price: Some(93.2),
        ..Gesture::default()
    };
    let preview = creating
        .shown_level(line, None, &account)
        .expect("the leg being created shows");
    assert!(preview.held, "the absent leg rides the hand");
    assert_eq!(preview.level, Decimal::from(93));

    let rests = creating
        .shown_level(line, Some(Decimal::from(95)), &account)
        .expect("a resting leg shows");
    assert!(!rests.held, "an existing leg is not the one being created");
    assert_eq!(rests.level, Decimal::from(95));

    let other = PaperDrag::Leg {
        owner,
        leg: Leg::TakeProfit,
    };
    assert_eq!(
        creating.shown_level(other, None, &account),
        None,
        "the other absent leg shows nothing"
    );
    assert_eq!(
        Gesture::default().shown_level(line, None, &account),
        None,
        "and with no hand an absent leg shows nothing"
    );
}

/// The open tag names the plate and the level it shows, and an order that can
/// cancel itself says where, in the tag and in the dock's row alike.
#[test]
fn an_expanded_order_tag_carries_its_plate_and_cancel_level() {
    let dir = ScratchDir::new("desk-order-words");
    let mut account = marked_account(&dir);
    let mut desk = Desk::default();
    let (first, _) = rest_two_limits(&mut desk, &mut account);
    let mut order = account
        .working_orders()
        .iter()
        .find(|order| order.id == first)
        .expect("the first limit rests")
        .clone();
    let plate = account.plate_id(first);
    let shown = Decimal::from(96);
    let plain = Prices::default();

    assert_eq!(
        order_tag_text(&order, plate, shown, false, plain),
        "BUY LMT 1"
    );
    assert_eq!(
        order_tag_text(&order, plate, shown, true, plain),
        format!("#{plate} BUY LMT 1 @ 96")
    );
    assert_eq!(order_row_text(&order, plain), "LMT 1 @ 95");

    order.cancel_at = Some(Decimal::from(105));
    assert_eq!(
        order_tag_text(&order, plate, shown, false, plain),
        "BUY LMT 1",
        "the pill stays short"
    );
    assert_eq!(
        order_tag_text(&order, plate, shown, true, plain),
        format!("#{plate} BUY LMT 1 @ 96 · cancels @ 105")
    );
    assert_eq!(order_row_text(&order, plain), "LMT 1 @ 95 · cancels @ 105");
    assert_eq!(
        rung_tag_text(
            Leg::TakeProfit,
            Side::Buy,
            Decimal::from(95),
            Decimal::from(99),
            Decimal::ONE,
            PnlReader::plain().of("DESKX"),
            plain,
        ),
        "TP 99 · 1 · +4 pts × 1"
    );
}

/// The chart menu offers all four resting entries at the clicked price; the
/// two that cannot rest there are refused in the sim core's own words.
#[test]
fn the_context_menu_entries_rest_only_on_their_side_of_the_market() {
    let mark = Decimal::from(100);
    for (row, price, valid) in [
        (
            "below the market",
            Decimal::from(95),
            [true, false, false, true],
        ),
        (
            "above the market",
            Decimal::from(105),
            [false, true, true, false],
        ),
    ] {
        let entries = context_entries(Some(Decimal::from(2)), price, mark, Prices::default());
        let shape: Vec<_> = entries
            .iter()
            .map(|entry| (entry.side, entry.kind))
            .collect();
        assert_eq!(
            shape,
            [
                (Side::Buy, EntryKind::Limit),
                (Side::Buy, EntryKind::Stop),
                (Side::Sell, EntryKind::Limit),
                (Side::Sell, EntryKind::Stop),
            ],
            "{row}"
        );
        for (entry, valid) in entries.iter().zip(valid) {
            assert_eq!(entry.refusal.is_none(), valid, "{row}: {}", entry.label);
        }
        assert_eq!(entries[0].label, format!("BUY 2 limit @ {price}"), "{row}");
    }
    let below = context_entries(
        Some(Decimal::ONE),
        Decimal::from(95),
        mark,
        Prices::default(),
    );
    assert_eq!(
        below[1].refusal.as_deref(),
        Some(
            "a buy stop must sit above the market (it chases strength) - to buy below the market use a limit"
        ),
        "a refusal speaks the sim core's words"
    );
    assert_eq!(
        below[2].refusal.as_deref(),
        Some(
            "a sell limit at or below the market would fill immediately - use a market order, or a stop to sell a breakdown"
        )
    );
    let no_size = context_entries(None, Decimal::from(95), mark, Prices::default());
    assert_eq!(no_size[3].label, "SELL ? stop @ 95", "no size reads `?`");
}

/// A closed price axis hands the desk a plot that ends short of the price tags
/// inside it. The ✕ is found where the tag moved to and nowhere else; with the
/// axis open the band is the candles' own, to the pixel.
#[test]
fn a_shortened_plot_moves_the_tags_and_their_cancel_with_it() {
    let candles = beside_tape(Point::default(), false, false).chart;
    assert_eq!(tag_band(candles, chart()), candles, "open, beside the tape");
    assert_eq!(tag_band(chart(), chart()), chart(), "open, no tape");
    let band = Bounds::from_min_max(Point::new(0.0, 0.0), Point::new(740.0, 400.0));
    assert_eq!(
        tag_band(band, chart()),
        band,
        "the desk keeps the host's band"
    );

    let dir = ScratchDir::new("desk-shortened-plot");
    let mut account = marked_account(&dir);
    let mut desk = Desk::default();
    let (first, _) = rest_two_limits(&mut desk, &mut account);
    let y = clamp_tag_center(LinearAxis.y(95.0), 0.0, 400.0);
    let mut press = |right: f32, on_chrome: bool| {
        let at = close_button_rect(right, y).center();
        let pressed = ChartFrame {
            chart: band,
            on_chrome,
            ..frame(at, false, true)
        };
        let command = (desk.handle_input(&account, &pressed, Some(&LinearAxis))).command;
        let off = ChartFrame {
            chart: band,
            primary_released: true,
            ..frame(Point::new(at.x, 390.0), false, false)
        };
        desk.handle_input(&account, &off, Some(&LinearAxis));
        command
    };
    assert_eq!(press(740.0, false), Some(ChartCommand::CancelOrder(first)));
    assert_eq!(press(800.0, false), None, "where the price tags stand now");
    // The scaling band of a closed axis is the pane's chrome.
    assert_eq!(press(740.0, true), None, "and chrome cancels nothing");
}
