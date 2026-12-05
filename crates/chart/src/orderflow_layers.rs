//! Each order-flow layer switch over its config, in one place: what it reads
//! ([`switch_on`]), what it writes ([`write_switch`], [`restore_tape`]), why
//! it is blocked and whether it draws ([`layer_facts`] and the blocks below),
//! and when a switch costs the drawn frame ([`drops_frame`]). The config's
//! owner commits every write through its [`quantick_orderflow::ConfigDoor`].
use quantick_layers::{ChartLayer, LayerBlock, LayerFacts, LayerState, OrderflowSwitch};
use quantick_orderflow::HeatmapConfig;

/// Whether `switch` stands on for `config`: the field [`write_switch`] writes.
#[must_use]
pub fn switch_on(config: &HeatmapConfig, switch: OrderflowSwitch) -> bool {
    match switch {
        OrderflowSwitch::Tape => config.lane_enabled(),
        OrderflowSwitch::TapeDepth => config.live_lane.show_depth,
        OrderflowSwitch::TapeBubbles => config.lane_aggressions_visible(),
        OrderflowSwitch::Depth => config.show_depth,
        OrderflowSwitch::Bubbles => config.show_aggressions,
        OrderflowSwitch::Marks => config.live_lane.show_marks,
        OrderflowSwitch::Legend => config.show_legend,
        OrderflowSwitch::Gaps => config.show_gaps,
        OrderflowSwitch::OverlapMerge => config.volume_dots.enabled,
        OrderflowSwitch::TapeOnly => config.live_lane.tape_only,
        // The request: whether the pane builds the native tape is
        // `HeatmapConfig::native_tape`, and the layer policy says why not.
        OrderflowSwitch::NativeTape => config.live_lane.native_tape,
        OrderflowSwitch::BboLines => config.live_lane.bbo_lines,
    }
}

/// Move `switch` to `on` in `config`, as its toolbar, menu and call do.
///
/// Every switch writes its raw field, whatever capture lets through it: the
/// depth switches compare against the switch, not what is drawn, or a source
/// with no book would swallow "off" and spring the layer back when one
/// arrived. The tape and tape-only switches go through the lane's own doors
/// ([`quantick_orderflow::LiveLaneStyle::set_enabled`], `set_tape_only`).
pub fn write_switch(config: &mut HeatmapConfig, switch: OrderflowSwitch, on: bool) {
    match switch {
        OrderflowSwitch::Tape => _ = config.live_lane.set_enabled(on),
        OrderflowSwitch::TapeDepth => config.live_lane.show_depth = on,
        OrderflowSwitch::TapeBubbles => {
            if config.lane_aggressions_visible() != on {
                config.live_lane.show_aggressions = on;
            }
        }
        OrderflowSwitch::Depth => config.show_depth = on,
        OrderflowSwitch::Bubbles => config.show_aggressions = on,
        OrderflowSwitch::Marks => config.live_lane.show_marks = on,
        OrderflowSwitch::Legend => config.show_legend = on,
        OrderflowSwitch::Gaps => config.show_gaps = on,
        OrderflowSwitch::OverlapMerge => config.volume_dots.enabled = on,
        OrderflowSwitch::TapeOnly => _ = config.live_lane.set_tape_only(on),
        OrderflowSwitch::NativeTape => config.live_lane.native_tape = on,
        OrderflowSwitch::BboLines => config.live_lane.bbo_lines = on,
    }
}

/// Put a saved tape switch back, as a restore does: no hand moved it, so the
/// saved share and the market's hold stay
/// ([`quantick_orderflow::LiveLaneStyle::restore_enabled`]).
pub fn restore_tape(config: &mut HeatmapConfig, on: bool) {
    config.live_lane.restore_enabled(on);
}

/// Whether the change from `before` to `after` drops the drawn depth frame at
/// once: a depth or tape switch moved and no pane draws depth any more. Keyed
/// on the switches, not on depth going undrawn, so a market hold folding the
/// tape or another setting leaves the frame for the worker to replace.
#[must_use]
pub fn drops_frame(before: &HeatmapConfig, after: &HeatmapConfig) -> bool {
    let switches = |config: &HeatmapConfig| {
        let lane = &config.live_lane;
        (lane.enabled, config.show_depth, lane.show_depth)
    };
    switches(before) != switches(after) && !after.depth_visible_anywhere()
}

