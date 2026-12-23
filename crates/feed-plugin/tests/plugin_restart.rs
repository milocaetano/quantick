//! A plugin that ends, or falls quiet, and is started again: a fake plugin
//! over loopback, never a real one.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use quantick_feed_plugin::{
    HostToPluginMsg, Launch, PLUGIN_PROTOCOL_VERSION_V1, PluginBookLevelWire,
    PluginCapabilitiesWire, PluginDataMode, PluginError, PluginNotice, PluginNoticeLevel,
    PluginSessionHub, PluginSubscription, PluginToHostMsg, PluginTradeSide, PluginTradeWire,
    RestartPolicy, SubscriberCommand, connect_accepted_stream, generate_secret_hex,
};
use quantick_orderbook::{DepthEvent, DepthStatus};
use quantick_sources::feed_event::FeedEvent;
use rust_decimal::Decimal;
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};

const SYMBOL: &str = "WINZ26";
const LONG: Duration = Duration::from_secs(3_600);

struct Peer(BufReader<TcpStream>);

impl Peer {
    async fn send(&mut self, msg: &PluginToHostMsg) {
        let line = serde_json::to_string(msg).unwrap() + "\n";
        self.0.get_mut().write_all(line.as_bytes()).await.unwrap();
    }

    async fn told(&mut self) -> HostToPluginMsg {
        let mut line = String::new();
        within(self.0.read_line(&mut line)).await.unwrap();
        serde_json::from_str(line.trim()).unwrap()
    }
}

async fn within<T>(what: impl Future<Output = T>) -> T {
    timeout(Duration::from_secs(5), what)
        .await
        .expect("in time")
}

/// The plugin's starts: how many, each one's peer, and how many fail.
struct Starts {
    count: Arc<AtomicUsize>,
    failing: Arc<AtomicUsize>,
    /// Each start takes a second.
    slow: Arc<AtomicBool>,
    peers: mpsc::UnboundedReceiver<Peer>,
}

impl Starts {
    fn count(&self) -> usize {
        self.count.load(Ordering::SeqCst)
    }

    async fn peer(&mut self) -> Peer {
        within(self.peers.recv()).await.expect("a started plugin")
    }
}

fn starts() -> (Launch, Starts) {
    let (count, failing) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let slow = Arc::new(AtomicBool::new(false));
    let slowed = Arc::clone(&slow);
    let (peers_tx, peers) = mpsc::unbounded_channel();
    let (counted, fails) = (Arc::clone(&count), Arc::clone(&failing));
    let launch: Launch = Box::new(move || {
        counted.fetch_add(1, Ordering::SeqCst);
        let fail = fails.load(Ordering::SeqCst) > 0;
        if fail {
            fails.fetch_sub(1, Ordering::SeqCst);
        }
        let peers_tx = peers_tx.clone();
        let wait = Duration::from_secs(u64::from(slowed.load(Ordering::SeqCst)));
        Box::pin(async move {
            sleep(wait).await;
            let plugin_id = "fake".to_owned();
            if fail {
                let status = "exit code: 1".to_owned();
                return Err(PluginError::ExitedBeforeConnect { plugin_id, status });
            }
            let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
            let secret = generate_secret_hex()?;
            let stream = TcpStream::connect(listener.local_addr().unwrap());
            let mut peer = Peer(BufReader::new(stream.await.unwrap()));
            peer.send(&PluginToHostMsg::Hello {
                protocol: PLUGIN_PROTOCOL_VERSION_V1,
                plugin_id: plugin_id.clone(),
                version: "0".to_owned(),
                secret: secret.clone(),
                data_mode: PluginDataMode::Realtime,
                capabilities: PluginCapabilitiesWire::default(),
            })
            .await;
            let (stream, _) = listener.accept().await.unwrap();
            let (hello, transport) =
                connect_accepted_stream(stream, &plugin_id, &secret, LONG).await?;
            peers_tx.send(peer).ok();
            Ok((hello, transport, None))
        })
    });
    let starts = Starts {
        count,
        failing,
        slow,
        peers,
    };
    (launch, starts)
}

