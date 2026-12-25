//! Capture toggles, restarts and configuration changes applied to the engine.
use rust_decimal::Decimal;

use super::{BookEngine, CaptureStatus};
use crate::HeatmapConfig;
use crate::rebuild_cause::{ConfigField, Invalidation};

impl BookEngine {
    /// Commit a capture toggle only after its feed command was accepted.
    pub fn set_enabled(&mut self, enabled: bool, generation_floor: u64) {
        if self.config.enabled == enabled {
            return;
        }
        if !enabled {
            self.mark_gap_at_latest("capture_disabled");
        }
        self.config.enabled = enabled;
        // The map going off may stop the prints its drops are labelled from.
        self.sync_print_record();
        self.generation_floor = generation_floor;
        self.latest_arrival_latency_ms = None;
        self.invalidate_projection(Invalidation::Capture);
        if !enabled {
            self.drop_frames();
        }
        self.status = if enabled {
            CaptureStatus::Connecting
        } else {
            CaptureStatus::Disabled
        };
        self.apply_non_grouping_config();
        self.config_revision = self.config_revision.saturating_add(1);
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "HEATMAP_CAPTURE_CHANGED",
            symbol = self.symbol.as_str(),
            enabled,
            generation_floor,
            config_revision = self.config_revision,
            action = if enabled { "start_capture" } else { "stop_capture" },
            "book heatmap capture changed"
        );
    }

    /// Mark the existing generation discontinuous before the feed is restarted.
    pub fn prepare_restart(&mut self, generation_floor: u64, reason: &'static str) {
        self.mark_gap_at_latest(reason);
        self.generation_floor = generation_floor;
        self.latest_arrival_latency_ms = None;
        self.status = CaptureStatus::Connecting;
        self.invalidate_projection(Invalidation::Restart);
    }

    /// Apply every setting except the capture bucket and the enabled flag.
    ///
    /// The engine owns `price_grouping` (auto-base can rewrite it from live data), so a
    /// UI config update must never carry a stale bucket back in. Grouping changes use
    /// [`apply_grouping_now`](Self::apply_grouping_now) or
    /// [`accept_grouping_restart`](Self::accept_grouping_restart).
    pub fn apply_visual_config(&mut self, mut config: HeatmapConfig) {
        config.price_grouping = self.config.price_grouping;
        config.enabled = self.config.enabled;
        config.sanitize();
        let Some(changed) = ConfigField::changed(&self.config, &config) else {
            return;
        };
        let records = self.config.records_prints();
        if changed.code() == "script_demand" {
            // Compared last, so nothing else changed: no frame reads it.
            self.config = config;
        } else {
            self.apply_changed_visual_config(config, changed);
        }
        if records && !self.config.records_prints() {
            self.sync_print_record();
        }
    }

    fn apply_changed_visual_config(&mut self, config: HeatmapConfig, changed: ConfigField) {
        if config.same_tape_settings(&self.config) {
            // Tick appearance is read by its painter. Keep the tape seal's
            // revision and retained projection: none of their inputs changed.
            self.config = config;
            return;
        }
        if config.same_but_tape_navigation(&self.config) {
            // A wheel notch or a divider drag over the tape. The settled half
            // is keyed on the seam, never the lane's edge, and a held past
            // tape decides itself whether it still fits the window
            // (`PastTape::reused_at`), so both stay; the live half's key holds
            // the settings, so it rebuilds on the new window. Two inputs still
            // move: without volume dots the candles fold to the budget the
            // divider splits, and a window change regroups a tape that is not
            // native.
            let refolds = !config.volume_dots.enabled
                && config.live_lane.budget_share() != self.config.live_lane.budget_share();
            let regroups = !config.same_tape_grouping(&self.config);
            self.config = config;
            self.apply_non_grouping_config();
            if refolds {
                self.invalidate_projection(Invalidation::Config(changed));
            }
            if regroups {
                self.log_config_changed(false, "tape_navigation", changed.code());
            }
            return;
        }
        if config.same_tape_grouping(&self.config) {
            self.stop_held_fold();
        } else {
            // Its marks and rows answer other settings: none of it may stay.
            self.release_held();
        }
        self.config = config;
        self.invalidate_projection(Invalidation::Config(changed));
        if !self.config.any_layer_enabled() {
            // Nothing left to draw: release the frame instead of publishing a stale one.
            self.drop_frames();
            self.release_held();
        }
        self.apply_non_grouping_config();
        self.log_config_changed(false, "reproject", changed.code());
    }

    /// Change the capture bucket immediately (capture disabled or empty
    /// history): retained runs cannot be reinterpreted, so history resets.
    pub fn apply_grouping_now(&mut self, grouping: Decimal) {
        if grouping == self.config.price_grouping {
            return;
        }
        self.auto_base = false;
        match self.history.reset_price_grouping(grouping) {
            Ok(reset) => {
                self.config.price_grouping = grouping;
                self.invalidate_projection(Invalidation::Grouping);
                self.drop_frames();
                tracing::info!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "HEATMAP_GROUPING_RESET",
                    symbol = self.symbol.as_str(),
                    previous_grouping = %reset.previous,
                    current_grouping = %reset.current,
                    dropped_runs = reset.dropped_runs,
                    dropped_aggressions = reset.dropped_aggressions,
                    action = "apply_while_capture_disabled",
                    "base price grouping changed; historical runs were reset honestly"
                );
                self.apply_non_grouping_config();
                self.log_config_changed(true, "reproject", "price_grouping");
            }
            Err(error) => {
                self.log_history_error(
                    "grouping_reset",
                    self.latest_generation.unwrap_or(0),
                    &error,
                );
            }
        }
    }

    /// Commit a staged base-grouping change after the feed accepted its
    /// restart command. Until this point the old history remained fully usable.
    pub fn accept_grouping_restart(&mut self, grouping: Decimal, generation_floor: u64) {
        self.auto_base = false;
        match self.history.reset_price_grouping(grouping) {
            Ok(reset) => {
                self.config.price_grouping = grouping;
                self.drop_frames();
                tracing::info!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "HEATMAP_GROUPING_RESET",
                    symbol = self.symbol.as_str(),
                    previous_grouping = %reset.previous,
                    current_grouping = %reset.current,
                    dropped_runs = reset.dropped_runs,
                    dropped_aggressions = reset.dropped_aggressions,
                    action = "restart_capture",
                    "accepted capture restart; base grouping and retained L2 history were reset"
                );
                self.log_config_changed(true, "request_capture_restart", "price_grouping");
            }
            Err(error) => {
                self.log_history_error(
                    "grouping_reset",
                    self.latest_generation.unwrap_or(0),
                    &error,
                );
            }
        }
        self.apply_non_grouping_config();
        self.prepare_restart(generation_floor, "configuration_restart");
    }

    /// `changed` is the [`ConfigField`] code of the first field the change touched.
    fn log_config_changed(
        &mut self,
        capture_grouping_changed: bool,
        action: &'static str,
        changed: &'static str,
    ) {
        self.config_revision = self.config_revision.saturating_add(1);
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "HEATMAP_CONFIG_CHANGED",
            symbol = self.symbol.as_str(),
            config_revision = self.config_revision,
            changed_field = changed,
            enabled = self.config.enabled,
            retention_ms = self.config.retention_ms,
            price_grouping = %self.config.price_grouping,
            display_grouping = ?self.config.display_grouping,
            opacity = self.config.opacity,
            gamma = self.config.gamma,
            show_aggressions = self.config.show_aggressions,
            bubble_cluster_ms = self.config.bubble_cluster_ms,
            show_liquidity = self.config.show_liquidity,
            show_buy_aggressions = self.config.show_buy_aggressions,
            show_sell_aggressions = self.config.show_sell_aggressions,
            show_aligned_depletion = self.config.show_aligned_depletion,
            show_unattributed_reductions = self.config.show_unattributed_reductions,
            show_gaps = self.config.show_gaps,
            liquidity_correlation_ms = self.config.liquidity_correlation_ms,
            theme = ?self.config.palette,
            capture_grouping_changed,
            action,
            "heatmap configuration changed"
        );
    }

    fn apply_non_grouping_config(&mut self) {
        if let Err(error) = self
            .history
            .update_config(super::price_rows::history_config(&self.config))
        {
            self.log_history_error("config_update", self.latest_generation.unwrap_or(0), &error);
        }
    }
}
