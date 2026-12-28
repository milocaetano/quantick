//! The worker that owns the [`BookEngine`], on a thread its host starts.
//!
//! The UI thread never touches book state: it sends commands through a channel
//! bounded by [`BOOK_COMMAND_QUEUE`] and reads the latest [`BookPublished`] from
//! a shared mailbox. A full queue parks commands UI-side, in order, folding only
//! superseded layouts ([`fold_parked`]); nothing blocks or is dropped. Projection
//! requests coalesce latest-wins, so a slow projection never blocks a frame.
//! The worker blocks on `recv` while idle and exits with the last sender.

use quantick_backpressure::envelope::BOOK_COMMAND_QUEUE;
use quantick_backpressure::progress::{
    Coalescing, ObservedSender, Phase, ProgressSnapshot, SharedProgress, WorkerProgress,
};
use quantick_backpressure::worker::WorkerThreads;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use quantick_engine::Trade;
use quantick_orderbook::DepthEvent;
use rust_decimal::Decimal;

use crate::HeatmapConfig;
use crate::engine::{
    BookEngine, BookPublished, PROJECTION_INTERVAL, ProjectionRequest, SettledAge, SideRequests,
    VisibleOrderflow,
};
use crate::mailbox::recovered;

mod bar_book;
pub mod commit;

pub use bar_book::{AskEvents, BarBookAnswer, BarBookAsk, BarSpan, Reply, SETTLE_CAP_MS};

/// Commands mirror the [`BookEngine`] mutation surface one-to-one.
pub enum BookCommand {
    Depth {
        event: DepthEvent,
        received_at_ms: i64,
    },
    Trade(Trade),
    /// A backfill's prints, oldest first, recorded like [`Self::Trade`].
    HistoryTrades(Vec<Trade>),
    /// View-owned admission ordinal, independent of venue IDs/reconnections.
    TapeTrade {
        ordinal: u64,
        trade: Trade,
    },
    /// A source/mode boundary; earlier requests cannot acknowledge this epoch.
    TapeEpoch(u64),
    SetEnabled {
        enabled: bool,
        generation_floor: u64,
    },
    PrepareRestart {
        generation_floor: u64,
        reason: &'static str,
    },
    ApplyVisualConfig(Box<HeatmapConfig>),
    ApplyGroupingNow(Decimal),
    /// The price grid the tape itself prints on and the magnitude it prints
    /// at, for a chart whose feed never states an instrument tick and whose
    /// book never states a price. Loses to a venue-stated step; see
    /// [`BookEngine::size_from_tape`].
    TapePriceGrid {
        step: Decimal,
        reference_price: Option<Decimal>,
    },
    AcceptGroupingRestart {
        grouping: Decimal,
        generation_floor: u64,
    },
    ResetForSymbol(String),
    ResetSummaryCounters,
    /// Hold the native tape at a past instant, or `None` for live.
    TapeEnd(Option<i64>),
    /// One paint's layout for every side it shows, whole: the newest replaces
    /// the one before, so a side left out is hidden.
    Project(Box<SideRequests>),
    /// The layout a hidden pane would show now: what its rare picture is
    /// built for ([`RarePace`]), without anyone looking.
    Prepare(Box<SideRequests>),
    /// The book facts of bars, answered on the ask's own channel
    /// ([`BarBookAsk`]); never folded, never through the mailbox.
    BarBook(BarBookAsk),
    /// Answer every held [`Self::BarBook`] now, as its facts stand: a
    /// trader's edit waits behind them on a market that may stay quiet.
    SettleBarBooks,
    /// Test barrier: acknowledged only after every earlier command in the
    /// queue has been applied and its effects published.
    Flush(Sender<()>),
}

/// UI-side handle: send commands, read the latest published snapshot.
#[derive(Clone, Copy)]
pub struct TapeFrameReceipt {
    pub epoch: u64,
    pub through_ordinal: u64,
    /// The oldest print the worker keeps past the count cap, so the pane's
    /// pending mirror evicts what the worker evicts.
    pub protected_from_ms: Option<i64>,
}

#[derive(Clone)]
pub struct BookPublication {
    pub book: BookPublished,
    pub tape_receipt: Option<TapeFrameReceipt>,
}

