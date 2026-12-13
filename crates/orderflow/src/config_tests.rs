use super::*;

/// Volume dots have a full-size quantity of their own, 20 000 contracts by
/// default, kept to a range a dot can be drawn against.
#[test]
fn volume_dots_have_their_own_bounded_scale() {
    let config = HeatmapConfig::default();
    assert!(!config.volume_dots.enabled);
    assert_eq!(
        config.volume_dots.full_quantity,
        DEFAULT_VOLUME_DOT_FULL_QUANTITY
    );
    assert_eq!(DEFAULT_VOLUME_DOT_FULL_QUANTITY, 20_000.0);
    for (asked, kept) in [
        (0.0, 1.0),
        (-5.0, 1.0),
        (f64::NAN, DEFAULT_VOLUME_DOT_FULL_QUANTITY),
        (f64::INFINITY, DEFAULT_VOLUME_DOT_FULL_QUANTITY),
        (1e12, 10_000_000.0),
        (250.0, 250.0),
    ] {
        let mut config = HeatmapConfig::default();
        config.volume_dots.full_quantity = asked;
        assert_eq!(
            config.sanitized().volume_dots.full_quantity,
            kept,
            "{asked}"
        );
    }
}

#[test]
fn defaults_are_off_and_bounded() {
    let config = HeatmapConfig::default();
    assert!(!config.enabled);
    assert_eq!(config.retention_ms, DEFAULT_RETENTION_MS);
    assert!(config.price_grouping > Decimal::ZERO);
    assert_eq!(
        config.display_grouping,
        DisplayGrouping::Adaptive {
            target_rows: DEFAULT_ADAPTIVE_ROWS
        }
    );
    assert!((0.0..=1.0).contains(&config.opacity));
    assert!(config.gamma > 0.0);
    assert!(!config.show_aggressions);
    // The candles open clean; the tape does not. Its whole job is the book
    // and the prints landing into it, so it opens with both — and that is
    // what holds the aggression pipeline open from the first frame, where
    // a fresh config used to be wholly inert.
    assert!(config.lane_enabled());
    assert!(config.lane_aggressions_drawn());
    assert!(config.any_layer_enabled());
    assert!(
        !HeatmapConfig {
            live_lane: LiveLaneStyle {
                enabled: false,
                ..LiveLaneStyle::default()
            },
            ..HeatmapConfig::default()
        }
        .any_layer_enabled(),
        "and with the tape off there is nothing left asking for a projection"
    );
    assert_eq!(config.bubble_cluster_ms, DEFAULT_BUBBLE_CLUSTER_MS);
    assert_eq!(config.bubble_dust_merge_ms, DEFAULT_BUBBLE_DUST_MERGE_MS);
    // Summarizing a closed bar throws away the intra-bar detail on
    // purpose, so nobody gets it without asking.
    assert!(!config.bubble_candle_summary);
    // The lane still inherits every *bubble* decision history makes —
    // clustering, radii, regions — and only its own visibility is its own.
    assert_eq!(config.live_lane, LiveLaneStyle::default());
    assert_eq!(config.live_lane.cluster_ms, None);
    assert_eq!(
        config
            .live_lane
            .effective_cluster_ms(config.bubble_cluster_ms, 8_000),
        DEFAULT_BUBBLE_CLUSTER_MS
    );
    assert_eq!(
        config.live_lane.scaled_radii(&config.bubbles),
        (config.bubbles.min_radius, config.bubbles.max_radius)
    );
    assert!(
        !config.bubbles.hollow_small_buys,
        "a small print keeps its fill; side is carried by luminance and the nudge"
    );
    assert_eq!(config.bubbles.opacity, DEFAULT_BUBBLE_OPACITY);
    assert_eq!(config.bubbles.max_radius, DEFAULT_BUBBLE_MAX_RADIUS);
    // Every visual layer defaults to on: gaining per-layer switches must
    // change no pixels until someone actually flips one. The depth map
    // still draws nothing here, because nothing is being recorded yet —
    // recording and drawing are separate questions.
    assert!(config.show_depth);
    assert!(!config.depth_visible());
    assert!(config.show_liquidity);
    assert!(config.show_buy_aggressions);
    assert!(config.show_sell_aggressions);
    assert!(config.show_aligned_depletion);
    assert!(config.show_unattributed_reductions);
    assert!(config.show_gaps);
    assert!(config.liquidity_events_enabled());
    assert_eq!(
        config.liquidity_correlation_ms,
        DEFAULT_LIQUIDITY_CORRELATION_MS
    );
    assert!(config.show_legend);
    assert!(config.show_status_badge);
    assert_eq!(config.palette, theme::PaletteChoice::Inherited);
    assert_eq!(config.max_visible_cells, 12_000);
    assert_eq!(config.max_aggression_primitives, 700);
}

