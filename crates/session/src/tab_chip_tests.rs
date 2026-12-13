use super::*;

const HEALTHY: FaceParts = FaceParts {
    symbol: 50.0,
    code: 20.0,
    marked: false,
    word: None,
    price: None,
    change: None,
    stage: Squeeze::OneLine,
};

/// The mock's BTCUSDT: a price and a change measured beside it.
const QUOTED: FaceParts = FaceParts {
    price: Some(52.0),
    change: Some(38.0),
    ..HEALTHY
};

#[test]
fn a_healthy_tab_hugs_icon_symbol_and_tag() {
    let face = lay_face(HEALTHY);
    let icon = Squeeze::OneLine.sizes().icon;
    assert_eq!(face.icon.x, TEXT_LEFT_PT + icon / 2.0);
    let symbol = face.symbol.expect("one line names the symbol");
    assert_eq!(symbol.x, TEXT_LEFT_PT + icon + PART_GAP_PT);
    assert_eq!(face.tag.x, symbol.x + 50.0 + PART_GAP_PT);
    assert_eq!(face.tag_width, 20.0 + 2.0 * TAG_PADDING_PT);
    assert_eq!(
        (face.mark, face.word, face.price, face.change),
        (None, None, None, None)
    );
    assert_eq!(face.width, face.tag.x + face.tag_width + PADDING_RIGHT_PT);
}

#[test]
fn one_line_reads_icon_symbol_venue_price_then_change() {
    let face = lay_face(QUOTED);
    let (price, change) = (face.price.unwrap(), face.change.unwrap());
    let tag_end = face.tag.x + face.tag_width;
    assert_eq!(price.x, tag_end + VALUE_GAP_PT);
    assert_eq!(change.x, price.x + 52.0 + CHANGE_GAP_PT);
    assert_eq!(face.width, change.x + 38.0 + PADDING_RIGHT_PT);
    assert!(
        [face.icon.dy, price.dy, change.dy]
            .iter()
            .all(|dy| *dy == 0.0)
    );
    let unpriced = lay_face(FaceParts {
        price: None,
        ..QUOTED
    });
    assert_eq!(unpriced.change.unwrap().x, tag_end + VALUE_GAP_PT);
    let lost = lay_face(FaceParts {
        marked: true,
        ..QUOTED
    });
    assert!(
        lost.price.unwrap().x > lost.mark.unwrap(),
        "state sits by the venue"
    );
}

#[test]
fn stacked_puts_symbol_over_venue_and_price_over_change_right_aligned() {
    let face = lay_face(FaceParts {
        stage: Squeeze::Stacked,
        ..QUOTED
    });
    let (symbol, price, change) = (
        face.symbol.unwrap(),
        face.price.unwrap(),
        face.change.unwrap(),
    );
    assert_eq!((symbol.dy, price.dy), (-STACK_DY_PT, -STACK_DY_PT));
    assert_eq!(
        (face.icon.dy, face.tag.dy, change.dy),
        (STACK_DY_PT, STACK_DY_PT, STACK_DY_PT)
    );
    assert_eq!(price.x + 52.0, change.x + 38.0, "one right edge");
    assert_eq!(face.width, price.x + 52.0 + PADDING_RIGHT_PT);
    assert!(face.width < lay_face(QUOTED).width);
}

#[test]
fn no_price_moves_the_change_beside_the_venue() {
    let face = lay_face(FaceParts {
        stage: Squeeze::NoPrice,
        ..QUOTED
    });
    assert_eq!(face.price, None);
    let change = face.change.unwrap();
    assert_eq!(change.x, face.tag.x + face.tag_width + LOW_GAP_PT);
    assert_eq!((change.dy, face.tag.dy), (STACK_DY_PT, STACK_DY_PT));
    let stacked = lay_face(FaceParts {
        stage: Squeeze::Stacked,
        ..QUOTED
    });
    assert!(face.width < stacked.width);
}

#[test]
fn the_last_squeeze_keeps_the_icon_over_the_venue_alone() {
    let face = lay_face(FaceParts {
        stage: Squeeze::IconOverVenue,
        marked: true,
        word: Some(30.0),
        ..QUOTED
    });
    assert_eq!(
        (face.symbol, face.price, face.change, face.word),
        (None, None, None, None)
    );
    let column = face.tag_width.max(face.icon.pt);
    assert_eq!(face.icon.x, TEXT_LEFT_PT + column / 2.0);
    assert_eq!(face.tag.x + face.tag_width / 2.0, face.icon.x, "centred");
    assert!(face.icon.dy < 0.0 && face.tag.dy > 0.0);
    assert!(face.mark.is_some(), "a lost feed still says so");
}