impl BookPublication {
    fn initial() -> Self {
        Self {
            book: BookPublished::initial(),
            tape_receipt: None,
        }
    }
}

pub struct BookWorker {
    commands: ObservedSender<BookCommand>,
    published: Arc<Mutex<BookPublication>>,
    #[cfg(any(test, feature = "test-support"))]
    fall_expected: bool,
}

impl BookWorker {
    /// Start the book thread for `symbol` on `T`, with fresh progress on
    /// `T`'s clock: how a live window runs it.
    #[must_use]
    pub fn start_live<T: WorkerThreads + 'static>(symbol: &str) -> Self {
        Self::start::<T>(symbol, WorkerProgress::on::<T>())
    }

    /// Read `rows` as the capture bucket until the thread publishes its own.
    /// For a worker no command was sent to yet.
    #[must_use]
    pub fn opening_on(self, rows: Decimal) -> Self {
        recovered(&self.published).book.base_price_grouping = rows;
        self
    }

    /// Start the book thread for `symbol` on `T`.
    pub fn start<T: WorkerThreads>(symbol: &str, progress: WorkerProgress) -> Self {
        let (worker, run) = Self::prepared::<T>(symbol, progress);
        T::start("quantick-book", Box::new(run));
        worker
    }

    /// The handle and the worker loop, unstarted: whoever owns threads runs
    /// the loop, which reads `T`'s clock.
    pub fn prepared<T: WorkerThreads>(
        symbol: &str,
        progress: WorkerProgress,
    ) -> (Self, impl FnOnce() + Send + 'static) {
        let (tx, rx) = sync_channel::<BookCommand>(BOOK_COMMAND_QUEUE);
        let published = Arc::new(Mutex::new(BookPublication::initial()));
        let shared = Arc::clone(&published);
        let engine_symbol = symbol.to_owned();
        let observed = progress.consumer();
        let worker = Self {
            commands: progress.bind_merging(tx, fold_parked),
            published,
            #[cfg(any(test, feature = "test-support"))]
            fall_expected: false,
        };
        let body = move || {
            run(
                BookEngine::new(engine_symbol),
                &rx,
                &shared,
                observed,
                T::now,
            )
        };
        (worker, body)
    }

    /// Queue one command, or park it when the bounded queue is full; either
    /// way it reaches the worker and the caller never waits. A send failure
    /// means the worker died (a bug worth a log line); its owner logs a panic
    /// once, not every command after it.
    pub fn send(&self, command: BookCommand) {
        if self.commands.send(command).is_err() && !self.fell() {
            tracing::error!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "HEATMAP_WORKER_DOWN",
                action = "heatmap_frozen_until_restart",
                "book worker thread is gone; heatmap commands are being dropped"
            );
        }
    }

    pub fn progress(&self) -> ProgressSnapshot {
        self.commands.snapshot()
    }

    /// Whether the worker's thread panicked: nothing sent reaches it, and its
    /// last publication is all there will be.
    #[must_use]
    pub fn fell(&self) -> bool {
        self.progress().phase == Phase::Unwound
    }

    /// Latest snapshot published by the worker.
    ///
    /// Read every frame, so it is also the retry point for commands parked
    /// behind a full queue: one length read when nothing is parked.
    #[must_use]
    pub fn publication(&self) -> BookPublication {
        self.commands.pump();
        recovered(&self.published).clone()
    }

    /// Just the capture bucket from the published mailbox: the footprint needs
    /// it every frame, even with every layer off, without cloning the frame.
    pub fn published_base_grouping(&self) -> Decimal {
        // Read every frame even with every layer off, so it pumps too.
        self.commands.pump();
        recovered(&self.published).book.base_price_grouping
    }
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) mod test_support;

/// The superseding rule for commands parked behind a full queue: only a layout
/// request folds, into one parked right before it (only the newest is built).
/// Prints, depth and configuration keep their place and order: applying a
/// configuration can prune history the next one would not have.
pub fn fold_parked(older: &mut BookCommand, newer: BookCommand) -> Option<BookCommand> {
    match (&mut *older, newer) {
        (BookCommand::Project(request), BookCommand::Project(next))
        | (BookCommand::Prepare(request), BookCommand::Prepare(next)) => {
            *request = next;
            None
        }
        (_, newer) => Some(newer),
    }
}