#[test]
fn sanitizes_invalid_values_without_enabling_the_feature() {
    let mut config = HeatmapConfig {
        enabled: false,
        retention_ms: i64::MAX,
        price_grouping: Decimal::ZERO,
        display_grouping: DisplayGrouping::Multiple(0),
        opacity: f32::NAN,
        gamma: -1.0,
        bubble_cluster_ms: i64::MAX,
        bubble_dust_merge_ms: i64::MAX,
        bubbles: BubbleStyle {
            opacity: f32::NAN,
            max_radius: 900.0,
            ..BubbleStyle::default()
        },
        live_lane: LiveLaneStyle {
            width_share: f32::NAN,
            window: LaneWindow::Auto { zoom: 900.0 },
            cluster_ms: Some(i64::MIN),
            radius_scale: 900.0,
            show_marks: true,
            enabled: true,
            show_depth: true,
            show_aggressions: true,
            native_tape: false,
            depth_time_averaging: false,
            forward_book_preview: false,
            bbo_lines: true,
            stable_size: false,
            tape_only: false,
            fold_market_closed: true,
            market_hold: MarketHold::default(),
            old_tape_fold: OldTapeFold::default(),
            drag_close: None,
        },
        liquidity_correlation_ms: i64::MIN,
        max_history_runs: 0,
        max_history_bytes: 0,
        max_aggressions: 0,
        max_visible_cells: 0,
        max_aggression_primitives: 0,
        intensity_mode: IntensityMode::Fixed(Decimal::ZERO),
        ..HeatmapConfig::default()
    };

    assert!(config.sanitize());
    assert!(!config.enabled);
    assert_eq!(config.retention_ms, MAX_RETENTION_MS);
    assert_eq!(config.price_grouping, Decimal::new(1, 2));
    assert_eq!(config.display_grouping, DisplayGrouping::Multiple(1));
    assert_eq!(config.opacity, 0.9);
    assert_eq!(config.gamma, 1.0);
    assert_eq!(config.bubble_cluster_ms, MAX_BUBBLE_CLUSTER_MS);
    assert_eq!(config.bubble_dust_merge_ms, MAX_BUBBLE_DUST_MERGE_MS);
    assert_eq!(config.bubbles.opacity, DEFAULT_BUBBLE_OPACITY);
    assert_eq!(config.bubbles.max_radius, MAX_BUBBLE_MAX_RADIUS);
    assert_eq!(config.live_lane.width_share, DEFAULT_LIVE_LANE_SHARE);
    assert_eq!(
        config.live_lane.window,
        LaneWindow::Auto {
            zoom: MAX_LIVE_LANE_ZOOM
        }
    );
    assert_eq!(config.live_lane.cluster_ms, Some(0));
    assert_eq!(config.live_lane.radius_scale, MAX_LIVE_LANE_RADIUS_SCALE);
    assert_eq!(config.liquidity_correlation_ms, 0);
    assert_eq!(config.max_history_runs, 1);
    assert_eq!(config.max_history_bytes, 1_024);
    assert_eq!(config.max_aggressions, 1);
    assert_eq!(config.max_visible_cells, 1);
    assert_eq!(config.max_aggression_primitives, 1);
    assert_eq!(config.intensity_mode, IntensityMode::VisibleP99);
}

