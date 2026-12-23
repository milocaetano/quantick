use super::*;

/// An armed ticket's click rests over the tape lane as the aim's press
/// does: beside the candles and in tape only, both ways of resting an
/// order agree on where a click lands.
#[test]
fn an_armed_click_places_over_the_tape_lane() {
    let dir = ScratchDir::new("desk-armed-tape");
    let account = marked_account(&dir);
    let armed = ArmedPlacement {
        side: Side::Sell,
        kind: EntryKind::Limit,
    };
    for (layout, at) in [
        ("beside", beside_tape(Point::new(700.0, 50.0), false, true)),
        ("only", tape_only(Point::new(400.0, 50.0), false, true)),
    ] {
        let mut desk = Desk {
            armed: Some(armed),
            ..Desk::default()
        };
        let click = ChartFrame {
            primary_released: true,
            ..at
        };
        let outcome = desk.handle_input(&account, &click, Some(&LinearAxis));
        assert_eq!(
            outcome.command,
            Some(ChartCommand::PlaceArmed {
                armed,
                raw_price: 115.0,
            }),
            "{layout}: the armed click rests at the tape's price"
        );
    }
}

/// Near an order line over the tape lane the aim stands down, and the
/// press grabs the line there instead, with the cursor saying so: no dead
/// band between the two.
#[test]
fn an_order_line_is_grabbed_over_the_tape_lane() {
    let dir = ScratchDir::new("desk-grab-tape");
    let mut account = marked_account(&dir);
    let mut desk = Desk::default();
    let (first, _) = rest_two_limits(&mut desk, &mut account);
    let on_line = Point::new(700.0, LinearAxis.y(95.0));

    desk.handle_input(
        &account,
        &beside_tape(on_line, true, false),
        Some(&LinearAxis),
    );
    assert_eq!(desk.gesture.cmd_preview, None, "the line holds the pixel");
    let band = beside_tape(on_line, false, false).tag_band();
    assert_eq!(
        desk.gesture
            .hover_cursor(&account, on_line, band, &LinearAxis),
        Some(CursorHint::ResizeVertical),
        "the cursor offers the drag over the lane"
    );

    let outcome = desk.handle_input(
        &account,
        &beside_tape(on_line, false, true),
        Some(&LinearAxis),
    );
    assert!(outcome.owned, "the press is the line's");
    assert_eq!(desk.gesture.drag, PaperDrag::Order(first));
}

/// Tape only leaves the candles no width, so the tags anchor to the whole
/// plot instead of hanging off its left edge, and the ✕ the paint puts
/// there is the one the press finds. With room, the candles keep them.
#[test]
fn tape_only_anchors_the_tags_inside_the_plot() {
    let plot = chart();
    let candles = Bounds::from_min_max(Point::new(0.0, 0.0), Point::new(600.0, 400.0));
    assert_eq!(tag_band(candles, plot), candles, "candles keep their tags");
    assert_eq!(tape_only(Point::default(), false, false).tag_band(), plot);

    let dir = ScratchDir::new("desk-tags-tape");
    let mut account = marked_account(&dir);
    let mut desk = Desk::default();
    let (first, _) = rest_two_limits(&mut desk, &mut account);
    let y = LinearAxis.y(95.0);
    let cross = close_button_rect(plot.right(), clamp_tag_center(y, plot.top(), plot.bottom()));
    assert!(plot.contains(cross.center()), "the ✕ sits on the plot");

    let outcome = desk.handle_input(
        &account,
        &tape_only(cross.center(), false, true),
        Some(&LinearAxis),
    );
    assert_eq!(
        outcome.command,
        Some(ChartCommand::CancelOrder(first)),
        "the press finds the ✕ where it is painted"
    );
}

/// An armed click asks to place at the clicked price, and Escape's first
/// layer is the armed entry, then the line in the hand.
#[test]
fn an_armed_click_asks_to_place_and_escape_peels_one_layer() {
    let dir = ScratchDir::new("desk-armed");
    let account = marked_account(&dir);
    let mut desk = Desk::default();
    let armed = ArmedPlacement {
        side: Side::Sell,
        kind: EntryKind::Limit,
    };
    desk.armed = Some(armed);
    let at = Point::new(400.0, 50.0);

    let click = ChartFrame {
        primary_released: true,
        ..frame(at, false, true)
    };
    let outcome = desk.handle_input(&account, &click, Some(&LinearAxis));
    assert_eq!(
        outcome.command,
        Some(ChartCommand::PlaceArmed {
            armed,
            raw_price: 115.0,
        })
    );
    assert!(desk.armed.is_some(), "disarming waits for the venue's yes");

    desk.gesture.drag = PaperDrag::Order(OrderId(7));
    desk.gesture.drag_price = Some(101.0);
    assert!(desk.cancel_gesture(), "the armed entry goes first");
    assert!(desk.armed.is_none());
    assert_eq!(desk.gesture.drag, PaperDrag::Order(OrderId(7)));
    assert!(desk.cancel_gesture(), "then the line in the hand");
    assert_eq!(desk.gesture.drag, PaperDrag::None);
    assert_eq!(desk.gesture.drag_price, None);
    assert!(!desk.cancel_gesture(), "and then nothing is left");
}

/// The armed click disarms only when the venue took the order: a refused
/// price and an unreadable offset both leave it armed for the next click,
/// and only the offset's complaint comes back for the host to show.
#[test]
fn an_armed_click_disarms_only_when_the_venue_takes_it() {
    let dir = ScratchDir::new("desk-armed-carry");
    let mut account = marked_account(&dir);
    let mut desk = Desk::default();
    let armed = ArmedPlacement {
        side: Side::Sell,
        kind: EntryKind::Limit,
    };
    desk.armed = Some(armed);

    // A sell limit under the market is not a resting order.
    let refused = desk.carry_out(
        &mut account,
        ChartCommand::PlaceArmed {
            armed,
            raw_price: 85.0,
        },
    );
    assert_eq!(refused, Ok(()), "a venue refusal is the account's toast");
    assert!(account.take_toast().is_some(), "the refusal is explained");
    assert!(account.working_orders().is_empty());
    assert_eq!(desk.armed, Some(armed), "refused, so still armed");

    // An offset that does not parse never reaches the venue.
    desk.ticket.stop_offset_text = "abc".to_owned();
    let unreadable = desk.carry_out(
        &mut account,
        ChartCommand::PlaceArmed {
            armed,
            raw_price: 115.0,
        },
    );
    assert_eq!(
        unreadable,
        Err(PaperError::invalid(
            "SIM: the stop offset must be a positive number of points - got `abc`"
        ))
    );
    assert!(account.working_orders().is_empty());
    assert_eq!(desk.armed, Some(armed), "unreadable, so still armed");

    // Taken: one order rests, and the click is spent.
    desk.ticket.stop_offset_text.clear();
    let taken = desk.carry_out(
        &mut account,
        ChartCommand::PlaceArmed {
            armed,
            raw_price: 115.0,
        },
    );
    assert_eq!(taken, Ok(()));
    assert_eq!(account.working_orders().len(), 1);
    assert_eq!(desk.armed, None, "taken, so disarmed");
}
