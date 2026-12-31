use super::*;

fn raw(price: &str, size: &str) -> RawLevel {
    RawLevel {
        price: price.to_owned(),
        size: size.to_owned(),
        n: 1,
    }
}

fn image(time: i64, bid_size: &str) -> BookImage {
    BookImage {
        coin: "BTC".to_owned(),
        time,
        levels: [
            vec![raw("100", bid_size), raw("99", "3")],
            vec![raw("101", "4"), raw("102", "5")],
        ],
    }
}

fn wire(price: i64, quantity: i64) -> PluginBookLevelWire {
    level(Decimal::from(price), Decimal::from(quantity))
}

#[test]
fn the_first_image_is_a_snapshot_then_only_changes_go_out() {
    let mut mapper = BookMapper::new("btc");
    assert_eq!(
        mapper.map(&image(1_000, "2")),
        Ok(Some(BookFrame::Snapshot {
            time_ms: 1_000,
            bids: vec![wire(99, 3), wire(100, 2)],
            asks: vec![wire(101, 4), wire(102, 5)],
        }))
    );
    assert_eq!(
        mapper.map(&image(1_200, "2")),
        Ok(None),
        "an unchanged image"
    );
    let mut moved = image(1_500, "8");
    moved.levels[1].remove(1);
    assert_eq!(
        mapper.map(&moved),
        Ok(Some(BookFrame::Delta {
            time_ms: 1_500,
            bids: vec![wire(100, 8)],
            asks: vec![wire(102, 0)],
        }))
    );
}

#[test]
fn a_new_connection_opens_with_a_snapshot() {
    let mut mapper = BookMapper::new("BTC");
    let _ = mapper.map(&image(1_000, "2"));
    mapper.restart();
    assert!(!mapper.is_synchronized());
    assert!(matches!(
        mapper.map(&image(2_000, "2")),
        Ok(Some(BookFrame::Snapshot { .. }))
    ));
}

#[test]
fn a_crossed_image_is_left_out_and_the_last_one_stays() {
    let mut mapper = BookMapper::new("BTC");
    let mut crossed = image(1_000, "2");
    crossed.levels[0][0].price = "103".to_owned();
    assert_eq!(mapper.map(&crossed), Ok(None));
    assert!(!mapper.is_synchronized());
    assert_eq!(mapper.stats.crossed, 1);
}

#[test]
fn a_bad_image_is_rejected_whole() {
    let mut malformed = image(1_000, "2");
    malformed.levels[1][0].price = "oops".to_owned();
    let mut oversized = image(1_000, "2");
    oversized.levels[0] = (0..=HYPERLIQUID_LEVELS_PER_SIDE)
        .map(|offset| raw(&(100 - offset).to_string(), "1"))
        .collect();
    for (row, bad) in [("price", malformed), ("levels", oversized)] {
        let mut mapper = BookMapper::new("BTC");
        assert!(mapper.map(&bad).is_err(), "{row}");
        assert!(!mapper.is_synchronized(), "{row}");
    }
}

#[test]
fn venue_time_may_not_move_back_even_across_connections() {
    let mut mapper = BookMapper::new("BTC");
    let _ = mapper.map(&image(2_000, "2"));
    mapper.restart();
    assert_eq!(
        mapper.map(&image(1_999, "3")),
        Err(BookMapError::TimestampRegression {
            last_published_ms: 2_000,
            got_ms: 1_999,
        })
    );
}

#[test]
fn an_empty_visible_book_is_published_without_inventing_levels() {
    let empty = BookImage {
        coin: "BTC".to_owned(),
        time: 1_000,
        levels: [Vec::new(), Vec::new()],
    };
    assert_eq!(
        BookMapper::new("BTC").map(&empty),
        Ok(Some(BookFrame::Snapshot {
            time_ms: 1_000,
            bids: Vec::new(),
            asks: Vec::new(),
        }))
    );
}

#[test]
fn an_acknowledgement_with_extra_fields_is_accepted() {
    let text = r#"{"channel":"subscriptionResponse","data":{"method":"subscribe","subscription":{"type":"l2Book","coin":"BTC","nSigFigs":null}}}"#;
    assert_eq!(parse_book_message(text).unwrap(), BookMessage::Subscribed);
}
