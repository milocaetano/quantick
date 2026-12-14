use quantick_layers::{
    ChartLayer as L, LayerFacts, LayerRegistry, LayerSource, LayerState, OrderflowSwitch,
    SavedLayers, blocks,
};

#[test]
fn opening_visibility_is_not_an_undoable_change_and_cannot_claim_shared_or_preset_state() {
    use quantick_layers::VisibilityWrite;
    let mut state = LayerState::default();
    let facts = LayerFacts::default();
    let opening = state
        .initialize(L::Drawings, false, facts)
        .unwrap()
        .unwrap();
    assert_eq!(opening.source, LayerSource::Drawings);
    assert_eq!(opening.write, VisibilityWrite::Opening);
    assert!(!opening.visible);
    assert_eq!(
        state.set(L::Drawings, false).unwrap().unwrap().write,
        VisibilityWrite::Change
    );
    let grid = state.initialize(L::Grid, false, facts).unwrap().unwrap();
    assert_eq!(grid.source, LayerSource::Grid);
    assert_eq!(grid.write, VisibilityWrite::Opening);
    assert!(!grid.visible);
    assert_eq!(state.initialize(L::Heatmap, false, facts), Ok(None));
    assert_eq!(
        state.initialize(
            L::LaneMarks,
            false,
            LayerFacts {
                flow_pane: true,
                ..facts
            }
        ),
        Ok(None)
    );
    assert_eq!(state.initialize(L::Crosshair, false, facts), Ok(None));
    assert!(!state.requested(L::Crosshair));
}

#[test]
fn live_strip_eligibility_owns_source_policy_but_not_renderer_width() {
    let mut state = LayerState::default();
    state.set(L::LiveStrip, true).unwrap();
    let requested = state.requested(L::LiveStrip);
    for (book_capture, traded_volume, expected) in [
        (false, false, false),
        (true, false, true),
        (false, true, true),
        (true, true, true),
    ] {
        let facts = LayerFacts {
            flow_pane: true,
            book_capture,
            traded_volume,
            ..Default::default()
        };
        assert_eq!(
            LayerState::effective(L::LiveStrip, requested, facts),
            expected
        );
        assert!(!LayerState::effective(
            L::LiveStrip,
            requested,
            LayerFacts {
                flow_pane: false,
                ..facts
            }
        ));
    }
    assert!(
        state.requested(L::LiveStrip),
        "unavailability never erases the requested choice"
    );
}

#[test]
fn capability_reason_precedence_and_requested_depth_are_preserved() {
    let mut facts = LayerFacts::default();
    assert_eq!(
        LayerState::blocked(L::TapeHeatmap, facts),
        Some(blocks::WRONG_PANE)
    );
    facts.flow_pane = true;
    assert_eq!(
        LayerState::blocked(L::TapeHeatmap, facts),
        Some(blocks::TAPE_OFF)
    );
    facts.tape_on = true;
    assert_eq!(
        LayerState::blocked(L::TapeHeatmap, facts),
        Some(blocks::NO_BOOK)
    );
    facts.book_capture = true;
    assert_eq!(LayerState::blocked(L::TapeHeatmap, facts), None);
    assert!(!LayerState::visible(L::TapeHeatmap, true, facts));
    facts.capture_enabled = true;
    assert!(LayerState::visible(L::TapeHeatmap, true, facts));
}

#[test]
fn local_switches_and_external_effects_have_one_authority() {
    let mut state = LayerState::default();
    assert!(!state.requested(L::BackfillDivider));
    assert!(state.requested(L::Crosshair));
    assert_eq!(state.set(L::Crosshair, false).unwrap(), None);
    assert!(!state.requested(L::Crosshair));
    let effect = state.set(L::Heatmap, true).unwrap().unwrap();
    assert_eq!(
        effect.source,
        LayerSource::Orderflow(OrderflowSwitch::Depth)
    );
    assert!(effect.visible);
    assert_eq!(
        state.local_mask(),
        LayerState::default().local_mask() & !LayerRegistry::default().bit(L::Crosshair).unwrap()
    );
}