fn policy(tries: usize, wait: Duration, quiet: Duration) -> RestartPolicy {
    RestartPolicy {
        waits: vec![wait; tries],
        settled: LONG,
        quiet,
        hold: Duration::ZERO,
    }
}

/// A hub, one tab on it that also wants the book, and the plugin's peer.
async fn opened(policy: RestartPolicy) -> (PluginSessionHub, PluginSubscription, Peer, Starts) {
    let (launch, mut starts) = starts();
    let hub = PluginSessionHub::launched(launch, policy).await.unwrap();
    let tab = hub.subscribe(SYMBOL, Some(100)).unwrap();
    let capture = SubscriberCommand::SetBookCapture {
        enabled: true,
        initial_generation: 7,
    };
    tab.commands.send(capture).await.unwrap();
    let mut peer = starts.peer().await;
    assert_asked_for_all(&mut peer).await;
    (hub, tab, peer, starts)
}

async fn assert_asked_for_all(peer: &mut Peer) {
    let tape = HostToPluginMsg::SubscribeTape {
        symbol: SYMBOL.to_owned(),
        backfill_count: Some(100),
    };
    assert_eq!(peer.told().await, tape);
    let book = HostToPluginMsg::SubscribeBook {
        symbol: SYMBOL.to_owned(),
        depth: None,
    };
    assert_eq!(peer.told().await, book);
}

fn prints(times_ms: &[i64]) -> Vec<PluginTradeWire> {
    let print = |&timestamp_ms: &i64| PluginTradeWire {
        timestamp_ms,
        price: Decimal::from(100),
        quantity: Decimal::ONE,
        side: PluginTradeSide::Buy,
        trade_id: None,
        deal_count: None,
    };
    times_ms.iter().map(print).collect()
}

fn backfill(times_ms: &[i64]) -> PluginToHostMsg {
    PluginToHostMsg::TapeBackfill {
        symbol: SYMBOL.to_owned(),
        trades: prints(times_ms),
        complete: true,
    }
}

fn snapshot(timestamp_ms: i64) -> PluginToHostMsg {
    let level = |price: i64| PluginBookLevelWire {
        price: Decimal::from(price),
        quantity: Decimal::ONE,
    };
    PluginToHostMsg::BookSnapshot {
        symbol: SYMBOL.to_owned(),
        timestamp_ms,
        sequence: None,
        bids: vec![level(99)],
        asks: vec![level(101)],
    }
}

fn refused_login() -> PluginToHostMsg {
    attention(None, "the login was refused")
}

fn attention(symbol: Option<&str>, headline: &str) -> PluginToHostMsg {
    PluginToHostMsg::Notice {
        level: PluginNoticeLevel::Attention,
        symbol: symbol.map(str::to_owned),
        headline: Some(headline.to_owned()),
        next_step: Some("Check the user and password.".to_owned()),
        unlisted: None,
    }
}

/// What the tab's tape says next, as words.
async fn tape(tab: &mut PluginSubscription) -> String {
    let times = |trades: &[quantick_engine::Trade]| -> Vec<i64> {
        trades.iter().map(|trade| trade.timestamp_ms).collect()
    };
    match within(tab.events.recv()).await.expect("an open tape") {
        FeedEvent::Backfilled(trades) => format!("backfilled {:?}", times(&trades)),
        FeedEvent::Refilled(trades) => format!("refilled {:?}", times(&trades)),
        FeedEvent::Live(trade) => format!("live {}", trade.timestamp_ms),
        FeedEvent::Continuity(event) => {
            let gap = event.gap.expect("a bounded gap");
            format!("gap {}..{}", gap.from_ms, gap.to_ms)
        }
        other => panic!("unexpected {other:?}"),
    }
}

async fn press(tab: &PluginSubscription) {
    let pressed_at = Instant::now();
    let pressed = SubscriberCommand::Restart { pressed_at };
    tab.commands.send(pressed).await.unwrap();
}

/// The next image of the tab's book and the generation it opens.
async fn book_image(tab: &mut PluginSubscription) -> u64 {
    loop {
        let event = within(tab.book_events.recv()).await.expect("an open book");
        if let DepthEvent::Snapshot { generation, .. } = event {
            return generation;
        }
    }
}