/// The most commands one worker cycle applies before it projects and publishes.
///
/// A full-depth feed can keep the queue at [`BOOK_COMMAND_QUEUE`]; draining it whole
/// would hold a tape print queued behind thousands of depth updates until all of
/// them were applied. Capping the cycle bounds that wait to this many commands; the
/// rest stay queued, in order, for the next cycle, so the applied sequence and its
/// output are unchanged. A flush is still acknowledged only after the cycle that
/// applied every command before it has published.
const BOOK_CYCLE_BUDGET: usize = 256;

/// The shortest gap between two frames the worker builds: one display frame.
/// Commands inside it are applied and published at once; the frame that
/// shows them follows when the gap has passed, even if nothing else arrives.
const PROJECT_GAP: Duration = Duration::from_millis(16);

/// How long a picture request stands for someone looking at the pane. A
/// painted pane renews its request every frame; a hidden tab or a minimised
/// window sends none, and its worker then stores the book and builds a
/// picture only rarely ([`RarePace`]). The next request builds within a
/// frame.
const LOOKING_FOR: Duration = Duration::from_secs(1);

/// The shortest time between two pictures of a pane nobody looks at.
const RARE_GAP: Duration = Duration::from_secs(5);

/// How many times its own duration a picture nobody looks at waits for the
/// next: about a fiftieth of one core, however much history a pass reads.
const RARE_COST_SHARE: u32 = 50;

/// The pace of a pane nobody looks at: it comes back with a picture a few
/// seconds old, and a pass that grows heavy spaces itself out.
#[derive(Debug, Default)]
struct RarePace {
    /// When the last picture was finished, and how long it took.
    last: Option<(Instant, Duration)>,
}

impl RarePace {
    /// A picture begun at `began` was finished at `ended`.
    fn built(&mut self, began: Instant, ended: Instant) {
        self.last = Some((ended, ended.saturating_duration_since(began)));
    }

    /// Whether a pane nobody looks at gets a picture at `now`.
    fn due(&self, now: Instant) -> bool {
        self.last.is_none_or(|(at, cost)| {
            let gap = RARE_GAP.max(cost.saturating_mul(RARE_COST_SHARE));
            now.saturating_duration_since(at) >= gap
        })
    }
}

/// How old the settled half is, told to the engine: new history reaches it
/// once [`PROJECTION_INTERVAL`] has passed since it was last built, so a
/// burst of book and trade events is coalesced into one rebuild; a drag
/// builds every frame it asks for. The engine's caches hold no time; the caller that owns the clock decides here.
#[derive(Debug, Default)]
pub struct SettledCadence {
    built_at: Option<Instant>,
}

impl SettledCadence {
    /// Project `request` on `engine` at `now`, timing it on `clock`.
    pub fn project(
        &mut self,
        engine: &mut BookEngine,
        request: &ProjectionRequest,
        now: Instant,
        clock: impl FnMut() -> Instant,
    ) -> Option<Arc<VisibleOrderflow>> {
        let since = self.built_at.map(|at| now.saturating_duration_since(at));
        let age = match since {
            Some(since) if since < PROJECTION_INTERVAL => SettledAge::Recent,
            _ => SettledAge::Due,
        };
        let builds = engine.settled_builds();
        let frame = engine.project_timed(request, age, clock);
        if engine.settled_builds() != builds {
            self.built_at = Some(now);
        }
        frame
    }
}

/// Each side's own cadence: one side's rebuild never makes the other's
/// history look recent.
#[derive(Debug, Default)]
pub struct SideCadences {
    trail: SettledCadence,
    tape: SettledCadence,
}

impl SideCadences {
    /// Project every side `asked` shows, timed on `clock`. Answers whether
    /// the engine's own frame, the leading request's, was built.
    pub fn project(
        &mut self,
        engine: &mut BookEngine,
        asked: &SideRequests,
        clock: impl Fn() -> Instant,
    ) -> bool {
        if let Some(trail) = &asked.trail {
            engine.on_trail(|engine| self.trail.project(engine, trail, clock(), &clock));
        }
        (asked.leading()).is_some_and(|request| {
            self.tape
                .project(engine, request, clock(), &clock)
                .is_some()
        })
    }
}