#[test]
fn a_marked_feed_and_its_word_follow_the_tag() {
    let lost = lay_face(FaceParts {
        marked: true,
        ..HEALTHY
    });
    let tag_end = lost.tag.x + lost.tag_width;
    assert_eq!(lost.mark, Some(tag_end + PART_GAP_PT + MARK_RADIUS_PT));
    let lost_end = tag_end + PART_GAP_PT + 2.0 * MARK_RADIUS_PT;
    assert_eq!(lost.width, lost_end + PADDING_RIGHT_PT);
    let replay = lay_face(FaceParts {
        marked: true,
        word: Some(30.0),
        ..HEALTHY
    });
    let word = replay.word.unwrap().x;
    assert_eq!(word, replay.mark.unwrap() + MARK_RADIUS_PT + WORD_GAP_PT);
    assert_eq!(replay.width, word + 30.0 + PADDING_RIGHT_PT);
    assert!(replay.width > lost.width && lost.width > lay_face(HEALTHY).width);
}

#[test]
fn a_long_venue_code_is_capped_in_its_tag() {
    let long = lay_face(FaceParts {
        code: 400.0,
        ..HEALTHY
    });
    assert_eq!(long.tag_width, TAG_CODE_MAX_PT + 2.0 * TAG_PADDING_PT);
}

/// A tab is measured once; a new code, mark or scale measures it again,
/// and a closed tab is forgotten.
#[test]
fn a_face_is_measured_again_only_when_its_source_changes() {
    let measured = std::cell::Cell::new(0);
    let width = |text: &str, pt: f32| {
        measured.set(measured.get() + 1);
        text.len() as f32 * pt
    };
    let mut cache = FaceCache::default();
    let source = FaceSource {
        symbol: "WINZ26",
        code: "MT5",
        marked: false,
        word: None,
        price: None,
        change: None,
        stage: Squeeze::OneLine,
        scale: 1.0,
    };
    let first = cache.layout(1, &source, width);
    assert_eq!(measured.get(), 2, "the symbol and the code");
    assert_eq!(cache.layout(1, &source, width), first);
    assert_eq!(measured.get(), 2, "kept");
    let replay = FaceSource {
        marked: true,
        word: Some("Replay"),
        ..source
    };
    assert!(cache.layout(1, &replay, width).width > first.width);
    assert_eq!(measured.get(), 5);
    let rescaled = FaceSource {
        scale: 2.0,
        ..replay
    };
    cache.layout(1, &rescaled, width);
    assert_eq!(measured.get(), 8);
    cache.layout(2, &source, width);
    cache.keep([2]);
    cache.layout(1, &source, width);
    assert_eq!(measured.get(), 12, "tab 1 was forgotten");
    let squeezed = FaceSource {
        stage: Squeeze::IconOverVenue,
        ..source
    };
    cache.layout(1, &squeezed, width);
    assert_eq!(
        measured.get(),
        13,
        "the last squeeze measures the code alone"
    );
    cache.layout(1, &source, width);
    assert_eq!(
        measured.get(),
        13,
        "each stage's face is kept beside the others"
    );
}

/// The price and the change are kept by their shape: a tick that only
/// changes digits keeps the tab's width; a longer price or a flipped
/// sign measures again.
#[test]
fn an_ordinary_tick_keeps_the_tabs_width() {
    let measured = std::cell::Cell::new(0);
    let width = |text: &str, pt: f32| {
        measured.set(measured.get() + 1);
        let narrow = text.chars().filter(|c| *c == '1').count() as f32;
        (text.chars().count() as f32 - narrow / 2.0) * pt
    };
    let mut cache = FaceCache::default();
    let quoted = |price, change| FaceSource {
        symbol: "BTCUSDT",
        code: "BIN",
        marked: false,
        word: None,
        price: Some(price),
        change: Some(change),
        stage: Squeeze::OneLine,
        scale: 1.0,
    };
    let face = cache.layout(1, &quoted("76200.00", "+1.12%"), width);
    let once = measured.get();
    assert_eq!(cache.layout(1, &quoted("76211.10", "+0.98%"), width), face);
    assert_eq!(measured.get(), once, "the same shape is not measured again");
    let mut digits = |id, price| cache.layout(id, &quoted(price, "+1.12%"), width).width;
    assert_eq!(
        digits(9, "11111.11"),
        digits(10, "00000.00"),
        "the widest digit"
    );
    assert!(cache.layout(1, &quoted("176200.00", "+1.12%"), width).width > face.width);
    cache.layout(1, &quoted("76200.00", "\u{2212}1.12%"), width);
    assert!(measured.get() > once, "a new length or sign measures again");
}