/// The two panes are switched apart, and neither switch may starve the
/// other pane of the projection that feeds it.
#[test]
fn hiding_a_layer_on_one_pane_leaves_the_other_drawing_and_fed() {
    let mut config = HeatmapConfig {
        enabled: true,
        show_depth: true,
        show_aggressions: true,
        ..HeatmapConfig::default()
    };
    // Two switches, two panes, and the tape's are on out of the box.
    assert!(config.depth_visible() && config.lane_depth_drawn());
    assert!(config.show_aggressions && config.lane_aggressions_drawn());

    // The candles go quiet; the tape was never asked anything and keeps
    // both layers.
    config.show_depth = false;
    config.show_aggressions = false;
    assert!(!config.depth_visible(), "the candles are clear");
    assert!(config.lane_depth_drawn(), "the tape still has the book");
    assert!(config.lane_aggressions_drawn(), "and the prints");
    assert!(
        config.any_layer_enabled(),
        "a tape nobody switched off may not lose the projection that feeds it"
    );

    // The other way round: the tape is cleared, the candles keep drawing.
    config.show_depth = true;
    config.live_lane.show_depth = false;
    config.live_lane.show_aggressions = false;
    assert!(config.depth_visible() && !config.lane_depth_drawn());
    assert!(config.any_layer_enabled());

    // Only with every pane's every layer off does the pipeline stand down
    // — and a surface that is not a layer can still hold it open. The
    // tape's best bid/ask lines are a layer too: on, they keep it up.
    config.show_depth = false;
    assert!(config.any_layer_enabled(), "the tape's lines still draw");
    config.live_lane.bbo_lines = false;
    assert!(!config.any_layer_enabled());
    config.projection_demand = true;
    assert!(config.any_layer_enabled());

    // Capture still gates the map on both panes: a map with nothing
    // recorded behind it is not a map anywhere.
    config.projection_demand = false;
    config.enabled = false;
    config.show_depth = true;
    config.live_lane.show_depth = true;
    assert!(!config.depth_visible() && !config.lane_depth_drawn());
}

/// The tape's own switch is a gate over what it draws, never an eraser of
/// what it was set to draw.
#[test]
fn taking_the_tape_off_the_canvas_reserves_nothing_and_forgets_nothing() {
    let mut config = HeatmapConfig {
        enabled: true,
        show_depth: false,
        show_aggressions: false,
        ..HeatmapConfig::default()
    };
    assert!(config.lane_enabled(), "a fresh tape is on the canvas");
    assert!(
        config.lane_depth_drawn() && config.lane_aggressions_drawn(),
        "with the book and the prints, whatever the candles are showing"
    );
    assert!(
        config.any_layer_enabled(),
        "so the projection runs for the tape alone"
    );
    assert!(config.live_lane.resolved_width_px(1_000.0) > 0.0);

    config.live_lane.enabled = false;
    assert!(
        !config.lane_depth_drawn() && !config.lane_aggressions_drawn(),
        "nothing reaches a canvas with no tape on it"
    );
    assert!(
        !config.any_layer_enabled(),
        "and nothing is projected on its account"
    );
    assert_eq!(
        config.live_lane.resolved_width_px(1_000.0),
        0.0,
        "the band is not reserved: the candles take the whole canvas"
    );
    assert!(
        config.lane_depth_visible() && config.lane_aggressions_visible(),
        "the switches themselves are untouched"
    );

    config.live_lane.enabled = true;
    assert!(
        config.lane_depth_drawn() && config.lane_aggressions_drawn(),
        "so switching the tape back on returns the tape that was switched off"
    );
}

