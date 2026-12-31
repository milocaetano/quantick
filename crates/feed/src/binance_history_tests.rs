//! The production Binance host over local sockets: what the 48 h perpetual
//! retention boundary, a failed *History* fetch and a live execution too old
//! to admit tell the chart.
//!
//! None of them is the feed going offline, so none may raise
//! [`FeedNotice::Attention`]: the app draws every Attention as an offline
//! card with a Reconnect button and stands stall detection down while it is
//! up. The boundary withdraws paging instead, so the run ends `Exhausted`; a
//! failed fetch is logged and answered with an empty page; a too-old
//! execution is logged and left off the tape, its backwards id counted as a
//! continuity anomaly.

use quantick_sources::config::{provider_manifest, starting_capabilities};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::SinkExt as _;
use quantick_engine::Trade;
use quantick_feed_binance::{BinanceHttp, BinanceMarket, depth::DepthEvent};
use quantick_sources::history_reach::{
    Campaign, CampaignEnd, CampaignStart, CampaignStep, HistoryReach, ReachBounds, TapeFacts,
};
use quantick_sources::reconnect::Backoff;
use quantick_sources::seams::ResumeSeam;
use quantick_sources::trade_admission::RECONNECT_ID_WINDOW;
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    net::{TcpListener, TcpStream},
    sync::{mpsc, oneshot, watch},
    task::JoinHandle,
    time::timeout,
};
use tokio_tungstenite::tungstenite::Message;
use tracing_subscriber::fmt::MakeWriter;

use crate::FeedCommand;
use quantick_sources::config::FeedCapabilities;
use quantick_sources::feed_event::{FeedConnectionState, FeedEvent, FeedIntegrity, FeedNotice};
use quantick_sources::stall::{SILENT_BUDGET_MS, StallInput, assess};

const WAIT: Duration = Duration::from_secs(10);

/// What the USD-M venue answers for an aggregate id older than it retains.
const HISTORY_EXPIRED: &str = r#"{"code":-4166,"msg":"Historical data is not available"}"#;
const RATE_LIMITED: &str = r#"{"code":-1003,"msg":"Too many requests"}"#;

fn response(status: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// The newest page: aggregate ids 1000..2000, one print each.
fn opening_page() -> String {
    page_of(1_000..2_000)
}

fn page_of(ids: std::ops::Range<u64>) -> String {
    let rows: Vec<_> = ids
        .map(|id| {
            format!(
                r#"{{"a":{id},"p":"81200.10","q":"0.001","f":1,"l":1,"T":{},"m":false}}"#,
                id * 1_000
            )
        })
        .collect();
    response("200 OK", &format!("[{}]", rows.join(",")))
}

async fn read_request(socket: &mut TcpStream) -> String {
    let mut request = Vec::new();
    let mut buffer = [0; 4096];
    while !request.windows(4).any(|part| part == b"\r\n\r\n") {
        let count = socket.read(&mut buffer).await.unwrap_or(0);
        if count == 0 {
            break;
        }
        request.extend_from_slice(&buffer[..count]);
    }
    String::from_utf8_lossy(&request).into_owned()
}

/// A REST venue answering each aggTrades request from its `fromId`.
async fn venue(serve: impl Fn(Option<u64>) -> String + Send + 'static) -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let request = read_request(&mut socket).await;
            let from = request.split("fromId=").nth(1).map(|rest| {
                let digits = rest.split(|c: char| !c.is_ascii_digit()).next();
                digits.unwrap().parse().unwrap()
            });
            let _ = socket.write_all(serve(from).as_bytes()).await;
        }
    });
    (url, server)
}

/// The opening page without a `fromId`, `older` with one.
async fn rest_venue(older: String) -> (String, JoinHandle<()>) {
    venue(move |from| from.map_or_else(opening_page, |_| older.clone())).await
}