fn run(
    mut engine: BookEngine,
    rx: &Receiver<BookCommand>,
    shared: &Arc<Mutex<BookPublication>>,
    progress: Arc<SharedProgress>,
    now: fn() -> Instant,
) {
    let _lifecycle = progress.lifecycle(std::thread::panicking);
    // Kept across batches so the worker can re-project after data changes
    // without waiting for the UI to ask again: every frame while someone is
    // looking ([`LOOKING_FOR`]), rarely otherwise ([`RarePace`]).
    let mut last_request: Option<Box<SideRequests>> = None;
    let mut tape_epoch = 0;
    let mut through_ordinal = 0;
    let mut tape_receipt = None;

    // When the last frame was built, and whether one is owed since: a cycle
    // inside [`PROJECT_GAP`] applies and publishes without projecting.
    let mut projected_at: Option<Instant> = None;
    let mut owed = false;
    let mut asked_at: Option<Instant> = None;
    let mut rare = RarePace::default();
    let mut cadences = SideCadences::default();
    let mut parked = bar_book::ParkedAsks::default();

    loop {
        // An owed frame must still be built though nothing else arrives.
        let wait = owed.then(|| {
            projected_at.map_or(Duration::ZERO, |at| {
                PROJECT_GAP.saturating_sub(now().saturating_duration_since(at))
            })
        });
        let first = match wait {
            Some(wait) => match rx.recv_timeout(wait) {
                Ok(command) => Some(command),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            },
            None => match rx.recv() {
                Ok(command) => Some(command),
                Err(_) => break,
            },
        };
        let mut batch: Vec<BookCommand> = first.into_iter().collect();
        while batch.len() < BOOK_CYCLE_BUDGET
            && let Ok(next) = rx.try_recv()
        {
            batch.push(next);
        }

        let batch_empty = batch.is_empty();
        progress.begin(batch.len());
        let mut coalescing = Coalescing::new(&progress);
        let mut flushes: Vec<Sender<()>> = Vec::new();
        let mut incoming_request: Option<Box<SideRequests>> = None;
        for command in batch {
            match command {
                BookCommand::Depth {
                    event,
                    received_at_ms,
                } => {
                    if matches!(event, DepthEvent::Update { .. }) {
                        engine.note_depth_received(now());
                    }
                    engine.handle_depth_event_at(event, received_at_ms);
                }
                BookCommand::Trade(trade) => engine.record_trade(&trade),
                BookCommand::HistoryTrades(trades) => {
                    for trade in &trades {
                        engine.record_history_trade(trade);
                    }
                }
                BookCommand::TapeTrade { ordinal, trade } => {
                    engine.record_trade(&trade);
                    through_ordinal = ordinal;
                }
                // The first print of an epoch names it again.
                BookCommand::TapeEpoch(epoch) if epoch == tape_epoch => {}
                BookCommand::TapeEpoch(epoch) => {
                    tape_epoch = epoch;
                    tape_receipt = None;
                    last_request = None;
                    incoming_request = None;
                }
                BookCommand::SetEnabled {
                    enabled,
                    generation_floor,
                } => engine.set_enabled(enabled, generation_floor),
                BookCommand::PrepareRestart {
                    generation_floor,
                    reason,
                } => engine.prepare_restart(generation_floor, reason),
                BookCommand::ApplyVisualConfig(config) => engine.apply_visual_config(*config),
                BookCommand::ApplyGroupingNow(grouping) => engine.apply_grouping_now(grouping),
                BookCommand::TapePriceGrid {
                    step,
                    reference_price,
                } => engine.size_from_tape(step, reference_price),
                BookCommand::AcceptGroupingRestart {
                    grouping,
                    generation_floor,
                } => engine.accept_grouping_restart(grouping, generation_floor),
                BookCommand::ResetForSymbol(symbol) => {
                    // Held bars belong to the old market: answer them now.
                    parked.answer_settled(&engine, true);
                    // A symbol change orphans any in-flight projection request.
                    last_request = None;
                    incoming_request = None;
                    tape_receipt = None;
                    through_ordinal = 0;
                    engine.reset_for_symbol(symbol);
                }
                BookCommand::ResetSummaryCounters => engine.reset_summary_counters(),
                BookCommand::TapeEnd(end_ms) => engine.set_tape_end(end_ms),
                // Latest-wins: only the newest layout of this batch is built.
                BookCommand::Project(request) => {
                    coalescing.projects += usize::from(incoming_request.is_some());
                    incoming_request = Some(request);
                }
                BookCommand::Prepare(request) => last_request = Some(request),
                BookCommand::BarBook(ask) => parked.take(&engine, ask),
                BookCommand::SettleBarBooks => parked.answer_settled(&engine, true),
                BookCommand::Flush(ack) => flushes.push(ack),
            }
        }
        parked.answer_settled(&engine, false);

        if incoming_request.is_some() {
            asked_at = Some(now());
        }
        last_request = incoming_request.or(last_request);
        if let Some(request) = &last_request {
            // Noted outside the layer gate below: the published ladder keeps
            // following the view even when no heatmap layer wants frames.
            // Every cycle, as a reset closes the sides without a new layout.
            engine.open_sides(request);
        }
        // Rebuild against the newest known layout. The engine's own caches,
        // keyed by what they were built from, decide whether this is a real
        // rebuild or a no-op, so a chatty batch stays cheap; new history
        // reaches the settled half once the cadence allows.
        // At most one frame per [`PROJECT_GAP`]: a full-depth book applying
        // one delta per cycle otherwise projects per delta and falls behind
        // the tape. A flush is answered with a frame that holds its commands.
        owed |= !batch_empty;
        let due = !flushes.is_empty()
            || projected_at.is_none_or(|at| now().saturating_duration_since(at) >= PROJECT_GAP);
        let project = owed && due;
        if project {
            owed = false;
            projected_at = Some(now());
        }
        // A flush is a caller waiting for its frame, so it counts as looking;
        // a held tape's fold, once begun, is finished: it is a few passes.
        let looking = !flushes.is_empty()
            || engine.held_fold_pending()
            || asked_at.is_some_and(|at| now().saturating_duration_since(at) < LOOKING_FOR);
        let wanted = looking || rare.due(now());
        let began = now();
        let projected = project
            && wanted
            && last_request.as_ref().is_some_and(|request| {
                engine.any_layer_enabled() && cadences.project(&mut engine, request, now)
            });
        if project && wanted {
            rare.built(began, now());
        }
        if projected {
            engine.note_depth_projected(now());
        }
        // Never looked at: nothing of the tape's past was on its screen.
        if asked_at.is_none() {
            engine.forget_past_tiles();
        }
        if projected {
            tape_receipt = Some(TapeFrameReceipt {
                epoch: tape_epoch,
                through_ordinal,
                protected_from_ms: engine.protected_from_ms(),
            });
        }

        // A held tape folds a few pieces a pass: come back for the rest
        // within a frame, though nothing else arrives. A flush is answered
        // once both are whole, so its frame holds what it asked for.
        while project
            && !flushes.is_empty()
            && (engine.held_fold_pending() || engine.book_read_pending())
            && let Some(request) = last_request.as_deref()
        {
            cadences.project(&mut engine, request, now);
        }
        // So does a window with more book to read than one build takes; a pane
        // nobody looks at reads the rest at its own pace, and one that draws
        // nothing reads none.
        let reads = looking && last_request.is_some() && engine.any_layer_enabled();
        owed |= engine.held_fold_pending() || (reads && engine.book_read_pending());
        coalescing.publishing();
        {
            let mut mailbox = recovered(shared);
            *mailbox = BookPublication {
                book: engine.published(),
                tape_receipt,
            };
        }
        progress.finish(true);
        for ack in flushes {
            let _ = ack.send(());
        }
    }
}

#[cfg(test)]
mod commit_tests;

#[cfg(test)]
mod fold_tests;

#[cfg(test)]
mod unwatched_tests;

#[cfg(test)]
mod held_fold_tests;

#[cfg(test)]
mod pieces_tests;

#[cfg(test)]
mod progress_tests;

#[cfg(test)]
mod bar_book_tests;
