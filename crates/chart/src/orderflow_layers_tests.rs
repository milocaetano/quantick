use super::*;
use quantick_layers::LayerSource;

#[test]
fn the_lines_draw_exactly_when_the_layer_reads_back_drawn() {
    let mut config = quantick_orderflow::HeatmapConfig {
        enabled: true,
        ..quantick_orderflow::HeatmapConfig::default()
    };
    assert!(
        bbo_lines_drawn(&config),
        "on by default while the book is captured"
    );
    config.enabled = false;
    assert!(
        !bbo_lines_drawn(&config),
        "no capture, no lines, as the readback says"
    );
    config.enabled = true;
    config.live_lane.bbo_lines = false;
    assert!(!bbo_lines_drawn(&config));
}

use OrderflowSwitch as S;

/// The switch of every order-flow layer, each layer with one of its own.
fn switches() -> Vec<OrderflowSwitch> {
    let mut switches = Vec::new();
    for layer in ChartLayer::ALL {
        if let LayerSource::Orderflow(switch) = layer.0.source {
            assert!(!switches.contains(&switch), "{} shares one", layer.id());
            switches.push(switch);
        }
    }
    assert!(!switches.is_empty());
    switches
}

fn captured() -> HeatmapConfig {
    HeatmapConfig {
        enabled: true,
        ..HeatmapConfig::default()
    }
}

#[test]
fn every_switch_reads_back_what_it_writes_and_nothing_else() {
    let switches = switches();
    for &switch in &switches {
        for on in [false, true] {
            let mut config = captured();
            write_switch(&mut config, switch, !on);
            let before = config.clone();
            write_switch(&mut config, switch, on);
            // Volume dots read on whatever is written.
            let reads = on || switch == S::OverlapMerge;
            assert_eq!(switch_on(&config, switch), reads, "{switch:?} written {on}");
            for &other in switches.iter().filter(|other| **other != switch) {
                assert_eq!(
                    switch_on(&config, other),
                    switch_on(&before, other),
                    "{switch:?} written {on} moved {other:?}"
                );
            }
        }
    }
}

#[test]
fn a_switch_written_without_capture_keeps_its_answer() {
    let mut config = HeatmapConfig::default();
    assert!(!config.enabled);
    for switch in [S::Depth, S::TapeDepth] {
        write_switch(&mut config, switch, false);
        assert!(!switch_on(&config, switch), "{switch:?} took off");
        write_switch(&mut config, switch, true);
        assert!(
            switch_on(&config, switch),
            "{switch:?} took on with no book"
        );
    }
    assert!(!config.depth_visible_anywhere(), "no book, nothing drawn");
}

#[test]
fn a_restored_tape_keeps_the_saved_share_a_switched_one_opens_at_the_default() {
    let mut config = captured();
    write_switch(&mut config, S::Tape, false);
    config.live_lane.width_share = 0.4;
    let mut restored = config.clone();
    restore_tape(&mut restored, true);
    assert!(switch_on(&restored, S::Tape));
    assert_eq!(restored.live_lane.width_share, 0.4, "a restore is no hand");
    write_switch(&mut config, S::Tape, true);
    assert!(switch_on(&config, S::Tape));
    assert_ne!(config.live_lane.width_share, 0.4, "a hand opens beside");
}