async fn book_dropped(tab: &mut PluginSubscription) {
    loop {
        let event = within(tab.book_events.recv()).await.expect("an open book");
        let DepthEvent::Status { status, .. } = event else {
            continue;
        };
        if matches!(status, DepthStatus::Disconnected { .. }) {
            return;
        }
    }
}

/// The plugin delivers live market data, then ends.
async fn deliver_and_die(mut peer: Peer, tab: &mut PluginSubscription) {
    peer.send(&snapshot(1_000)).await;
    drop(peer);
    book_dropped(tab).await;
}

async fn asks_the_trader(tab: &mut PluginSubscription) -> String {
    loop {
        let notice = within(tab.notices.recv()).await.expect("open notices");
        if let PluginNotice::Attention {
            headline,
            next_step,
            ..
        } = notice
            && next_step.contains("Reconnect")
        {
            return format!("{headline} / {next_step}");
        }
    }
}

#[tokio::test]
async fn a_plugin_that_ends_is_started_again_and_its_tab_keeps_what_it_holds() {
    let wait = Duration::from_millis(10);
    let (_hub, mut tab, mut peer, mut starts) = opened(policy(5, wait, LONG)).await;
    peer.send(&backfill(&[1_000, 2_000])).await;
    peer.send(&snapshot(2_000)).await;
    assert_eq!(tape(&mut tab).await, "backfilled [1000, 2000]");
    let first = book_image(&mut tab).await;
    drop(peer);

    for said in ["disconnected", "again in"] {
        let notice = within(tab.notices.recv()).await.unwrap();
        let PluginNotice::Reconnecting { headline } = notice else {
            panic!("{notice:?}");
        };
        assert!(headline.contains(said), "{headline}");
    }
    book_dropped(&mut tab).await;

    // The new session reaches back to what the tab holds: no gap, no repeat.
    let mut peer = starts.peer().await;
    assert_asked_for_all(&mut peer).await;
    // Sent twice, it is told once.
    peer.send(&backfill(&[1_000, 2_000, 3_000])).await;
    peer.send(&backfill(&[1_000, 2_000, 3_000])).await;
    peer.send(&snapshot(3_000)).await;
    assert_eq!(tape(&mut tab).await, "refilled [3000]");
    let second = book_image(&mut tab).await;
    assert!(second > first, "a history takes one image a generation");
    drop(peer);

    // This one does not: the stretch between is a gap, told once.
    let mut peer = starts.peer().await;
    assert_asked_for_all(&mut peer).await;
    peer.send(&backfill(&[9_000])).await;
    peer.send(&backfill(&[9_500])).await;
    let trade = prints(&[10_000]).remove(0);
    let symbol = SYMBOL.to_owned();
    peer.send(&PluginToHostMsg::Trade { symbol, trade }).await;
    for said in [
        "gap 3000..9000",
        "refilled [9000]",
        "refilled [9500]",
        "live 10000",
    ] {
        assert_eq!(tape(&mut tab).await, said);
    }
}

#[tokio::test]
async fn the_tries_end_with_a_word_and_reconnect_starts_it() {
    let wait = Duration::from_millis(5);
    let (_hub, mut tab, mut peer, mut starts) = opened(policy(3, wait, LONG)).await;
    for _ in 0..3 {
        deliver_and_die(peer, &mut tab).await;
        peer = starts.peer().await;
        assert_asked_for_all(&mut peer).await;
    }
    deliver_and_die(peer, &mut tab).await;
    let said = asks_the_trader(&mut tab).await;
    assert!(said.contains("not being started again"), "{said}");
    sleep(Duration::from_millis(100)).await;
    assert_eq!(starts.count(), 4, "one start and three tries");

    press(&tab).await;
    assert_asked_for_all(&mut starts.peer().await).await;
    assert_eq!(starts.count(), 5);
}