/// The layer policy's facts `config` holds, one reading for the layer
/// call, the menu and the settings box; the pane adds its own.
pub fn layer_facts(config: &HeatmapConfig) -> LayerFacts {
    LayerFacts {
        flow_pane: true,
        tape_on: config.lane_enabled(),
        tape_only: config.tape_only(),
        native_tape: config.native_tape(),
        volume_dots: config.volume_dots.enabled,
        capture_enabled: config.enabled,
        depth_visible: config.depth_visible(),
        ..LayerFacts::default()
    }
}
/// Why the native tape switch cannot move for `config`, as the layer call says.
pub fn native_tape_block(config: &HeatmapConfig) -> Option<LayerBlock> {
    LayerState::blocked(ChartLayer::NativeTape, layer_facts(config))
}
/// Why the best bid/ask lines switch cannot move for `config`.
pub fn bbo_lines_block(config: &HeatmapConfig) -> Option<LayerBlock> {
    LayerState::blocked(ChartLayer::TapeBboLines, layer_facts(config))
}
/// Whether the best bid/ask lines draw for `config`, as the layer call reads back.
pub fn bbo_lines_drawn(config: &HeatmapConfig) -> bool {
    let layer = ChartLayer::TapeBboLines;
    LayerState::effective(layer, config.live_lane.bbo_lines, layer_facts(config))
}

#[cfg(test)]
mod tests {
    use super::*;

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
    const SWITCHES: [OrderflowSwitch; 12] = [
        S::Tape,
        S::TapeDepth,
        S::TapeBubbles,
        S::Depth,
        S::Bubbles,
        S::Marks,
        S::Legend,
        S::Gaps,
        S::OverlapMerge,
        S::TapeOnly,
        S::NativeTape,
        S::BboLines,
    ];

    fn captured() -> HeatmapConfig {
        HeatmapConfig {
            enabled: true,
            ..HeatmapConfig::default()
        }
    }

    #[test]
    fn every_switch_reads_back_what_it_writes_and_nothing_else() {
        for switch in SWITCHES {
            for on in [false, true] {
                let mut config = captured();
                write_switch(&mut config, switch, !on);
                let before = config.clone();
                write_switch(&mut config, switch, on);
                assert_eq!(switch_on(&config, switch), on, "{switch:?} written {on}");
                for other in SWITCHES.into_iter().filter(|other| *other != switch) {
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

    #[test]
    fn a_frame_drops_only_when_a_switch_leaves_no_depth_drawn() {
        type Change = fn(&mut HeatmapConfig);
        // (row, depth drawn on both sides before, change, drops)
        let cases: [(&str, bool, Change, bool); 9] = [
            (
                "candle depth off, tape depth on",
                true,
                |c| write_switch(c, S::Depth, false),
                false,
            ),
            (
                "both depth switches off",
                true,
                |c| {
                    write_switch(c, S::Depth, false);
                    write_switch(c, S::TapeDepth, false);
                },
                true,
            ),
            (
                "tape off with only its depth on",
                true,
                |c| {
                    write_switch(c, S::Depth, false);
                    write_switch(c, S::Tape, false);
                },
                true,
            ),
            (
                "a non-depth switch",
                true,
                |c| write_switch(c, S::Bubbles, false),
                false,
            ),
            (
                "market hold, depth drawn",
                true,
                |c| c.live_lane.market_hold.held = true,
                false,
            ),
            (
                "market hold, no depth drawn",
                false,
                |c| c.live_lane.market_hold.held = true,
                false,
            ),
            (
                "lane share, no depth drawn",
                false,
                |c| c.live_lane.width_share = 0.3,
                false,
            ),
            (
                "tape off, no depth drawn",
                false,
                |c| write_switch(c, S::Tape, false),
                true,
            ),
            (
                "candle depth on",
                false,
                |c| write_switch(c, S::Depth, true),
                false,
            ),
        ];
        for (name, drawn, change, drops) in cases {
            let mut before = captured();
            write_switch(&mut before, S::Tape, true);
            write_switch(&mut before, S::Depth, drawn);
            write_switch(&mut before, S::TapeDepth, drawn);
            let mut after = before.clone();
            change(&mut after);
            assert_eq!(drops_frame(&before, &after), drops, "{name}");
        }
    }
}
