//! Answering UI commands while no bridge session is running, and requesting older history.

use super::*;

/// Answer UI commands for `duration`, then return `true`; `false` means the
/// UI went away first. This is the wait between two bind attempts: a plain
/// `sleep` here would leave a loader hanging for its length, and a loader that
/// can hang is the thing this feed promises not to have.
pub(super) async fn serve_commands_for(
    duration: Duration,
    symbol: &str,
    tx: &mpsc::Sender<FeedEvent>,
    cmd_rx: &mut mpsc::Receiver<FeedCommand>,
    mut held: Held<'_>,
) -> bool {
    let deadline = tokio::time::Instant::now() + duration;
    loop {
        tokio::select! {
            () = tokio::time::sleep_until(deadline) => return true,
            maybe_cmd = cmd_rx.recv() => match maybe_cmd {
                Some(cmd) => {
                    if !answer_command(symbol, cmd, tx, held.reborrow()).await {
                        return false;
                    }
                }
                None => return false,
            },
        }
    }
}

/// After a fatal listener error, keep answering UI commands honestly (empty
/// replies) so no loader ever spins forever on a dead feed.
pub(super) async fn idle_serve_commands(
    symbol: &str,
    tx: &mpsc::Sender<FeedEvent>,
    cmd_rx: &mut mpsc::Receiver<FeedCommand>,
    mut held: Held<'_>,
) {
    while let Some(cmd) = cmd_rx.recv().await {
        if !answer_command(symbol, cmd, tx, held.reborrow()).await {
            return;
        }
    }
}

/// What the command paths without a session still answer from.
pub(super) struct Held<'a> {
    pub(super) book_capture: &'a BookCaptureSwitch,
    pub(super) candles: &'a CandleShelf,
    pub(super) tape: &'a mut TapeLedger,
}

impl Held<'_> {
    fn reborrow(&mut self) -> Held<'_> {
        Held {
            book_capture: self.book_capture,
            candles: self.candles,
            tape: self.tape,
        }
    }
}

/// What became of one "load older" command.
///
/// Three outcomes and no boolean, because the caller has to tell two of them
/// apart: a request the bridge will answer later leaves a reply owed, and one
/// answered on the spot does not.
pub(super) enum RequestOutcome {
    /// On the wire. The reply arrives later as an [`Mt5Event::HistoryPage`].
    Asked,
    /// Already answered from here — nothing will page, and the caller owes
    /// nothing further.
    AnsweredHere,
    /// The UI is gone; stop.
    UiGone,
}

/// Put one "load older" in front of the running bridge session.
///
/// Every command leaves here either asked or answered, never neither. The chart
/// *counts* loads — `Tab::request_older_history` begins one per queued command
/// and only a `HistoryPrepended` ends one — so a command that produced no reply
/// leaves the count permanently above zero and the "loading history…" overlay
/// on the chart for the rest of the session.
pub(super) async fn request_older_history(
    symbol: &str,
    count: usize,
    paging_floor_ms: Option<i64>,
    refilling: bool,
    pager: &HistoryPager,
    bridge_connected: bool,
    tx: &mpsc::Sender<FeedEvent>,
) -> RequestOutcome {
    let (before_utc_ms, refusal) = match paging_floor_ms {
        _ if !bridge_connected => (0, Some("no_bridge_session")),
        // The pager is the refill's until its last page lands, and the chart
        // gets its tape back in order before it pages further.
        _ if refilling => (0, Some("gap_refill_running")),
        // Nothing has been charted, so there is no "older" to name. This is the
        // ordinary state of a chart between opening and the bridge's first
        // block, not an error.
        None => (0, Some("nothing_charted_yet")),
        // Bound rather than unwrapped: a cursor that silently defaulted would
        // send the bridge walking back from the end of time, and the compiler
        // is a better guarantee than the comment saying it cannot happen.
        Some(floor) => (floor, None),
    };
    // A page already in flight refuses this one, and a refused click is
    // answered like any other unservable one. It is tempting to stay silent and
    // let the outstanding reply cover both, but the chart counted two loads and
    // will only ever see one reply.
    let refusal = refusal
        .or_else(|| (!pager.request(count as u64, before_utc_ms)).then_some("already_pending"));
    if let Some(reason) = refusal {
        info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "MT5_LOAD_OLDER_REFUSED",
            symbol,
            requested = count,
            reason,
            action = "answer_empty",
            "cannot page older history right now; answering the request empty"
        );
        return if tx
            .send(FeedEvent::HistoryPrepended(Vec::new()))
            .await
            .is_ok()
        {
            RequestOutcome::AnsweredHere
        } else {
            RequestOutcome::UiGone
        };
    }
    RequestOutcome::Asked
}