/// The mock's strip, 1,620 points: up to 6 tabs on one line, 7 to 10
/// stacked, 11 to 14 without a price, then the icon over the venue.
#[test]
fn the_closed_tabs_squeeze_by_stage_as_the_strip_fills() {
    let strip = 1_620.0;
    assert_eq!(Squeeze::of_strip(0, strip), Squeeze::OneLine);
    assert_eq!(Squeeze::of_strip(6, strip), Squeeze::OneLine);
    assert_eq!(Squeeze::of_strip(7, strip), Squeeze::Stacked);
    assert_eq!(Squeeze::of_strip(10, strip), Squeeze::Stacked);
    assert_eq!(Squeeze::of_strip(11, strip), Squeeze::NoPrice);
    assert_eq!(Squeeze::of_strip(14, strip), Squeeze::NoPrice);
    assert_eq!(Squeeze::of_strip(15, strip), Squeeze::IconOverVenue);
    assert_eq!(Squeeze::of_strip(26, strip), Squeeze::IconOverVenue);
}

#[test]
fn each_stage_starts_where_the_room_per_tab_runs_short() {
    let at = |room: f32| Squeeze::of_strip(4, 4.0 * room);
    assert_eq!(at(ONE_LINE_ROOM_PT), Squeeze::OneLine);
    assert_eq!(at(ONE_LINE_ROOM_PT - 0.5), Squeeze::Stacked);
    assert_eq!(at(STACKED_ROOM_PT), Squeeze::Stacked);
    assert_eq!(at(STACKED_ROOM_PT - 0.5), Squeeze::NoPrice);
    assert_eq!(at(NO_PRICE_ROOM_PT), Squeeze::NoPrice);
    assert_eq!(at(NO_PRICE_ROOM_PT - 0.5), Squeeze::IconOverVenue);
    assert_eq!(Squeeze::IconOverVenue.for_tab(true), Squeeze::OneLine);
    assert_eq!(Squeeze::NoPrice.for_tab(false), Squeeze::NoPrice);
}

#[test]
fn a_strip_squeezes_further_when_the_measured_faces_do_not_fit() {
    let needed = |stage| match stage {
        Squeeze::OneLine => 900.0,
        Squeeze::Stacked => 700.0,
        Squeeze::NoPrice => 500.0,
        Squeeze::IconOverVenue => 300.0,
    };
    assert_eq!(Squeeze::OneLine.fitting(900.0, needed), Squeeze::OneLine);
    assert_eq!(Squeeze::OneLine.fitting(899.0, needed), Squeeze::Stacked);
    assert_eq!(Squeeze::Stacked.fitting(500.0, needed), Squeeze::NoPrice);
    assert_eq!(
        Squeeze::OneLine.fitting(100.0, needed),
        Squeeze::IconOverVenue,
        "the last squeeze stands; the overflow takes the rest"
    );
    let mut asked = Vec::new();
    let fit = Squeeze::Stacked.fitting(1_000.0, |stage| {
        asked.push(stage);
        0.0
    });
    assert_eq!(
        (fit, asked),
        (Squeeze::Stacked, vec![Squeeze::Stacked]),
        "never wider"
    );
}

/// Only the open tab keeps room for its ×; a closed one covers its
/// face's end, and the last squeeze has none.
#[test]
fn only_the_open_tab_reserves_room_for_its_close_target() {
    let open = CloseTarget::of(true, Squeeze::OneLine);
    assert_eq!(
        (open, open.reserve()),
        (CloseTarget::Beside, CLOSE_TARGET_PT)
    );
    for stage in [Squeeze::OneLine, Squeeze::Stacked, Squeeze::NoPrice] {
        let closed = CloseTarget::of(false, stage);
        assert_eq!((closed, closed.reserve()), (CloseTarget::Over, 0.0));
        assert_eq!(closed.width(), CLOSE_TARGET_PT, "over the face's end");
    }
    let last = CloseTarget::of(false, Squeeze::IconOverVenue);
    assert_eq!(
        (last, last.reserve(), last.width()),
        (CloseTarget::None, 0.0, 0.0)
    );
}

#[test]
fn the_close_slot_shows_the_cross_on_the_active_or_hovered_chip_only() {
    let over = CloseTarget::Over;
    assert_eq!(over.slot(false, false), CloseSlot::Empty);
    assert_eq!(over.slot(false, true), CloseSlot::Close, "hover");
    assert_eq!(
        CloseTarget::Beside.slot(true, false),
        CloseSlot::Close,
        "active"
    );
    for (active, hovered) in [(false, false), (false, true), (true, false)] {
        let slot = CloseTarget::None.slot(active, hovered);
        assert_eq!(slot, CloseSlot::Empty, "no target, no × to hit");
    }
}