/// Processing and presentation are two questions. The native tape decides
/// how the tape is built; tape only decides whether the candles give the
/// whole pane to it. Beside the candles the book still reaches them, and
/// only the candle-slot marks go, because the native tape keys every print
/// on its own execution time and price.
#[test]
fn the_native_tape_is_processing_and_tape_only_is_presentation() {
    let mut config = HeatmapConfig::default();
    assert!(!config.native_tape() && !config.tape_only());

    // The native tape is drawn in execution-coordinate volume dots.
    config.volume_dots.enabled = true;
    config.live_lane.native_tape = true;
    assert!(config.native_tape(), "beside the candles");
    assert!(!config.tape_only(), "the candles stay on the pane");
    let style = theme::OrderflowRenderStyle::from_config(&config, [0, 0, 0, 255]);
    assert!(
        !style.aggression_layer,
        "the native tape makes no candle-slot marks"
    );
    assert_eq!(
        style.depth_layer,
        config.depth_visible(),
        "the book still reaches the candles beside the tape"
    );
    assert!(style.lane_aggression_layer);

    config.live_lane.native_tape = false;
    config.live_lane.tape_only = true;
    assert!(config.native_tape(), "tape only is always the native tape");
    assert!(config.tape_only());
    let style = theme::OrderflowRenderStyle::from_config(&config, [0, 0, 0, 255]);
    assert!(!style.aggression_layer && !style.depth_layer);

    config.live_lane.native_tape = true;
    config.live_lane.enabled = false;
    assert!(
        !config.native_tape() && !config.tape_only(),
        "with the tape off the original chart returns"
    );
}

/// The native tape is a tape of execution-coordinate volume dots. Asked
/// for without them there is no such tape to build, so nothing about the
/// pane changes: the ordinary lane, its clock, and the candle bubbles it
/// always had. Tape only keeps drawing what it drew, dots or not.
#[test]
fn the_native_switch_without_volume_dots_leaves_the_ordinary_lane() {
    let mut config = HeatmapConfig::default();
    config.live_lane.native_tape = true;
    assert!(!config.volume_dots.enabled);
    assert!(!config.native_tape(), "no execution tape to build");
    let style = theme::OrderflowRenderStyle::from_config(&config, [0, 0, 0, 255]);
    assert_eq!(
        style.aggression_layer, config.show_aggressions,
        "the candles keep their bubbles"
    );

    config.live_lane.native_tape = false;
    config.live_lane.tape_only = true;
    assert!(
        config.native_tape(),
        "tape only is the native tape, dots or not"
    );
    let style = theme::OrderflowRenderStyle::from_config(&config, [0, 0, 0, 255]);
    assert!(!style.aggression_layer);
}

#[test]
fn each_visual_layer_switches_on_its_own() {
    let bubbles_only = HeatmapConfig {
        show_aggressions: true,
        ..HeatmapConfig::default()
    };
    assert!(!bubbles_only.enabled);
    assert!(bubbles_only.any_layer_enabled());

    let depth_only = HeatmapConfig {
        enabled: true,
        ..HeatmapConfig::default()
    };
    assert!(!depth_only.show_aggressions);
    assert!(depth_only.any_layer_enabled());
}

#[test]
fn clamps_opacity_gamma_and_retention() {
    let high = HeatmapConfig {
        retention_ms: i64::MIN,
        opacity: 7.0,
        gamma: 99.0,
        ..HeatmapConfig::default()
    }
    .sanitized();
    assert_eq!(high.retention_ms, MIN_RETENTION_MS);
    assert_eq!(high.opacity, 1.0);
    assert_eq!(high.gamma, 5.0);

    let low = HeatmapConfig {
        gamma: 0.001,
        ..HeatmapConfig::default()
    }
    .sanitized();
    assert_eq!(low.gamma, 0.1);
}

#[test]
fn a_positive_fixed_scale_survives_sanitization() {
    let config = HeatmapConfig {
        intensity_mode: IntensityMode::Fixed(Decimal::from(25)),
        ..HeatmapConfig::default()
    }
    .sanitized();
    assert_eq!(
        config.intensity_mode,
        IntensityMode::Fixed(Decimal::from(25))
    );
}