/// A venue may block an account after refused logins, and the plugin need
/// not say that it was refused.
#[tokio::test]
async fn a_plugin_that_never_delivered_is_not_started_again() {
    let (_hub, mut tab, mut peer, mut starts) = opened(policy(5, Duration::ZERO, LONG)).await;
    // Its own store is not the venue: a backfill proves no login.
    peer.send(&backfill(&[1_000])).await;
    assert_eq!(tape(&mut tab).await, "backfilled [1000]");
    drop(peer);
    let said = asks_the_trader(&mut tab).await;
    assert!(said.contains("may be refusing"), "{said}");
    sleep(Duration::from_millis(100)).await;
    assert_eq!(starts.count(), 1);

    // Nor is one the trader started that fails the same way.
    press(&tab).await;
    drop(starts.peer().await);
    asks_the_trader(&mut tab).await;
    sleep(Duration::from_millis(100)).await;
    assert_eq!(starts.count(), 2);
}

#[tokio::test]
async fn two_tries_in_a_row_without_market_data_are_the_last() {
    // One that connects and one that ends before it does count alike.
    for failing in [0, 1, 2] {
        let (_hub, mut tab, peer, mut starts) = opened(policy(5, Duration::ZERO, LONG)).await;
        starts.failing.store(failing, Ordering::SeqCst);
        deliver_and_die(peer, &mut tab).await;
        for _ in failing..2 {
            drop(starts.peer().await);
        }
        let said = asks_the_trader(&mut tab).await;
        assert!(said.contains("may be refusing"), "{said}");
        sleep(Duration::from_millis(100)).await;
        assert_eq!(starts.count(), 3, "{failing} failing");
    }
}

#[tokio::test]
async fn a_login_said_to_be_refused_waits_for_the_trader() {
    let (_hub, mut tab, mut peer, mut starts) = opened(policy(3, Duration::ZERO, LONG)).await;
    peer.send(&snapshot(1_000)).await;
    peer.send(&refused_login()).await;
    drop(peer);
    let said = asks_the_trader(&mut tab).await;
    assert!(said.contains("the login was refused"), "{said}");
    sleep(Duration::from_millis(100)).await;
    assert_eq!(starts.count(), 1, "never tried again by itself");

    press(&tab).await;
    assert_asked_for_all(&mut starts.peer().await).await;
}