/// A venue holding ids up to `last`, whose newest page ends at 1999: what
/// traded after it is served by id only. `None` refuses every page by id.
async fn paged_venue(last: Option<u64>) -> (String, JoinHandle<()>) {
    venue(move |from| match (from, last) {
        (None, _) => opening_page(),
        (Some(from), Some(last)) => page_of(from..(from + 1_000).min(last + 1)),
        (Some(_), None) => response("500 Internal Server Error", ""),
    })
    .await
}

/// A trade socket that never prints: its first connection closes when
/// `drop_first` fires, every later one stays open.
async fn quiet_socket(drop_first: oneshot::Receiver<()>) -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut first = tokio_tungstenite::accept_async(socket).await.unwrap();
        let _ = drop_first.await;
        let _ = first.close(None).await;
        drop(first);
        let mut held = Vec::new();
        while let Ok((socket, _)) = listener.accept().await {
            if let Ok(socket) = tokio_tungstenite::accept_async(socket).await {
                held.push(socket);
            }
        }
    });
    (url, server)
}

/// One live aggTrade frame for aggregate `id`, stamped like the opening page.
fn live_print(id: u64) -> String {
    format!(
        r#"{{"e":"aggTrade","s":"BTCUSDT","a":{id},"p":"81200.10","q":"0.001","f":1,"l":1,"T":{id}000,"m":false}}"#
    )
}

/// A trade socket that prints `ids` once `go` fires, then holds its one
/// connection open.
async fn printing_socket(go: oneshot::Receiver<()>, ids: Vec<u64>) -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(socket).await.unwrap();
        let _ = go.await;
        for id in ids {
            socket.send(Message::Text(live_print(id))).await.unwrap();
        }
        std::future::pending::<()>().await;
    });
    (url, server)
}

fn ids(trades: &[Trade]) -> Vec<u64> {
    trades.iter().map(|trade| trade.agg_id).collect()
}

/// The production host, its channels as the tab holds them.
struct Host {
    events: mpsc::Receiver<FeedEvent>,
    notices: mpsc::Receiver<FeedNotice>,
    commands: mpsc::Sender<FeedCommand>,
    capabilities: watch::Receiver<FeedCapabilities>,
    provider: &'static str,
    /// Every notice read so far, in order.
    heard: Vec<FeedNotice>,
    _book: mpsc::Receiver<DepthEvent>,
    task: JoinHandle<()>,
}

impl Host {
    fn start(market: BinanceMarket, rest_url: String, url: String) -> Self {
        let (tx, events) = mpsc::channel(64);
        let (book_tx, book) = mpsc::channel(8);
        let (notice_tx, notices) = mpsc::channel(32);
        let (commands, cmd_rx) = mpsc::channel(8);
        let provider = match market {
            BinanceMarket::Spot => "binance",
            BinanceMarket::UsdM => "binance-futures",
        };
        let (caps_tx, capabilities) = watch::channel(starting_capabilities(provider));
        let task = tokio::spawn(super::binance::feed_task(
            market.display_symbol("BTCUSDT"),
            tx,
            book_tx,
            notice_tx,
            caps_tx,
            cmd_rx,
            super::binance::BinanceSource {
                http: BinanceHttp::with_market_base(market, rest_url),
                url,
                backoff: Backoff::new(Duration::from_millis(1), Duration::from_millis(1), 7),
                idle_timeout: Duration::from_secs(30),
            },
        ));
        Self {
            events,
            notices,
            commands,
            capabilities,
            provider,
            heard: Vec::new(),
            _book: book,
            task,
        }
    }

    async fn backfill(&mut self) -> Vec<Trade> {
        match timeout(WAIT, self.events.recv()).await.unwrap() {
            Some(FeedEvent::Backfilled(trades)) => trades,
            _ => panic!("the opening backfill comes first"),
        }
    }

