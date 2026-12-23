use super::*;
use crate::indicator_session::{IndicatorSource, SlotId};
use crate::indicator_views::IndicatorViews;
use quantick_backpressure::envelope::INDICATOR_EVENT_QUEUE;
use quantick_backpressure::worker::test_threads::{TestThreads, monotonic};
use quantick_engine::Bar;
use quantick_engine::{BarBuilder as _, Side, TickBarBuilder, Trade, golden as engine_golden};
use quantick_indicators::{IndicatorHost, InputValue};

use quantick_indicators::{PlotId, SourceId, native::Ema};
use rust_decimal::Decimal;

/// The worker on a test's own threads, titles verbatim, at the sizes the
/// window starts it with.
impl IndicatorWorker {
    pub(super) fn spawn() -> Self {
        Self::spawn_with_progress(monotonic())
    }

    pub(super) fn spawn_with_progress(progress: WorkerProgress) -> Self {
        Self::spawn_bounded(progress, INDICATOR_EVENT_QUEUE)
    }

    pub(super) fn spawn_bounded(progress: WorkerProgress, event_capacity: usize) -> Self {
        Self::start::<TestThreads>(progress, event_capacity, str::to_owned)
    }
}

pub(super) fn trade(i: u64) -> Trade {
    Trade {
        agg_id: i,
        timestamp_ms: 1_000 + i as i64 * 100,
        // A deterministic ±2 wiggle so the EMA has something to smooth.
        price: Decimal::from(100 + (i % 5) as i64 - 2),
        quantity: Decimal::ONE,
        side: if i.is_multiple_of(2) {
            Side::Buy
        } else {
            Side::Sell
        },
    }
}

fn bars_and_partial(n_trades: u64, tick: u64) -> (Vec<Bar>, Option<Bar>) {
    let trades: Vec<Trade> = (1..=n_trades).map(trade).collect();
    let mut builder = TickBarBuilder::new(tick);
    let bars = engine_golden::replay(&mut builder, &trades);
    (bars, builder.partial().cloned())
}

/// The §6 host/worker property: applying the delta-event stream to the
/// UI-side views reproduces exactly the columns a directly-driven host
/// holds — backfill, live closes, preview and all.
#[test]
fn delta_stream_replays_to_identical_columns() {
    let (bars, partial) = bars_and_partial(11, 2);
    let split = bars.len() - 2;

    let worker = IndicatorWorker::spawn();
    let mut views = IndicatorViews::new();
    let slot = views.allocate_slot("test.indicator");
    worker.send(IndicatorCommand::Add {
        slot,
        source: IndicatorSource::Native {
            id: "native.ema".to_owned(),
            values: vec![InputValue::Int(3), InputValue::Source(SourceId::Close)],
        },
    });
    worker.send(IndicatorCommand::Backfilled(
        bars[..split].iter().cloned().map(Into::into).collect(),
    ));
    for bar in &bars[split..] {
        worker.send(IndicatorCommand::BarClosed(bar.clone().into(), 0));
    }
    worker.send(IndicatorCommand::PartialUpdated {
        partial: partial.clone().map(Into::into),
    });
    worker.flush();
    for event in worker.drain_events() {
        views.apply(event);
    }

    let mut host = IndicatorHost::new();
    let id = host.add(Box::new(Ema::new(3, SourceId::Close)));
    for bar in &bars {
        host.push_closed_bar(bar);
    }
    host.set_partial(partial.as_ref());

    let view = &views.all()[0];
    assert_eq!(view.descriptor.title, "EMA(3)");
    assert_eq!(
        format!("{:?}", view.columns[0]),
        format!("{:?}", host.plots(id).unwrap().column(PlotId::new(0))),
        "delta replay must equal the direct host run, bit for bit"
    );
    assert!(partial.is_some(), "fixture must exercise the preview path");
    assert_eq!(
        view.preview.as_ref().map(|f| format!("{:?}", f.values)),
        host.preview(id).map(|f| format!("{:?}", f.values)),
    );
}

