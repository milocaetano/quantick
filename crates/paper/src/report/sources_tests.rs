use super::*;

#[test]
fn every_union_and_toggle_admits_exactly_its_sources_including_legacy() {
    use quantick_trading::TradeMode;
    let atoms = [
        SourceFilter::Broker,
        SourceFilter::Real,
        SourceFilter::Replay,
    ];
    for mask in 0..8 {
        let selected = atoms
            .into_iter()
            .enumerate()
            .filter(|(i, _)| mask & (1 << i) != 0)
            .fold(SourceSelection::default(), |s, (_, source)| s.union(source));
        for (source, expected) in [
            (Some(SessionSource::Broker(TradeMode::Demo)), mask & 1 != 0),
            (Some(SessionSource::Broker(TradeMode::Real)), mask & 1 != 0),
            (Some(SessionSource::Live), mask & 2 != 0),
            (None, mask & 2 != 0),
            (Some(SessionSource::Replay), mask & 4 != 0),
        ] {
            assert_eq!(selected.admits(source), expected, "mask {mask}, {source:?}");
        }
        for source in SourceFilter::PILLS {
            assert_eq!(selected.union(source).union(source), selected.union(source));
            assert_eq!(
                selected.toggled(source).contains(source),
                !selected.contains(source)
            );
        }
    }
    let simulator = SourceSelection::from(SourceFilter::Simulator);
    assert!(simulator.contains(SourceFilter::Real));
    assert!(simulator.contains(SourceFilter::Replay));
    assert!(!simulator.contains(SourceFilter::Broker));
    assert_eq!(simulator.union(SourceFilter::Real), simulator);
}
