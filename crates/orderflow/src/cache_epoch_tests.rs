use super::*;
use crate::HeatmapConfig;

/// Equal settings hash equal, on every run (the value is pinned), and a
/// change to any one of them moves the hash.
#[test]
fn equal_settings_hash_equal_and_a_change_moves_it() {
    let config = HeatmapConfig::default();
    assert_eq!(settings_hash(&config), settings_hash(&config.clone()));
    assert_eq!(settings_hash(&"abc"), 0xc6cf_8fb5_38aa_dbab, "fixed hasher");
    type Change = fn(&mut HeatmapConfig);
    let rows: [(&str, Change); 3] = [
        ("opacity", |config| config.opacity = 0.5),
        ("show_liquidity", |config| {
            config.show_liquidity = !config.show_liquidity
        }),
        ("lane window", |config| {
            config.live_lane.window = crate::LaneWindow::Fixed { ms: 1_234 };
        }),
    ];
    for (name, change) in rows {
        let mut changed = config.clone();
        change(&mut changed);
        assert_ne!(settings_hash(&config), settings_hash(&changed), "{name}");
    }
}