#[test]
fn switching_tabs_rebaselines_without_persisting_another_charts_opinion() {
    let mut saved = SavedLayers::default();
    assert_eq!(saved.observe(10, 12), None);
    assert_eq!(saved.observe(10, 14), Some(2));
    saved.record(14);
    assert_eq!(saved.observe(10, 14), None);
    assert_eq!(saved.observe(11, 0), None);
    assert_eq!(saved.observe(11, 1), Some(1));
}

#[test]
fn scope_and_persistence_filter_restores_without_overwriting_other_owners() {
    let facts = LayerFacts::default();
    assert!(LayerState::restorable(L::Grid, facts));
    assert!(!LayerState::restorable(L::Heatmap, facts));
    assert!(LayerState::restorable(L::Footprint, facts));
    assert!(!L::LaneMarks.persisted());
    assert_eq!(LayerRegistry::default().resolve("future_layer"), None);
}

#[test]
fn tape_only_reports_candle_layers_hidden_without_erasing_their_choices() {
    let ordinary = LayerFacts {
        flow_pane: true,
        tape_on: true,
        book_capture: true,
        traded_volume: true,
        capture_enabled: true,
        depth_visible: true,
        ..Default::default()
    };
    let tape = LayerFacts {
        tape_only: true,
        ..ordinary
    };
    for layer in [
        L::Footprint,
        L::Drawings,
        L::TradePaint,
        L::Heatmap,
        L::Bubbles,
    ] {
        assert!(LayerState::effective(layer, true, ordinary), "{layer:?}");
        assert!(
            LayerState::restorable(layer, tape),
            "the requested choice can still be restored"
        );
        assert!(
            !LayerState::effective(layer, true, tape),
            "{layer:?} is not painted in tape only"
        );
        assert_eq!(
            LayerState::blocked(layer, tape).map(|reason| reason.code),
            Some("candle_layer_hidden_in_tape_only")
        );
        assert!(
            LayerState::effective(layer, true, ordinary),
            "leaving the mode restores {layer:?}"
        );
    }
    for layer in [L::TapeBubbles, L::TapeHeatmap, L::FlowLegend] {
        assert!(
            LayerState::effective(layer, true, tape),
            "the tape keeps {layer:?}"
        );
        assert!(
            !LayerState::effective(layer, false, tape),
            "its own switch still applies"
        );
    }
}

/// Off the flow pane every order-flow layer says it is drawn elsewhere and
/// never shows, even with every source fact true; chrome layers stay offered.
#[test]
fn off_the_flow_pane_the_flow_layers_say_wrong_pane_and_chrome_stays_offered() {
    let facts = LayerFacts {
        flow_pane: false,
        tape_on: true,
        book_capture: true,
        traded_volume: true,
        capture_enabled: true,
        depth_visible: true,
        ..Default::default()
    };
    for layer in [
        L::Heatmap,
        L::Bubbles,
        L::LiveStrip,
        L::LaneMarks,
        L::DepthGaps,
    ] {
        assert_eq!(
            LayerState::blocked(layer, facts),
            Some(blocks::WRONG_PANE),
            "{}",
            layer.id()
        );
        assert!(!LayerState::visible(layer, true, facts), "{}", layer.id());
    }
    for layer in [L::Grid, L::LastPrice, L::Crosshair, L::Drawings] {
        assert_eq!(LayerState::blocked(layer, facts), None, "{}", layer.id());
    }
}

/// A flow pane on a source with neither book nor traded size names each
/// missing input by its own code.
#[test]
fn a_source_without_book_or_volume_blocks_each_flow_layer_with_its_own_code() {
    let facts = LayerFacts {
        flow_pane: true,
        ..Default::default()
    };
    for (layer, code) in [
        (L::Bubbles, "source_prints_no_traded_volume"),
        (L::Heatmap, "source_captures_no_order_book"),
        (
            L::LiveStrip,
            "source_publishes_neither_book_nor_traded_volume",
        ),
    ] {
        assert_eq!(
            LayerState::blocked(layer, facts).map(|block| block.code),
            Some(code),
            "{}",
            layer.id()
        );
    }
}