    /// Read notices until `count` more `Connected` have arrived.
    async fn connected(&mut self, count: usize) {
        let mut seen = 0;
        while seen < count {
            let notice = timeout(WAIT, self.notices.recv()).await.unwrap().unwrap();
            seen += usize::from(notice == FeedNotice::Connected);
            self.heard.push(notice);
        }
    }

    /// Press *load older* once and return the page it answered with.
    async fn load_older(&mut self) -> Vec<Trade> {
        self.commands
            .send(FeedCommand::LoadOlder { count: 1_000 })
            .await
            .unwrap();
        loop {
            match timeout(WAIT, self.events.recv()).await.unwrap() {
                Some(FeedEvent::HistoryPrepended(page)) => {
                    // Whatever the host said before answering is in the
                    // channel by now.
                    while let Ok(notice) = self.notices.try_recv() {
                        self.heard.push(notice);
                    }
                    return page;
                }
                Some(FeedEvent::Continuity(_)) => {}
                // The venue's own reads land whenever they answer.
                Some(FeedEvent::PriceDecimals(_) | FeedEvent::DayReference(_)) => {}
                _ => panic!("a load older is answered by a page"),
            }
        }
    }

    /// Read the live tape until print `last` lands: the ids recovered as
    /// history before it, the ids put on it, in order, and the anomalies
    /// reported beside them.
    async fn live_until(&mut self, last: u64) -> (Vec<u64>, Vec<u64>, FeedIntegrity) {
        let (mut history, mut tape) = (Vec::new(), Vec::new());
        let mut integrity = FeedIntegrity::default();
        while tape.last() != Some(&last) {
            match timeout(WAIT, self.events.recv()).await.unwrap() {
                Some(FeedEvent::Refilled(trades)) => {
                    assert!(tape.is_empty(), "history comes before the live tape");
                    history.extend(ids(&trades));
                }
                Some(FeedEvent::Live(trade)) => tape.push(trade.agg_id),
                Some(FeedEvent::Continuity(event)) => integrity.observe(event),
                // The venue's own reads land whenever they answer.
                Some(FeedEvent::PriceDecimals(_) | FeedEvent::DayReference(_)) => {}
                _ => panic!("the live tape carries prints and their anomalies"),
            }
        }
        // Whatever the host said about the earlier prints is in the channel
        // by now.
        while let Ok(notice) = self.notices.try_recv() {
            self.heard.push(notice);
        }
        (history, tape, integrity)
    }

    fn can_page(&self) -> bool {
        self.capabilities.borrow().history_paging
    }

    /// None of these is the feed going offline.
    fn assert_no_attention(&self) {
        assert!(
            self.heard
                .iter()
                .all(|notice| !matches!(notice, FeedNotice::Attention { .. })),
            "nothing here is the feed going offline: {:?}",
            self.heard
        );
    }

    /// The chart's own stall judgement still runs over the notice that
    /// stands: a connected tape silent past its budget is reported.
    fn assert_stall_detection_armed(&self) {
        let standing = self.heard.last().expect("the host reported its link");
        let input = StallInput {
            notice: standing,
            connection_since_ms: 0,
            connection: FeedConnectionState::Connected,
            tape_age_ms: Some(SILENT_BUDGET_MS),
            attached_ms: 0,
            recovery_hint: &provider_manifest(self.provider).recovery_hint,
            provider_name: "Binance",
            replaying: false,
        };
        assert!(
            assess(&input, SILENT_BUDGET_MS).is_some(),
            "stall detection stays armed under {standing:?}"
        );
    }

    async fn stop(self) {
        drop(self.commands);
        timeout(WAIT, self.task).await.unwrap().unwrap();
    }
}

/// A run toward a day behind the opening page, as the History press starts it.
fn history_run(held: &[Trade]) -> Campaign {
    match Campaign::start(
        held,
        &TapeFacts::default(),
        HistoryReach::Hours(24),
        ReachBounds::default(),
        1_000,
    ) {
        CampaignStart::Run(campaign) => campaign,
        other => panic!("a day behind the opening page is not held yet: {other:?}"),
    }
}