/// A Rebuild (spec switch shape) replaces the columns wholesale and the
/// result matches a host fed the new bars from scratch.
#[test]
fn rebuild_resyncs_the_views() {
    let (coarse, _) = bars_and_partial(12, 3);
    let (fine, fine_partial) = bars_and_partial(12, 2);

    let worker = IndicatorWorker::spawn();
    let mut views = IndicatorViews::new();
    let slot = views.allocate_slot("test.indicator");
    worker.send(IndicatorCommand::Add {
        slot,
        source: IndicatorSource::Native {
            id: "native.cvd".to_owned(),
            values: Vec::new(),
        },
    });
    worker.send(IndicatorCommand::Backfilled(
        coarse.into_iter().map(Into::into).collect(),
    ));
    worker.send(IndicatorCommand::Rebuild(
        fine.clone().into_iter().map(Into::into).collect(),
        fine_partial.clone().map(Into::into),
    ));
    worker.flush();
    for event in worker.drain_events() {
        views.apply(event);
    }

    let mut host = IndicatorHost::new();
    let id = host.add(Box::new(quantick_indicators::native::Cvd::new()));
    host.rebuild(&fine, fine_partial.as_ref());

    let view = &views.all()[0];
    assert_eq!(
        format!("{:?}", view.columns[0]),
        format!("{:?}", host.plots(id).unwrap().column(PlotId::new(0))),
    );
    assert_eq!(view.rows, fine.len());
}

/// Removing a slot stops its events; the other slot keeps flowing.
#[test]
fn remove_isolates_the_survivor() {
    let (bars, _) = bars_and_partial(8, 2);
    let worker = IndicatorWorker::spawn();
    let mut views = IndicatorViews::new();
    let doomed = views.allocate_slot("test.indicator");
    let survivor = views.allocate_slot("test.indicator");
    for (slot, source) in [
        (
            doomed,
            IndicatorSource::Native {
                id: "native.cvd".to_owned(),
                values: Vec::new(),
            },
        ),
        (
            survivor,
            IndicatorSource::Native {
                id: "native.cvd".to_owned(),
                values: Vec::new(),
            },
        ),
    ] {
        worker.send(IndicatorCommand::Add { slot, source });
    }
    worker.send(IndicatorCommand::Backfilled(
        bars[..2].iter().cloned().map(Into::into).collect(),
    ));
    worker.flush();
    for event in worker.drain_events() {
        views.apply(event);
    }
    assert_eq!(views.all().len(), 2);

    views.remove(doomed);
    worker.send(IndicatorCommand::Remove(doomed));
    worker.send(IndicatorCommand::BarClosed(bars[2].clone().into(), 0));
    worker.flush();
    for event in worker.drain_events() {
        views.apply(event);
    }
    assert_eq!(views.all().len(), 1);
    assert_eq!(views.all()[0].slot, survivor);
    assert_eq!(views.all()[0].rows, 3, "the survivor saw the new bar");
}

/// The host's catalog names a script: the worker rewrites both the title and
/// the short title of every rebuilt descriptor through it.
#[test]
fn the_host_catalog_rewrites_a_scripts_title_and_short_title() {
    fn bracketed(title: &str) -> String {
        format!("<{title}>")
    }
    let worker =
        IndicatorWorker::start::<TestThreads>(monotonic(), INDICATOR_EVENT_QUEUE, bracketed);
    worker.send(IndicatorCommand::Add {
        slot: SlotId(0),
        source: IndicatorSource::Script {
            name: "titled.pine".to_owned(),
            text: "//@version=5\nindicator(\"Long Title\", \"LT\")\nplot(close)\n".to_owned(),
        },
    });
    worker.flush();
    let descriptor = worker
        .drain_events()
        .into_iter()
        .find_map(|event| match event {
            IndicatorEvent::Rebuilt { descriptor, .. } => Some(descriptor),
            _ => None,
        })
        .expect("the script rebuilt");
    assert_eq!(descriptor.title, "<Long Title>");
    assert_eq!(descriptor.short_title.as_deref(), Some("<LT>"));
}
