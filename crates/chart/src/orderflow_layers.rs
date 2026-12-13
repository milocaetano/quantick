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
#[path = "orderflow_layers_tests.rs"]
mod orderflow_layers_tests;
