//! Independent probe: a live alarm on a line of a dated contract, before and
//! after the line is copied into the contract's asset family.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use quantick_alerts::observer::{Observation, Observer, Pane, Source, SourceKey};
use quantick_alerts::{
    AlertBook, AlertCommand, AlertId, AlertSpec, AlertStatus, BoundedEvents, Expiration,
    FORMAT_VERSION, Frequency, MarketRef, Notification, ObservationKind, Operator, Predicate,
    SourceContext, TargetRef, Unavailable,
};
use quantick_drawings::{DrawingTool, Drawings, pane_marks};
use quantick_workspace::drawing_identity::{self, DurableDrawingRef};
use quantick_workspace::layout_document::{LayoutId, SavedDrawing};
use quantick_workspace::market_settings::{DrawingKey, DrawingScope, MarketSettings};
use std::collections::BTreeSet;

const VENUE: &str = "plugin-feed";

fn key(asset: &str) -> DrawingKey {
    DrawingKey::of_pane(VENUE, asset.to_owned(), None).in_scope(DrawingScope {
        workspace: 7,
        layout: LayoutId(1),
    })
}

fn line(price: f64, identity: &DurableDrawingRef) -> SavedDrawing {
    let mut line: SavedDrawing = toml::from_str(&format!(
        "id = 1\nname = \"line-1\"\ntool = \"horizontal-line\"\n\
         points = [{{ time_ms = 1000, price = {price:?}, bar = 0.0 }}]\n\
         band = {{ axis = \"price\" }}\ncolor = [255, 200, 0, 255]\n\
         width_px = 1.5\nfill_alpha = 0\n"
    ))
    .unwrap();
    line.durable_identity = Some(identity.clone());
    line
}

fn observation(kind: ObservationKind, price: f64) -> Observation {
    Observation {
        kind,
        prefix_slots: 0,
        committed_slots: 1,
        has_partial: false,
        close_slot: None,
        price: Some(price),
        utc_ms: 1,
        session_ms: 1,
    }
}

/// `charts` charts of `WING27` at one bar rule, showing what `key` holds, and
/// a print above the line: how often the alarm on it fires, and its state.
fn cross(
    settings: &MarketSettings,
    key: &DrawingKey,
    charts: u64,
    target: &DurableDrawingRef,
) -> (usize, AlertStatus) {
    let mut book = AlertBook::default();
    let spec = AlertSpec {
        version: FORMAT_VERSION,
        id: AlertId(0),
        name: "on a line".into(),
        market: MarketRef {
            source: SourceContext::Live { feed: VENUE.into() },
            symbol: "WING27".into(),
            aggregation: "tick:1".into(),
        },
        conditions: vec![Predicate {
            operator: Operator::GreaterThan,
            target: TargetRef::Drawing(target.clone()),
        }],
        frequency: Frequency::PerBar,
        expiration: Expiration::Never,
        message: String::new(),
        notification: Notification {
            popup: false,
            toast: false,
            sound: None,
            sound_seconds: None,
        },
    };
    book.command(AlertCommand::Create(spec), 0).unwrap();
    let mut drawings: Drawings<DrawingTool> = Drawings::default();
    drawings.adopt(pane_marks(settings, key, "tick:1"));
    assert!(!drawings.items().is_empty(), "the line is on the chart");

    let mut observer: Observer<u8> = Observer::default();
    let mut events = BoundedEvents::new(8);
    for input in [
        observation(ObservationKind::Lifecycle, 90.0),
        observation(ObservationKind::Trade, 90.0),
        observation(ObservationKind::Trade, 110.0),
    ] {
        observer.begin();
        observer.source(Source {
            key: SourceKey::Live(VENUE),
            symbol: "WING27",
            generation: 0,
            availability: Ok(()),
        });
        for id in 1..=charts {
            observer.pane(
                &mut book,
                &mut events,
                Pane {
                    id,
                    spec: &1,
                    drawing_revision: drawings.revision(),
                    hydrating: false,
                },
                input,
                || "tick:1".into(),
                drawings.alert_facts(Some(key)),
            );
        }
        observer.end(&mut book, 1, 1);
    }
    let status = book.views().unwrap()[0].status;
    (events.len(), status)
}

fn carried(mut settings: MarketSettings) -> MarketSettings {
    let moved = settings.carry_families(|market| {
        let dated = market.asset.starts_with("WIN") && market.asset != "WIN*";
        dated
            .then(|| "WIN*".to_owned())
            .into_iter()
            .collect::<BTreeSet<_>>()
    });
    assert!(moved > 0);
    settings
}

#[test]
fn fault_an_alarm_dies_when_two_charts_show_the_line_under_the_family() {
    let dated = key("WING27");
    let identity = drawing_identity::issue("desk", &dated, 1, "entropy").unwrap();
    let mut before = MarketSettings::default();
    before.replace(&dated, vec![line(100.0, &identity)], |_| true);
    let after = carried(before.clone());
    let family = key("WIN*");

    assert_eq!(cross(&before, &dated, 1, &identity).0, 1);
    assert_eq!(cross(&before, &dated, 2, &identity).0, 1);
    assert_eq!(cross(&after, &family, 1, &identity).0, 1, "one chart");
    assert_eq!(
        cross(&after, &family, 2, &identity),
        (0, AlertStatus::Suspended(Unavailable::AmbiguousDrawing)),
        "two charts"
    );
}

/// The line went back from one contract to another and was moved there: both
/// versions reach the family under one identity.
#[test]
fn fault_an_alarm_dies_when_two_contracts_hold_versions_of_its_line() {
    let dated = key("WING27");
    let identity = drawing_identity::issue("desk", &dated, 1, "entropy").unwrap();
    let mut before = MarketSettings::default();
    before.replace(&dated, vec![line(100.0, &identity)], |_| true);
    before.replace(&key("WINFUT"), vec![line(105.0, &identity)], |_| true);
    assert_eq!(cross(&before, &dated, 1, &identity).0, 1);
    assert_eq!(
        cross(&carried(before), &key("WIN*"), 1, &identity),
        (0, AlertStatus::Suspended(Unavailable::AmbiguousDrawing))
    );
}
