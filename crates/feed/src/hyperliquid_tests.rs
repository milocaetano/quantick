use rust_decimal::Decimal;

use super::*;
use quantick_sources::feed_event::FeedGap;

fn trade(id: u64) -> Trade {
    Trade {
        agg_id: id,
        timestamp_ms: i64::try_from(id).expect("test id fits in i64"),
        price: Decimal::ONE,
        quantity: Decimal::ONE,
        side: quantick_engine::Side::Buy,
    }
}

#[test]
fn first_websocket_batch_is_recovery_then_batches_stay_live() {
    let mut recovery_pending = true;
    let first = classify_trade_batch(vec![trade(1), trade(2)], &mut recovery_pending);
    assert!(matches!(first, FeedEvent::Backfilled(trades) if trades.len() == 2));
    assert!(!recovery_pending);

    let second = classify_trade_batch(vec![trade(3)], &mut recovery_pending);
    assert!(matches!(second, FeedEvent::LiveBatch(trades) if trades.len() == 1));
}

#[test]
fn batch_after_recovery_timeout_is_live() {
    let mut recovery_pending = false;
    let event = classify_trade_batch(vec![trade(1)], &mut recovery_pending);
    assert!(matches!(event, FeedEvent::LiveBatch(trades) if trades.len() == 1));
}

/// A connected feed with a book and a candle fetch running, its events and its
/// notices.
fn running_feed() -> (
    HyperliquidLoop,
    mpsc::Receiver<FeedEvent>,
    mpsc::Receiver<FeedNotice>,
) {
    let (tx, rx) = mpsc::channel(4);
    let (book_tx, _book_rx) = mpsc::channel(4);
    let (notice_tx, notices) = mpsc::channel(4);
    let (ohlcv_tx, _ohlcv_rx) = mpsc::channel(1);
    let feed = HyperliquidLoop {
        symbol: "BTC".to_owned(),
        tx,
        book_tx,
        notice_tx,
        book_capture: Some(BookCaptureTask {
            initial_generation: 1,
            handle: tokio::spawn(std::future::pending()),
        }),
        ohlcv_tx,
        ohlcv_task: Some(tokio::spawn(std::future::pending())),
        ever_connected: true,
        recovery_pending: false,
        resumed: false,
    };
    (feed, rx, notices)
}

/// Trades that may be missing are told ahead of the next prints, with no
/// count.
#[tokio::test]
async fn a_possible_loss_goes_out_before_the_trades_after_it() {
    let (mut feed, mut rx, _notices) = running_feed();
    let batch = MappedBatch {
        trades: vec![trade(9)],
        losses: vec![FeedGap {
            from_ms: 1,
            to_ms: 9,
        }],
        ..MappedBatch::default()
    };
    assert!(feed.on_batch(batch).await.is_continue());
    let lost = FeedContinuity {
        gap: Some(FeedGap {
            from_ms: 1,
            to_ms: 9,
        }),
        missing_messages: None,
        non_monotonic: false,
    };
    assert!(matches!(rx.try_recv(), Ok(FeedEvent::Continuity(event)) if event == lost));
    assert!(matches!(rx.try_recv(), Ok(FeedEvent::LiveBatch(prints)) if prints.len() == 1));
}

/// However late the venue's first batch lands, a kept chart is handed it as the
/// opening: the overlap is dropped there and the gap marked.
#[tokio::test]
async fn a_kept_chart_waits_for_the_recovery_batch_past_the_timeout() {
    let (mut feed, mut rx, _notices) = running_feed();
    feed.recovery_pending = true;
    assert!(feed.may_give_recovery_up(), "a new chart opens empty");
    let seam = quantick_sources::seams::ResumeSeam {
        last_ms: 5,
        held_at_last: 1,
        last_id: Some(5),
        oldest_ms: 1,
        oldest_id: Some(1),
    };
    let resume = FeedCommand::ResumeAfter(seam);
    assert!(feed.on_command(Some(resume)).await.is_continue());
    assert!(!feed.may_give_recovery_up());
    let batch = MappedBatch {
        trades: vec![trade(9)],
        ..MappedBatch::default()
    };
    assert!(feed.on_batch(batch).await.is_continue());
    assert!(matches!(rx.try_recv(), Ok(FeedEvent::Backfilled(prints)) if prints.len() == 1));
}

/// A book restart replaces the book's own task. The trade stream, its link and
/// a running candle fetch are not touched.
#[tokio::test]
async fn a_book_restart_leaves_the_trades_the_link_and_the_candles_alone() {
    let (mut feed, mut rx, mut notices) = running_feed();
    let restart = FeedCommand::RestartBookCapture {
        initial_generation: 2,
    };
    assert!(feed.on_command(Some(restart)).await.is_continue());
    let book = feed.book_capture.take().expect("a new book task");
    // Before its first poll: a test dials no venue.
    book.handle.abort();
    assert_eq!(book.initial_generation, 2);
    assert!(notices.try_recv().is_err(), "the link did not drop");
    assert!(rx.try_recv().is_err(), "no refill and no gap");
    let candles = feed.ohlcv_task.take().expect("the candle fetch");
    assert!(!candles.is_finished());
    candles.abort();
    let batch = MappedBatch {
        trades: vec![trade(1)],
        ..MappedBatch::default()
    };
    assert!(feed.on_batch(batch).await.is_continue());
    assert!(matches!(rx.try_recv(), Ok(FeedEvent::LiveBatch(prints)) if prints.len() == 1));
}

/// A second candle request is refused without the reply channel, which only the
/// feed's own loop empties, and the running fetch keeps its slot.
#[tokio::test]
async fn a_refused_candle_request_neither_blocks_the_feed_nor_frees_the_slot() {
    let (mut feed, mut rx, _notices) = running_feed();
    let (ohlcv_tx, _full) = mpsc::channel(1);
    let waiting = quantick_sources::ohlcv::OhlcvSlice::More;
    ohlcv_tx.try_send((60_000, Vec::new(), waiting)).unwrap();
    feed.ohlcv_tx = ohlcv_tx;
    for _ in 0..2 {
        let request = FeedCommand::FetchOhlcv {
            interval_ms: 60_000,
            span_ms: 60_000,
            slice_ms: None,
            before_ms: None,
        };
        let answered = feed.on_command(Some(request));
        let flow = tokio::time::timeout(std::time::Duration::from_secs(5), answered).await;
        assert!(flow.expect("the feed went on").is_continue());
        let refused = quantick_sources::ohlcv::OhlcvSlice::Refused;
        assert!(
            matches!(rx.try_recv(), Ok(FeedEvent::OhlcvHistory { slice, .. }) if slice == refused)
        );
        assert!(feed.ohlcv_task.is_some());
    }
}

/// The built-in feed beside `plugins/hyperliquid`. Goes when the built-in one
/// does.
#[path = "hyperliquid_parity_tests.rs"]
mod parity;
