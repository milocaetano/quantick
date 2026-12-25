use super::*;
use quantick_chart::indicator_session::{IndicatorCommand, IndicatorSource};
use quantick_chart::indicator_views::IndicatorViews;

/// A script the worker cannot run becomes an error slot, never a dead
/// worker: the line and the stable code, or a Pine file's way out.
#[test]
fn a_rejected_script_surfaces_its_error_in_its_slot() {
    let rows = [
        (
            "broken.js",
            "indicator(\"t\");\nconst = ;\n",
            ["broken.js", "JS_SYNTAX line 2"],
        ),
        (
            "mine.pine",
            "//@version=5\nindicator(\"t\")\nplot(close)\n",
            [
                "mine.pine",
                "Pine is no longer supported; convert the script to JavaScript (.js)",
            ],
        ),
    ];
    let worker = spawn();
    let mut views = IndicatorViews::new();
    for (name, text, _) in rows {
        worker.send(IndicatorCommand::Add {
            slot: views.allocate_slot(name),
            source: IndicatorSource::Script {
                name: name.to_owned(),
                text: text.to_owned(),
            },
        });
    }
    worker.flush();
    for event in worker.drain_events() {
        views.apply(event);
    }
    for (view, (name, _, expected)) in views.all().iter().zip(rows) {
        let error = view.error.as_ref().expect("the slot carries the error");
        for part in expected {
            assert!(error.message.contains(part), "{name}: {}", error.message);
        }
    }
    assert_eq!(views.all().len(), rows.len());
}

/// An embedded starter script runs end to end through the worker: bars
/// in, plot columns out — the whole scripted pipe.
#[test]
fn an_embedded_script_plots_through_the_worker() {
    let (name, text) = quantick_stores::script_library::EMBEDDED_SCRIPTS[0];
    let worker = spawn();
    let mut views = IndicatorViews::new();
    let slot = views.allocate_slot("test.indicator");
    worker.send(IndicatorCommand::Add {
        slot,
        source: IndicatorSource::Script {
            name: name.to_owned(),
            text: text.to_owned(),
        },
    });
    let trades: Vec<quantick_engine::Trade> = (1..=24).map(trade).collect();
    let mut builder = quantick_engine::TickBarBuilder::new(2);
    let bars = quantick_engine::golden::replay(&mut builder, &trades);
    worker.send(IndicatorCommand::Backfilled(
        bars.clone().into_iter().map(Into::into).collect(),
    ));
    worker.flush();
    for event in worker.drain_events() {
        views.apply(event);
    }
    let view = &views.all()[0];
    assert!(view.error.is_none(), "{:?}", view.error);
    assert_eq!(view.descriptor.title, "EMA");
    assert!(view.descriptor.overlay);
    assert_eq!(view.rows, bars.len());
    // EMA(9) over 12 bars: warmup NaN then values.
    let column = &view.columns[0];
    assert!(column[0].is_nan());
    assert!(column.last().is_some_and(|v| !v.is_nan()));
}