#[tokio::test]
async fn the_retention_boundary_withdraws_paging_and_ends_history_exhausted() {
    // The opening's nine pages reach 12000; nothing older is retained.
    let (rest_url, rest) = venue(|from| match from {
        None => page_of(20_000..21_000),
        Some(from) if from >= 12_000 => page_of(from..from + 1_000),
        Some(_) => response("400 Bad Request", HISTORY_EXPIRED),
    })
    .await;
    let (drop_first, first_dropped) = oneshot::channel();
    let (url, socket) = quiet_socket(first_dropped).await;
    let mut host = Host::start(BinanceMarket::UsdM, rest_url, url);
    let held = host.backfill().await;
    host.connected(1).await;
    assert!(
        host.can_page(),
        "the opening page did not reach the boundary"
    );

    let page = host.load_older().await;
    assert!(page.is_empty(), "nothing older is retained");
    assert!(
        !host.can_page(),
        "the boundary withdraws paging before the page is judged"
    );
    let mut run = history_run(&held);
    assert_eq!(
        run.advance(&page, host.can_page()),
        CampaignStep::Stop(CampaignEnd::Exhausted),
        "the run ends on the venue having nothing older"
    );

    // A reconnect re-announces the link and nothing else.
    drop_first.send(()).unwrap();
    host.connected(1).await;
    host.assert_no_attention();
    host.assert_stall_detection_armed();
    assert!(!host.can_page(), "a reconnect does not re-offer paging");
    host.stop().await;
    socket.abort();
    rest.abort();
}

/// A `MakeWriter` appending every log line to a shared buffer.
#[derive(Clone)]
struct SharedLog(Arc<Mutex<Vec<u8>>>);

