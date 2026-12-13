use super::*;
fn see(observer: &mut Observer<u8>, book: &mut AlertBook, source: Source<'_>, id: u64) {
    observer.source(source);
    observer.pane(
        book,
        &mut LifecycleOnly,
        Pane {
            id,
            spec: &1,
            drawing_revision: 0,
            hydrating: false,
        },
        Observation {
            kind: ObservationKind::Lifecycle,
            prefix_slots: 0,
            committed_slots: 1,
            has_partial: false,
            close_slot: None,
            price: Some(99.0),
            utc_ms: 1,
            session_ms: 1,
        },
        || "tick:1".into(),
        std::iter::empty(),
    );
}
#[test]
fn closed_and_switched_sources_are_pruned_and_live_indexes_remapped() {
    let mut observer = Observer::default();
    let mut book = AlertBook::default();
    for index in 0..100 {
        let identity = format!("recording-{index}");
        observer.begin();
        see(
            &mut observer,
            &mut book,
            Source {
                key: SourceKey::Replay(Path::new(&identity)),
                symbol: "TEST",
                generation: 0,
                availability: Ok(()),
            },
            1,
        );
        see(
            &mut observer,
            &mut book,
            Source {
                key: SourceKey::Live("fixture"),
                symbol: "STABLE",
                generation: 0,
                availability: Ok(()),
            },
            2,
        );
        observer.end(&mut book, 1, 1);
        assert_eq!(observer.sources.len(), 2);
        assert_eq!(observer.panes.len(), 2);
        for pane in &observer.panes {
            assert_eq!(observer.sources[pane.source].source, pane.market.source);
            assert_eq!(observer.sources[pane.source].symbol, pane.market.symbol);
        }
    }
    observer.begin();
    see(
        &mut observer,
        &mut book,
        Source {
            key: SourceKey::Live("fixture"),
            symbol: "STABLE",
            generation: 0,
            availability: Ok(()),
        },
        2,
    );
    observer.end(&mut book, 1, 1);
    assert_eq!(observer.sources.len(), 1);
    assert_eq!(observer.panes[0].source, 0);
    observer.begin();
    observer.end(&mut book, 1, 1);
    assert!(observer.sources.is_empty());
    assert!(observer.panes.is_empty());
}