/// Answer one UI command. Returns false when the UI is gone.
pub(super) async fn answer_command(
    symbol: &str,
    cmd: FeedCommand,
    tx: &mpsc::Sender<FeedEvent>,
    held: Held<'_>,
) -> bool {
    let Held {
        book_capture,
        candles,
        tape,
    } = held;
    match cmd {
        // Answered wherever the command lands — including the bind retry a
        // respawned feed spends while the old one lets go of the port — so
        // the first block of the first session already knows the chart.
        FeedCommand::ResumeAfter(seam) => {
            tape.seed(seam);
            info!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "MT5_RESUME_SEAM_SET",
                symbol,
                last_ms = seam.last_ms,
                held_at_last = seam.held_at_last,
                oldest_ms = seam.oldest_ms,
                "this feed takes over a chart that already holds prints"
            );
            true
        }
        // Reached only from the paths with no listener behind them — a bind
        // that keeps failing, a server that died. The live path handles this
        // command in `request_older_history`, where a bridge session exists to
        // ask. Here there is nothing to ask, and an unanswered request would
        // leave the chart's loading indicator spinning against a dead feed.
        FeedCommand::LoadOlder { count } => {
            warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "MT5_LOAD_OLDER_REFUSED",
                symbol,
                requested = count,
                reason = "no_listener",
                action = "answer_empty",
                "no bridge listener is running; answering the request empty"
            );
            tx.send(FeedEvent::HistoryPrepended(Vec::new()))
                .await
                .is_ok()
        }
        FeedCommand::SetBookCapture {
            enabled,
            initial_generation,
        } => {
            if enabled {
                book_capture.enable(initial_generation);
            } else {
                book_capture.disable();
            }
            info!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "MT5_BOOK_CAPTURE_SET",
                symbol,
                enabled,
                initial_generation,
                action = if enabled { "publish_depth" } else { "stop_publishing_depth" },
                "book capture switched on the running bridge session"
            );
            true
        }
        FeedCommand::RestartBookCapture { initial_generation } => {
            // A fresh base generation retires whatever the previous one
            // published; the next image opens a new snapshot.
            book_capture.enable(initial_generation);
            info!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "MT5_BOOK_CAPTURE_RESTARTED",
                symbol,
                initial_generation,
                action = "resnapshot_on_next_image",
                "book capture restarted at a fresh generation"
            );
            true
        }
        FeedCommand::FetchOhlcv {
            interval_ms: requested_interval_ms,
            span_ms,
            slice_ms,
            before_ms,
        } => {
            // Answered from what the bridge already pushed. `span_ms` is not a
            // request that can be made here — the bridge chose its own reach
            // before this feed could say anything (its `--rates-months`) — so
            // it is logged against what actually arrived rather than silently
            // ignored. `slice_ms` is declined for the same reason it would be
            // pointless: progressive slicing shortens a wait made of venue
            // round trips, and there are none here — the block is already in
            // memory, so cutting it into replies would only make the chart
            // rebuild itself several times over to arrive at the same frame.
            // The block at the interval asked for, or the finest one held: a
            // bridge that pushes no daily block still answers a daily chart in
            // minutes, tagged as minutes, for the pane to fold.
            let held = candles.block_for(requested_interval_ms);
            let (interval_ms, bars, complete) = match held {
                Some(block) => (block.interval_ms, block.bars.clone(), block.complete),
                // Nothing held is not a short answer — it is no answer yet, and
                // the generation is what will say when that changes.
                None => (
                    quantick_sources::ohlcv::OHLCV_BASE_INTERVAL_MS,
                    Vec::new(),
                    true,
                ),
            };
            info!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "MT5_OHLCV_ANSWERED",
                symbol,
                requested_span_ms = span_ms,
                requested_interval_ms,
                interval_ms,
                bars = bars.len(),
                // The empty answer has two very different causes, and the log
                // has to separate them: a session that sends no candles at all,
                // and one whose block simply has not arrived yet.
                source = if held.is_some() { "bridge_block" } else { "nothing_held" },
                complete,
                requested_slice_ms = slice_ms.unwrap_or(0),
                // A *load older* asks for candles before an instant. The
                // bridge's block is the whole of this feed's reach — it is
                // pushed, never fetched — so the answer is the same block
                // again, and the merge on the other side finds nothing new.
                // Logged rather than dropped: "asked for older and got no
                // older" is a fact about the bridge's `--rates-months`, and an
                // operator reading this needs to see the request that went
                // unmet rather than infer it.
                requested_before_ms = before_ms.unwrap_or(0),
                reach = if before_ms.is_some() { "bridge_block_is_the_whole_reach" } else { "opening_request" },
                delivery = "single_reply",
                "answered a candle-history request"
            );
            tx.send(FeedEvent::OhlcvHistory {
                interval_ms,
                bars,
                slice: quantick_sources::ohlcv::OhlcvSlice::Last { complete },
            })
            .await
            .is_ok()
        }
        // Transport commands belong to a recorded session; a live bridge has
        // no playhead to move. Ignored rather than refused — the UI only shows
        // the transport while a replay is the source.
        FeedCommand::Replay(_) | FeedCommand::Pressed { .. } => true,
    }
}