impl SharedLog {
    /// Capture this thread's warnings and errors until the guard drops. The
    /// host runs on the test's single-threaded runtime, so the scoped
    /// subscriber sees its lines.
    fn capture() -> (Self, tracing::subscriber::DefaultGuard) {
        let log = Self(Arc::new(Mutex::new(Vec::new())));
        let subscriber = tracing_subscriber::fmt()
            .with_writer(log.clone())
            .with_max_level(tracing::Level::WARN)
            .with_ansi(false)
            .finish();
        let guard = tracing::subscriber::set_default(subscriber);
        (log, guard)
    }

    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

impl std::io::Write for SharedLog {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for SharedLog {
    type Writer = SharedLog;
    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

#[tokio::test]
async fn a_failed_history_fetch_is_logged_and_answered_with_an_empty_page() {
    let (log, _logging) = SharedLog::capture();
    let (rest_url, rest) = rest_venue(response("429 Too Many Requests", RATE_LIMITED)).await;
    let (_drop_first, first_dropped) = oneshot::channel();
    let (url, socket) = quiet_socket(first_dropped).await;
    let mut host = Host::start(BinanceMarket::Spot, rest_url, url);
    let held = host.backfill().await;
    host.connected(1).await;

    let page = host.load_older().await;
    assert!(page.is_empty(), "a refused fetch brings nothing");
    assert!(
        host.can_page(),
        "a refused fetch is no boundary: press again"
    );
    let mut run = history_run(&held);
    assert_eq!(
        run.advance(&page, host.can_page()),
        CampaignStep::Ask,
        "the run is judged on an empty page and may ask again"
    );
    host.assert_no_attention();
    host.assert_stall_detection_armed();
    let log = log.text();
    assert!(
        log.contains("load older failed"),
        "the failure is logged: {log}"
    );
    assert!(
        log.contains("rate limited"),
        "with the venue's answer: {log}"
    );
    host.stop().await;
    socket.abort();
    rest.abort();
}

/// A short silence the venue asks for delays the older page and does not empty
/// it: a history run gives up after a few empty ones.
#[tokio::test]
async fn load_older_waits_out_a_short_silence() {
    // The opening's own older page is refused, which starts the silence.
    let refusals = std::sync::atomic::AtomicU32::new(1);
    let (rest_url, rest) = venue(move |from| match from {
        None => opening_page(),
        Some(_) if refusals.swap(0, std::sync::atomic::Ordering::Relaxed) == 1 => {
            response("429 Too Many Requests", RATE_LIMITED)
        }
        Some(from) => page_of(from..from + 1_000),
    })
    .await;
    let (_drop_first, first_dropped) = oneshot::channel();
    let (url, socket) = quiet_socket(first_dropped).await;
    let mut host = Host::start(BinanceMarket::Spot, rest_url, url);
    assert_eq!(host.backfill().await.len(), 1_000);

    let page = host.load_older().await;
    assert_eq!(ids(&page), (0..1_000).collect::<Vec<_>>());
    host.stop().await;
    socket.abort();
    rest.abort();
}

/// An execution a whole admission window behind the newest the session holds
/// cannot be checked against what the chart already counted, so it stays off
/// the tape. The transport is up and the tape keeps moving: the chart is fed.
#[tokio::test]
async fn a_too_old_execution_is_logged_and_left_off_the_tape_without_an_offline_card() {
    let (log, _logging) = SharedLog::capture();
    // Nothing here pages back.
    let (rest_url, rest) = rest_venue(response("429 Too Many Requests", RATE_LIMITED)).await;
    // Older than the opening page and never seen, a window behind the newest.
    let too_old: u64 = 999;
    let newest = too_old + RECONNECT_ID_WINDOW as u64 + 1;
    let (go, printing) = oneshot::channel();
    let (url, socket) = printing_socket(printing, vec![newest, too_old, newest + 1]).await;
    let mut host = Host::start(BinanceMarket::UsdM, rest_url, url);
    host.backfill().await;
    host.connected(1).await;

    go.send(()).unwrap();
    let (_, tape, integrity) = host.live_until(newest + 1).await;
    assert_eq!(
        tape,
        [newest, newest + 1],
        "the too-old execution is left out"
    );
    assert_eq!(
        integrity.non_monotonic, 1,
        "its backwards id is labelled, not dropped in silence"
    );
    host.assert_no_attention();
    host.assert_stall_detection_armed();
    let log = log.text();
    assert!(
        log.contains("BINANCE_TRADE_OUTSIDE_ADMISSION_WINDOW"),
        "the exclusion is logged under its event code: {log}"
    );
    assert!(
        log.contains(&format!("agg_id={too_old}")),
        "naming the execution left out: {log}"
    );
    host.stop().await;
    socket.abort();
    rest.abort();
}

/// What traded between the opening page and the first live print is read by id
/// and handed over as history, so the chart opens with no gap. A venue that
/// does not return it leaves the gap marked, never silent. A print the socket
/// heard from before the page's end stays off the tape, held or not: *load
/// older* reads it in its place.
#[tokio::test]
async fn the_hole_before_the_first_live_print_is_filled_or_marked() {
    for (case, last, opening, filled, missing) in [
        ("recovered", Some(2_006), 0..2_000, 2_000..2_005, 0),
        ("part recovered", Some(2_002), 0..2_000, 2_000..2_003, 2),
        ("refused", None, 1_000..2_000, 0..0, 5),
    ] {
        let (rest_url, rest) = paged_venue(last).await;
        let (go, gone) = oneshot::channel();
        let (url, socket) = printing_socket(gone, vec![998, 1_999, 2_005, 2_006]).await;
        let mut host = Host::start(BinanceMarket::Spot, rest_url, url);
        let held = host.backfill().await;
        assert_eq!(ids(&held), opening.collect::<Vec<_>>(), "{case}");
        go.send(()).unwrap();
        let (history, tape, integrity) = host.live_until(2_006).await;
        assert_eq!(history, filled.collect::<Vec<_>>(), "{case}");
        assert_eq!(tape, [2_005, 2_006], "{case}");
        assert_eq!(integrity.missing_messages, missing, "{case}");
        assert_eq!(integrity.non_monotonic, 0, "{case}: 998 is no anomaly");
        host.stop().await;
        socket.abort();
        rest.abort();
    }
}

/// A chart kept across a reconnect whose opening is refused goes on from its
/// own newest print: what traded meanwhile is read by id or marked as a gap,
/// and a market that did not trade shows none.
#[tokio::test]
async fn a_kept_chart_without_an_opening_fills_or_marks_what_it_missed() {
    for (case, serves_ids, prints, filled, live, missing) in [
        ("recovered", true, [1_999, 2_005], 2_000..2_005, 2_005, 0),
        ("refused", false, [1_999, 2_005], 0..0, 2_005, 5),
        ("nothing traded", false, [1_999, 2_000], 0..0, 2_000, 0),
    ] {
        let (rest_url, rest) = venue(move |from| match from {
            Some(from) if serves_ids => page_of(from..from + 1_000),
            _ => response("500 Internal Server Error", ""),
        })
        .await;
        let (go, gone) = oneshot::channel();
        let (url, socket) = printing_socket(gone, prints.to_vec()).await;
        let mut host = Host::start(BinanceMarket::Spot, rest_url, url);
        let seam = kept_chart(1_000, 1_999);
        host.commands
            .send(FeedCommand::ResumeAfter(seam))
            .await
            .unwrap();
        assert!(host.backfill().await.is_empty(), "{case}");
        go.send(()).unwrap();
        let (history, tape, integrity) = host.live_until(live).await;
        assert_eq!(history, filled.collect::<Vec<_>>(), "{case}");
        assert_eq!(tape, [live], "{case}: 1999 is on the chart already");
        assert_eq!(integrity.missing_messages, missing, "{case}");
        host.stop().await;
        socket.abort();
        rest.abort();
    }
}

/// The seam of a chart holding ids `oldest` to `newest`.
fn kept_chart(oldest: u64, newest: u64) -> ResumeSeam {
    ResumeSeam {
        last_ms: newest as i64 * 1_000,
        held_at_last: 1,
        last_id: Some(newest),
        oldest_ms: oldest as i64 * 1_000,
        oldest_id: Some(oldest),
    }
}

/// A reconnect reads an opening that reaches further back than the chart it
/// serves, and the chart drops that part. The next page ends where the chart
/// starts, not where the opening did, even when the opening met the retention
/// boundary: starting below the chart would skip trades with no mark.
#[tokio::test]
async fn a_kept_chart_pages_older_from_its_own_oldest_print() {
    for (case, retained_from) in [("all retained", 0), ("boundary in the opening", 15_000)] {
        let (rest_url, rest) = venue(move |from| match from {
            None => page_of(20_000..21_000),
            Some(from) if from >= retained_from => page_of(from..from + 1_000),
            Some(_) => response("400 Bad Request", HISTORY_EXPIRED),
        })
        .await;
        let (_drop_first, first_dropped) = oneshot::channel();
        let (url, socket) = quiet_socket(first_dropped).await;
        let mut host = Host::start(BinanceMarket::UsdM, rest_url, url);
        let opening = host.backfill().await;
        let chart_starts: u64 = 20_000;
        assert!(opening[0].agg_id < chart_starts, "{case}");
        let seam = kept_chart(chart_starts, 20_500);
        host.commands
            .send(FeedCommand::ResumeAfter(seam))
            .await
            .unwrap();

        let page = host.load_older().await;
        assert_eq!(page.first().map(|t| t.agg_id), Some(19_000), "{case}");
        assert_eq!(page.last().map(|t| t.agg_id), Some(19_999), "{case}");
        assert!(host.can_page(), "{case}: older trades are retained");
        host.stop().await;
        socket.abort();
        rest.abort();
    }
}