#[tokio::test]
async fn reconnect_starts_a_quiet_plugin_again_and_leaves_a_live_one() {
    for (quiet, restarts) in [(Duration::ZERO, true), (LONG, false)] {
        let (_hub, tab, mut peer, mut starts) = opened(policy(3, LONG, quiet)).await;
        press(&tab).await;
        if restarts {
            assert_eq!(peer.told().await, HostToPluginMsg::Shutdown);
            assert_asked_for_all(&mut starts.peer().await).await;
        } else {
            sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(starts.count(), 1 + usize::from(restarts));
    }
}

/// Every tab hears that the link is down before why it stays so, and one
/// that joins later hears the same.
#[tokio::test]
async fn a_stopped_plugin_reads_as_disconnected_and_a_new_tab_does_not_start_it() {
    let (hub, tab, peer, starts) = opened(policy(5, Duration::ZERO, LONG)).await;
    drop(peer);
    let mut tabs = vec![tab];
    for _ in 0..2 {
        let tab = tabs.last_mut().unwrap();
        let first = within(tab.notices.recv()).await.unwrap();
        assert!(
            matches!(first, PluginNotice::Reconnecting { .. }),
            "{first:?}"
        );
        let then = within(tab.notices.recv()).await.unwrap();
        assert!(matches!(then, PluginNotice::Attention { .. }), "{then:?}");
        tabs.push(hub.subscribe(SYMBOL, Some(100)).unwrap());
    }
    sleep(Duration::from_millis(100)).await;
    assert_eq!(starts.count(), 1);
}

/// A start may be a login the venue counts: presses it already answered do
/// not start the plugin again.
#[tokio::test]
async fn tabs_pressing_together_start_a_failing_plugin_once() {
    let (hub, mut tab, peer, starts) = opened(policy(5, Duration::ZERO, LONG)).await;
    drop(peer);
    asks_the_trader(&mut tab).await;
    starts.failing.store(9, Ordering::SeqCst);
    let pressed_at = Instant::now();
    let pressed = || SubscriberCommand::Restart { pressed_at };
    let others = [(); 2].map(|()| hub.subscribe(SYMBOL, Some(100)).unwrap());
    tab.commands.send(pressed()).await.unwrap();
    asks_the_trader(&mut tab).await;
    for other in &others {
        other.commands.send(pressed()).await.unwrap();
    }
    sleep(Duration::from_millis(100)).await;
    assert_eq!(starts.count(), 2);
}

/// The Cedro plugin stays running after a refused login.
#[tokio::test]
async fn a_running_plugin_that_asks_for_the_trader_starts_again_on_a_press() {
    let (hub, mut tab, mut peer, mut starts) = opened(policy(3, LONG, LONG)).await;
    peer.send(&refused_login()).await;
    let word = within(tab.notices.recv()).await.unwrap();
    let mut late = hub.subscribe(SYMBOL, Some(100)).unwrap();
    assert_eq!(within(late.notices.recv()).await.unwrap(), word);
    assert_eq!(starts.count(), 1);
    press(&late).await;
    assert_eq!(peer.told().await, HostToPluginMsg::Shutdown);
    assert_asked_for_all(&mut starts.peer().await).await;
}

/// Quick presses must not add up to many refused logins: the words beside
/// the button say how long is left, and a press before that starts nothing.
#[tokio::test]
async fn after_a_refused_login_a_press_waits() {
    let hold = Duration::from_secs(4);
    for dies in [false, true] {
        let waiting = RestartPolicy {
            hold,
            ..policy(3, LONG, LONG)
        };
        let (hub, mut tab, mut peer, mut starts) = opened(waiting).await;
        peer.send(&refused_login()).await;
        let _running = (!dies).then_some(peer);
        let mut said = asks_the_trader(&mut tab).await;
        assert!(said.contains("the login was refused"), "{said}");
        for _ in 0..3 {
            press(&tab).await;
        }
        while !said.contains("in 1 s") {
            said = asks_the_trader(&mut tab).await;
        }
        assert_eq!(starts.count(), 1);
        assert!(hub.held_until().is_some());

        sleep(hold).await;
        press(&tab).await;
        assert_asked_for_all(&mut starts.peer().await).await;
        assert_eq!(starts.count(), 2);
    }
}

/// The book the plugin still had to send when its login was refused proves
/// nothing.
#[tokio::test]
async fn data_on_its_way_at_a_refusal_does_not_end_the_wait() {
    let waiting = RestartPolicy {
        hold: LONG,
        ..policy(3, LONG, LONG)
    };
    let (hub, mut tab, mut peer, starts) = opened(waiting).await;
    peer.send(&snapshot(1_000)).await;
    peer.send(&refused_login()).await;
    peer.send(&snapshot(1_010)).await;
    let said = asks_the_trader(&mut tab).await;
    assert!(said.contains("the login was refused"), "{said}");
    drop(tab);
    sleep(Duration::from_millis(100)).await;
    assert!(hub.is_closed() && hub.held_until().is_some());
    assert_eq!(starts.count(), 1);
}

#[tokio::test]
async fn a_refusal_after_a_warning_waits_anew_and_a_repeated_one_does_not() {
    let waiting = RestartPolicy {
        hold: LONG,
        ..policy(3, LONG, LONG)
    };
    let (hub, mut tab, mut peer, _starts) = opened(waiting).await;
    let mut held = vec![hub.held_until().expect("held since the start")];
    for said in [
        attention(None, "the venue is slow"),
        refused_login(),
        refused_login(),
    ] {
        sleep(Duration::from_millis(5)).await;
        peer.send(&said).await;
        within(tab.notices.recv()).await.unwrap();
        held.push(hub.held_until().expect("still held"));
    }
    assert!(held[0] < held[1] && held[1] < held[2]);
    assert_eq!(held[2], held[3]);
}

/// Until market data comes, no press adds a login: whatever the plugin says,
/// or when it says nothing.
#[tokio::test]
async fn quick_presses_before_any_market_data_start_nothing() {
    for symbol in [None, Some(SYMBOL)] {
        let waiting = RestartPolicy {
            hold: LONG,
            ..policy(3, LONG, Duration::ZERO)
        };
        let (_hub, mut tab, mut peer, starts) = opened(waiting).await;
        if symbol.is_some() {
            peer.send(&attention(symbol, "no such contract")).await;
            within(tab.notices.recv()).await.unwrap();
        }
        for _ in 0..3 {
            press(&tab).await;
        }
        sleep(Duration::from_millis(100)).await;
        assert_eq!(starts.count(), 1);
    }
}

/// Closing the tab and opening another is no way round the wait.
#[tokio::test]
async fn the_wait_outlives_the_last_tab() {
    let waiting = RestartPolicy {
        hold: LONG,
        ..policy(3, LONG, LONG)
    };
    for dies in [false, true] {
        let (hub, mut tab, peer, starts) = opened(waiting.clone()).await;
        let _running = (!dies).then_some(peer);
        if dies {
            asks_the_trader(&mut tab).await;
        }
        drop(tab);
        sleep(Duration::from_millis(100)).await;
        assert!(hub.is_closed());
        assert!(hub.held_until().is_some());
        assert_eq!(starts.count(), 1);
    }
}

/// The press that opened the hub is answered by its first start.
#[tokio::test]
async fn a_press_older_than_the_first_start_does_not_repeat_it() {
    let pressed_at = Instant::now();
    let (_hub, mut tab, mut peer, starts) = opened(policy(3, LONG, LONG)).await;
    peer.send(&refused_login()).await;
    within(tab.notices.recv()).await.unwrap();
    let pressed = SubscriberCommand::Restart { pressed_at };
    tab.commands.send(pressed).await.unwrap();
    sleep(Duration::from_millis(100)).await;
    assert_eq!(starts.count(), 1);
}

/// A lone tab that reconnects starts the plugin as the trader, whose starts
/// are not tried again before they deliver.
#[tokio::test]
async fn a_start_for_a_tab_that_joined_again_is_the_traders() {
    let (hub, mut tab, peer, mut starts) = opened(policy(5, Duration::ZERO, LONG)).await;
    starts.slow.store(true, Ordering::SeqCst);
    deliver_and_die(peer, &mut tab).await;
    // Both wait in the queue while the hub starts the plugin by itself.
    drop(tab);
    sleep(Duration::from_millis(50)).await;
    let mut tab = hub.subscribe(SYMBOL, Some(100)).unwrap();
    let _left = starts.peer().await;
    starts.slow.store(false, Ordering::SeqCst);
    drop(starts.peer().await);
    asks_the_trader(&mut tab).await;
    sleep(Duration::from_millis(100)).await;
    assert_eq!(starts.count(), 3);
}

/// A warning amid live data keeps its words, without the wait.
#[tokio::test]
async fn market_data_after_a_warning_ends_the_wait() {
    let waiting = RestartPolicy {
        hold: LONG,
        ..policy(3, LONG, LONG)
    };
    let (hub, mut tab, mut peer, _starts) = opened(waiting).await;
    peer.send(&refused_login()).await;
    let said = asks_the_trader(&mut tab).await;
    assert!(said.contains("You can press Reconnect in"), "{said}");
    peer.send(&snapshot(1_000)).await;
    let own_words = loop {
        let notice = within(tab.notices.recv()).await.unwrap();
        if let PluginNotice::Attention { next_step, .. } = notice
            && !next_step.contains("Reconnect")
        {
            break next_step;
        }
    };
    assert_eq!(own_words, "Check the user and password.");
    assert!(hub.held_until().is_none());
}

#[tokio::test]
async fn the_word_to_wait_goes_when_market_data_comes() {
    let (_hub, mut tab, mut peer, _starts) = opened(policy(3, LONG, LONG)).await;
    press(&tab).await;
    let word = within(tab.notices.recv()).await.unwrap();
    assert!(matches!(word, PluginNotice::Working { .. }), "{word:?}");
    peer.send(&snapshot(1_000)).await;
    let then = within(tab.notices.recv()).await.unwrap();
    assert_eq!(then, PluginNotice::Clear);
}

#[tokio::test]
async fn closing_the_last_tab_ends_the_tries() {
    let wait = Duration::from_millis(100);
    let (hub, mut tab, peer, starts) = opened(policy(3, wait, LONG)).await;
    deliver_and_die(peer, &mut tab).await;
    drop(tab);
    sleep(Duration::from_millis(400)).await;
    assert_eq!(starts.count(), 1);
    assert!(hub.is_closed());
}
