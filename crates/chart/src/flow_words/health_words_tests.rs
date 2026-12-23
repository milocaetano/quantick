use std::sync::Arc;

use super::*;
use quantick_orderflow::engine::BookLadder;

fn level(price: i64, quantity: i64) -> BookLevel {
    BookLevel::new(Decimal::new(price, 0), Decimal::new(quantity, 0)).unwrap()
}

#[test]
fn book_health_names_the_ladder_only_while_one_is_published() {
    let mut published = BookPublished::initial();
    let words = BookHealthWords::of(&published);
    assert_eq!((words.book_now, words.ladder), (None, None));
    assert!(words.levels.ends_with("· 0 bid / 0 ask levels"));
    assert_eq!(
        words.retained,
        "no book held · 0 runs · 0.0 MiB · projection 0.0 ms"
    );
    for (limit, why) in [
        (HeldLimit::Start, "all since capture began"),
        (HeldLimit::Retention, "limit: retention min"),
        (HeldLimit::Memory, "limit: memory for one book"),
    ] {
        let span_ms = 95 * 60_000 + 59_999;
        published.health.book_held = Some(BookHeld { span_ms, limit });
        let retained = BookHealthWords::of(&published).retained;
        let held = format!("book goes back 95 min ({why}) · 0 runs");
        assert!(retained.starts_with(&held), "{retained}");
    }
    published.ladder = Some(Arc::new(BookLadder {
        best_bid: Some(level(100, 3)),
        best_ask: None,
        bids: vec![level(100, 3)],
        asks: Vec::new(),
    }));
    let words = BookHealthWords::of(&published);
    let now = words.book_now.unwrap();
    assert_eq!(now, "book now: bid 100 × 3 · ask — · spread —");
    assert_eq!(
        words.ladder.unwrap(),
        "ladder holds 1 bids / 0 asks in view"
    );
}

#[test]
fn bubble_health_says_clusters_while_the_layer_is_off() {
    let mut health = BookPublished::initial().health;
    let off = BubbleHealthWords::of(&health, false);
    assert!(
        off.projected
            .contains("clusters (bubble layer off) projected")
    );
    assert_eq!((off.floored, off.folded), (None, None));
    health.floored_quantity = Decimal::new(25, 1);
    health.folded_aggressions = 4;
    let on = BubbleHealthWords::of(&health, true);
    assert!(on.projected.starts_with("0 bubbles projected"));
    assert_eq!(
        on.floored.unwrap(),
        "2.5 contracts below your display floor are not drawn"
    );
    assert_eq!(
        on.folded.unwrap(),
        "4 marks merged into a neighbour to fit the frame"
    );
}
