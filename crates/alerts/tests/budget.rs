use quantick_alerts::*;
use quantick_engine::work_meter;
#[global_allocator]
static ALLOCATOR: work_meter::Counting = work_meter::Counting;
#[test]
fn headless_extension_and_budget() {
    let market = MarketRef {
        source: SourceContext::Live {
            feed: "fixture".into(),
        },
        symbol: "BTC".into(),
        aggregation: "tick:1".into(),
    };
    let spec = AlertSpec {
        version: FORMAT_VERSION,
        id: AlertId(0),
        name: "budget".into(),
        market: market.clone(),
        conditions: vec![
            Predicate {
                operator: Operator::GreaterThan,
                target: TargetRef::Value(100.)
            };
            MAX_CONDITIONS
        ],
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
    let mut book = AlertBook::default();
    for _ in 0..MAX_ALERTS {
        book.command(AlertCommand::Create(spec.clone()), 0).unwrap();
    }
    let mut sink = BoundedEvents::new(1);
    let mut input = AlertInput {
        market: &market,
        utc_ms: 0,
        session_ms: 0,
        bar: BarIdentity {
            epoch: 1,
            sequence: 0,
        },
        kind: ObservationKind::Trade,
        coordinate: 0.,
        price: 99.,
        availability: Ok(()),
        drawings: &[],
    };
    let before = work_meter::tally();
    let start = std::time::Instant::now();
    for sequence in 0..1000 {
        input.bar.sequence = sequence;
        book.evaluate(std::hint::black_box(&input), &mut sink);
    }
    let elapsed = start.elapsed();
    let heap = work_meter::tally().since(before);
    assert_eq!(heap.allocs + heap.reallocs, 0);
    assert!(sink.is_empty());
    eprintln!(
        "fixed scenario: 1000 observations x 256 alerts x 8 conditions: {elapsed:?}; allocations=0"
    );
    input.price = 101.;
    book.evaluate(&input, &mut sink);
    assert_eq!(sink.len(), 1);
    let log = book.history(0, MAX_HISTORY).unwrap();
    assert_eq!(log.len(), MAX_ALERTS);
    assert_eq!(
        log.iter()
            .filter(|e| e.delivery == DeliveryOutcome::Suppressed)
            .count(),
        MAX_ALERTS - 1
    );
    for sequence in 1000..1004 {
        input.bar.sequence = sequence;
        book.evaluate(&input, &mut sink);
    }
    assert_eq!(book.history(0, usize::MAX).unwrap().len(), MAX_HISTORY);
    assert_eq!(quantick_alerts::operators::OPERATORS.len(), 9);
}
