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
