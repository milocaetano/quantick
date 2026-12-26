//! One display switch, named once, for a test that needs any on/off setting.
use super::HeatmapConfig;

/// Declared after `retention_ms`; `reset_l2_visuals` puts it back.
fn switch(config: &mut HeatmapConfig) -> &mut bool {
    &mut config.show_gaps
}

pub fn a_switch(config: &HeatmapConfig) -> bool {
    *switch(&mut config.clone())
}

pub fn flip_a_switch(config: &mut HeatmapConfig) {
    *switch(config) ^= true;
}
