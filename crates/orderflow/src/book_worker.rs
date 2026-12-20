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
    Coalescing, ObservedSender, ProgressSnapshot, SharedProgress, WorkerProgress,
};
use quantick_backpressure::worker::WorkerThreads;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use quantick_engine::Trade;
use quantick_orderbook::DepthEvent;
use rust_decimal::Decimal;

use crate::HeatmapConfig;
use crate::engine::{
    BookEngine, BookPublished, PAN_INTERVAL, PROJECTION_INTERVAL, ProjectionRequest, SettledAge,
    VisibleOrderflow,
};

pub mod commit;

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
    Project(ProjectionRequest),
    /// Test barrier: acknowledged only after every earlier command in the
    /// queue has been applied and its effects published.
    Flush(Sender<()>),
}

/// Lock a mailbox, recovering the guard if a holder panicked.
///
/// Every mailbox here is replaced or cloned whole, so a panic on a holding
/// thread cannot leave one torn; recovering keeps a worker panic from
/// cascading into the UI thread, which reads these every frame.
pub(crate) fn recovered<T>(mailbox: &Mutex<T>) -> MutexGuard<'_, T> {
    mailbox.lock().unwrap_or_else(PoisonError::into_inner)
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
}

impl BookWorker {
    /// Start the book thread for `symbol` on `T`, with fresh progress on
    /// `T`'s clock: how a live window runs it.
    #[must_use]
    pub fn start_live<T: WorkerThreads + 'static>(symbol: &str) -> Self {
        Self::start::<T>(symbol, WorkerProgress::on::<T>())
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
    /// means the worker died (a bug worth a log line).
    pub fn send(&self, command: BookCommand) {
        if self.commands.send(command).is_err() {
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
        (BookCommand::Project(request), BookCommand::Project(next)) => {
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

/// How old the settled half is, told to the engine: new history reaches it
/// once [`PROJECTION_INTERVAL`] has passed since it was last built, so a
/// burst of book and trade events is coalesced into one rebuild, and a drag
/// inside [`PAN_INTERVAL`] is answered with the last frame. The engine's
/// caches hold no time; the caller that owns the clock decides here.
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
            Some(since) if since < PAN_INTERVAL => SettledAge::Pan,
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

fn run(
    mut engine: BookEngine,
    rx: &Receiver<BookCommand>,
    shared: &Arc<Mutex<BookPublication>>,
    progress: Arc<SharedProgress>,
    now: fn() -> Instant,
) {
    let _lifecycle = progress.lifecycle(std::thread::panicking);
    // Kept across batches so the worker can re-project after data changes
    // without waiting for the UI to ask again.
    let mut last_request: Option<ProjectionRequest> = None;
    let mut tape_epoch = 0;
    let mut through_ordinal = 0;
    let mut tape_receipt = None;

    // When the last frame was built, and whether one is owed since: a cycle
    // inside [`PROJECT_GAP`] applies and publishes without projecting.
    let mut projected_at: Option<Instant> = None;
    let mut owed = false;
    let mut cadence = SettledCadence::default();

    loop {
        // An owed frame, or a pan answered with an older one, must still be
        // built though nothing else arrives: the pane stops asking once a
        // drag stops.
        let wait = owed
            .then(|| {
                projected_at.map_or(Duration::ZERO, |at| {
                    PROJECT_GAP.saturating_sub(now().saturating_duration_since(at))
                })
            })
            .into_iter()
            .chain(engine.pan_held().then_some(PAN_INTERVAL))
            .min();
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
        let mut incoming_request: Option<ProjectionRequest> = None;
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
                        engine.record_trade(trade);
                    }
                }
                BookCommand::TapeTrade { ordinal, trade } => {
                    engine.record_trade(&trade);
                    through_ordinal = ordinal;
                }
                BookCommand::TapeEpoch(epoch) => {
                    tape_epoch = epoch;
                    through_ordinal = 0;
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
                BookCommand::Flush(ack) => flushes.push(ack),
            }
        }

        if let Some(request) = incoming_request {
            // Noted outside the layer gate below: the published ladder keeps
            // following the view even when no heatmap layer wants frames.
            engine.note_price_window(request.price_range);
            last_request = Some(request);
        }
        // Rebuild against the newest known layout. The engine's own caches,
        // keyed by what they were built from, decide whether this is a real
        // rebuild or a no-op, so a chatty batch stays cheap; new history
        // reaches the settled half once the cadence allows.
        // At most one frame per [`PROJECT_GAP`]: a full-depth book applying
        // one delta per cycle otherwise projects per delta and falls behind
        // the tape. A flush is answered with a frame that holds its commands.
        owed |= !batch_empty || engine.pan_held();
        let due = !flushes.is_empty()
            || projected_at.is_none_or(|at| now().saturating_duration_since(at) >= PROJECT_GAP);
        let project = owed && due;
        if project {
            owed = false;
            projected_at = Some(now());
        }
        let projected = project
            && last_request.as_ref().is_some_and(|request| {
                engine.any_layer_enabled()
                    && cadence.project(&mut engine, request, now(), now).is_some()
            });
        if projected {
            engine.note_depth_projected(now());
        }
        // A held pan republishes the frame the last receipt described:
        // the prints since stay on the pane's pending overlay.
        if projected && !engine.pan_held() {
            tape_receipt = Some(TapeFrameReceipt {
                epoch: tape_epoch,
                through_ordinal,
                protected_from_ms: engine.protected_from_ms(),
            });
        }

        // A held tape folds a few pieces a pass: come back for the rest
        // within a frame, though nothing else arrives. A flush is answered
        // once the fold is whole, so its frame holds the hold it asked for.
        while project
            && !flushes.is_empty()
            && engine.held_fold_pending()
            && let Some(request) = &last_request
        {
            cadence.project(&mut engine, request, now(), now);
        }
        owed |= engine.held_fold_pending();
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
mod held_fold_tests;

#[cfg(test)]
mod progress_tests;

#[cfg(test)]
#[path = "book_worker_tests.rs"]
mod poison_tests;