#[test]
fn sanitizing_the_heatmap_config_also_sanitizes_its_bubbles() {
    let config = HeatmapConfig {
        bubbles: BubbleStyle {
            opacity: f32::NAN,
            ..BubbleStyle::default()
        },
        ..HeatmapConfig::default()
    }
    .sanitized();
    assert_eq!(config.bubbles.opacity, DEFAULT_BUBBLE_OPACITY);
}

#[test]
fn sanitizes_adaptive_rows_and_temporal_windows() {
    let zero_rows = HeatmapConfig {
        display_grouping: DisplayGrouping::Adaptive { target_rows: 0 },
        bubble_cluster_ms: -5,
        bubble_dust_merge_ms: -1,
        liquidity_correlation_ms: i64::MAX,
        ..HeatmapConfig::default()
    }
    .sanitized();
    assert_eq!(zero_rows.display_grouping, DisplayGrouping::default());
    assert_eq!(zero_rows.bubble_cluster_ms, 0);
    assert_eq!(zero_rows.bubble_dust_merge_ms, 0);
    assert_eq!(
        zero_rows.liquidity_correlation_ms,
        MAX_LIQUIDITY_CORRELATION_MS
    );

    let bounded_rows = HeatmapConfig {
        display_grouping: DisplayGrouping::Adaptive {
            target_rows: u32::MAX,
        },
        ..HeatmapConfig::default()
    }
    .sanitized();
    assert_eq!(
        bounded_rows.display_grouping,
        DisplayGrouping::Adaptive {
            target_rows: MAX_ADAPTIVE_ROWS
        }
    );
}

#[test]
fn the_opening_scale_preference_reports_only_a_real_change() {
    let mut config = HeatmapConfig::default();
    assert!(!config.set_ignore_opening_burst_in_scale(false));
    assert!(config.set_ignore_opening_burst_in_scale(true));
    assert!(config.volume_dots.ignore_opening_burst_in_scale);
    assert!(!config.set_ignore_opening_burst_in_scale(true));
}

#[test]
fn only_a_native_tape_of_volume_dots_draws_prints_immediately() {
    let mut config = HeatmapConfig::default();
    config.live_lane.enabled = true;
    config.live_lane.tape_only = true;
    assert!(!config.immediate_tape(), "tape only without volume dots");
    config.volume_dots.enabled = true;
    assert!(config.immediate_tape());
    config.live_lane.enabled = false;
    assert!(!config.immediate_tape(), "no tape on the canvas");
}

#[test]
fn each_visual_reset_keeps_the_other_layer_and_the_panes_mode() {
    let mut edited = HeatmapConfig::default();
    edited.enabled = true;
    edited.show_legend = !edited.show_legend;
    edited.opacity = 0.3;
    edited.bubble_cluster_ms += 100;
    edited.volume_dots.enabled = true;
    edited.live_lane.tape_only = true;
    edited.live_lane.show_marks = !edited.live_lane.show_marks;

    let mut l2 = edited.clone();
    l2.reset_l2_visuals();
    assert_eq!(l2.show_legend, HeatmapConfig::default().show_legend);
    assert_eq!(l2.opacity, HeatmapConfig::default().opacity);
    assert!(l2.enabled, "capture stays");
    assert_eq!(l2.bubble_cluster_ms, edited.bubble_cluster_ms);
    assert_eq!(l2.volume_dots, edited.volume_dots);
    assert_eq!(l2.live_lane, edited.live_lane);

    let mut bubbles = edited.clone();
    bubbles.reset_bubble_visuals();
    let defaults = HeatmapConfig::default();
    assert_eq!(bubbles.bubble_cluster_ms, defaults.bubble_cluster_ms);
    assert_eq!(bubbles.volume_dots, defaults.volume_dots);
    assert_eq!(bubbles.live_lane.show_marks, defaults.live_lane.show_marks);
    assert!(bubbles.live_lane.tape_only, "the pane's mode stays");
    assert_eq!(bubbles.opacity, edited.opacity, "the depth map stays");
    assert_eq!(bubbles.show_legend, edited.show_legend);
}
