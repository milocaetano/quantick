#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The wire's error codes and the identifiers a client keys on, pinned as the
//! strings they are today. A client matches these by value, so a rename is a
//! breaking change: it fails here, and the test is the place a deliberate
//! one is signed.

use std::collections::BTreeSet;

use quantick_control_wire as wire;

/// The error codes a wire family's refusals carry, and the reason a family
/// says it is unavailable.
const ERROR_CODES: &[(&str, &str)] = &[
    (
        wire::market_palette::CATALOG_WRITE_FAILED_CODE,
        "catalog.write_failed",
    ),
    (
        wire::market_palette::CATALOG_WRITES_REFUSED_CODE,
        "catalog.writes_refused",
    ),
    (
        wire::strategy_describe::UNAVAILABLE_REASON,
        "strategy.describe_unavailable",
    ),
    (
        wire::workspace_calls::UNSAVED_EDITS_CODE,
        "workspace.unsaved_edits",
    ),
    (wire::workspace_calls::LAST_TAB_CODE, "workspace.last_tab"),
    (
        wire::workspace_calls::BROKER_HOLDS_CODE,
        "workspace.broker_holds",
    ),
    (
        wire::workspace_calls::WRITE_FAILED_CODE,
        "workspace.write_failed",
    ),
    (
        wire::workspace_calls::TAB_NOT_READY_CODE,
        "workspace.tab_not_ready",
    ),
    (
        wire::workspace_colour::POPOVER_CLOSED_CODE,
        "workspace.colour_popover_closed",
    ),
    (
        wire::workspace_manage::UNDO_EXPIRED_CODE,
        "workspace.undo_expired",
    ),
];

/// The scope, event, precondition, permission and control identifiers.
const IDENTIFIERS: &[(&str, &str)] = &[
    (wire::alerts::CHANGED_EVENT, "alerts.changed"),
    (wire::analysis::INDICATORS_SCOPE_ID, "analysis.indicators"),
    (wire::analysis::DRAWINGS_SCOPE_ID, "analysis.drawings"),
    (wire::appearance::SCOPE_ID, "appearance.state"),
    (wire::attention::MARK_EVENT_KIND, "attention.mark.created"),
    (
        wire::bubble_scale::TICK_CHART_PRECONDITION,
        "orderflow.bubbles.tick_chart",
    ),
    (
        wire::bubble_scale::DISPLAY_ACTIVE_PRECONDITION,
        "orderflow.bubbles.display_active",
    ),
    (wire::chart::SCOPE_ID, "chart.summary"),
    (wire::chart::WINDOW_SCOPE_ID, "chart.window"),
    (
        wire::chart_settings::CHART_SETTINGS_EVENT_KIND,
        "chart.settings.changed",
    ),
    (
        wire::contract_roll::CONTRACT_ROLL_EVENT_KIND,
        "feed.contract.rolled",
    ),
    (
        wire::contract_roll::ROLL_CONFIGURED_PRECONDITION,
        "feed.contract.roll_configured",
    ),
    (
        wire::contract_roll::TARGET_OFFERED_PRECONDITION,
        "feed.contract.target_offered",
    ),
    (
        wire::contract_roll::PAPER_FLAT_PRECONDITION,
        "feed.contract.paper_flat",
    ),
    (
        wire::contract_roll::FROM_SYMBOL_PRECONDITION,
        "feed.contract.from_symbol",
    ),
    (
        wire::contract_roll::NO_GESTURE_PRECONDITION,
        "feed.contract.no_gesture",
    ),
    (
        wire::contract_roll::LIVE_SOURCE_PRECONDITION,
        "feed.contract.live_source",
    ),
    (
        wire::drawing_autosave::EVENT_KIND,
        "chart.drawings.autosave.changed",
    ),
    (
        wire::drawing_magnet::DRAWING_MAGNET_EVENT_KIND,
        "annotate.magnet.changed",
    ),
    (
        wire::drawing_magnet::OBJECT_MAGNET_EVENT_KIND,
        "annotate.drawing_magnet.changed",
    ),
    (
        wire::drawing_position::SET_EVENT_KIND,
        "annotate.position.changed",
    ),
    (
        wire::drawing_position::DEFAULT_EVENT_KIND,
        "annotate.position.default_changed",
    ),
    (
        wire::drawing_scope::DRAWING_SCOPE_EVENT_KIND,
        "annotate.drawing_scope.changed",
    ),
    (
        wire::evidence::SCREENSHOT_PERMISSION_ID,
        "observe.screenshot",
    ),
    (wire::evidence::USER_TEXT_PERMISSION_ID, "observe.user_text"),
    (wire::health::SCOPE_ID, "health.summary"),
    (wire::heatmap_look_set::HEATMAP_SCOPE, "orderflow.heatmap"),
    (
        wire::indicator_guide::INDICATOR_GUIDE_EVENT_KIND,
        "indicator.mouse_vertical_line.changed",
    ),
    (
        wire::indicator_picker::EVENT_KIND,
        "indicator.picker.changed",
    ),
    (
        wire::journal_sessions::JOURNAL_SESSIONS_EVENT_KIND,
        "session.journal.changed",
    ),
    (wire::layers::SCOPE_ID, "layers.visibility"),
    (wire::layers::EVENT_KIND, "layers.visibility.set"),
    (
        wire::market_palette::PALETTE_OPENED_EVENT_KIND,
        "market.palette.opened",
    ),
    (wire::native_indicator::EVENT, "indicator.native.changed"),
    (wire::native_indicator::SLOT_EVENT, "indicator.slot.changed"),
    (wire::notify::NOTIFICATION_EVENT_KIND, "notify.raised"),
    (
        wire::orderflow_settings::SETTINGS_SCOPE_ID,
        "orderflow.settings",
    ),
    (
        wire::pnl_display::PNL_DISPLAY_EVENT_KIND,
        "session.pnl_display.changed",
    ),
    (wire::recovery::FEED_SCOPE_ID, "feed.status"),
    (wire::recovery::RELOAD_EVENT_KIND, "feed.timeline.rebuilt"),
    (wire::scene::CONTROLS_SCOPE_ID, "scene.controls"),
    (wire::scene::FEED_CHIP_CONTROL_ID, "feed_status.chip"),
    (
        wire::scene::FEED_RECONNECT_CONTROL_ID,
        "feed_status.reconnect",
    ),
    (wire::scene::FEED_RELOAD_CONTROL_ID, "feed_status.reload"),
    (wire::scene::FEED_ROLL_CONTROL_ID, "feed_status.roll"),
    (
        wire::script::SCRIPT_ATTACHED_EVENT_KIND,
        "indicator.script.attached",
    ),
    (
        wire::script::SCRIPT_DETACHED_EVENT_KIND,
        "indicator.script.detached",
    ),
    (wire::script_alarms::FIRED_EVENT_KIND, "alerts.script.fired"),
    (wire::script_editor::EVENT_KIND, "indicator.library.changed"),
    (wire::session::REPLAY_SCOPE_ID, "session.replay"),
    (wire::session::PAPER_SCOPE_ID, "session.paper"),
    (wire::session_reports::EVENT_KIND, "session.report.opened"),
    (wire::strategy_describe::EVENT, "strategy.describe.changed"),
    (
        wire::tick_bubbles::ASSET_MODE_PRECONDITION,
        "orderflow.bubbles.asset_mode",
    ),
    (wire::widget::WIDGET_CHANGED_EVENT_KIND, "widget.changed"),
    (wire::workspace::SCOPE_ID, "workspace.summary"),
    (
        wire::workspace::WORKSPACE_COLOUR_SET_EVENT_KIND,
        "workspace.colour_set",
    ),
    (
        wire::workspace_calls::TAB_WORKSPACE_SET_EVENT_KIND,
        "workspace.tab_set",
    ),
    (
        wire::workspace_calls::WORKSPACE_SAVED_EVENT_KIND,
        "workspace.saved",
    ),
    (
        wire::workspace_calls::WORKSPACE_CREATED_EVENT_KIND,
        "workspace.created",
    ),
    (
        wire::workspace_calls::WORKSPACE_REVERTED_EVENT_KIND,
        "workspace.reverted",
    ),
    (
        wire::workspace_calls::WORKSPACE_REVERT_UNDONE_EVENT_KIND,
        "workspace.revert_undone",
    ),
    (
        wire::workspace_calls::WORKSPACE_RENAMED_EVENT_KIND,
        "workspace.renamed",
    ),
    (
        wire::workspace_calls::WORKSPACE_DELETED_EVENT_KIND,
        "workspace.deleted",
    ),
    (
        wire::workspace_calls::WORKSPACE_AUTOSAVE_SET_EVENT_KIND,
        "workspace.autosave_set",
    ),
    (
        wire::workspace_calls::TAB_CLOSED_EVENT_KIND,
        "workspace.tab_closed",
    ),
    (
        wire::workspace_manage::WORKSPACE_DIALOG_OPENED_EVENT_KIND,
        "workspace.dialog_opened",
    ),
    (
        wire::workspace_manage::WORKSPACE_RESTORED_EVENT_KIND,
        "workspace.restored",
    ),
];

/// `family.name`, lower case: the shape every published identifier has.
fn dotted(text: &str) -> bool {
    let mut parts = text.split('.');
    let first_ok = parts.next().is_some_and(|part| !part.is_empty());
    let rest: Vec<_> = parts.collect();
    first_ok
        && !rest.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.')
        && rest.iter().all(|part| !part.is_empty())
}

#[test]
fn error_codes_are_the_strings_clients_match_on() {
    for (actual, expected) in ERROR_CODES {
        assert_eq!(actual, expected);
        assert!(dotted(actual), "{actual} is not a dotted lower-case code");
    }
    let unique: BTreeSet<_> = ERROR_CODES.iter().map(|(code, _)| *code).collect();
    assert_eq!(unique.len(), ERROR_CODES.len(), "two names share a code");
}

#[test]
fn scope_event_and_precondition_identifiers_are_stable() {
    for (actual, expected) in IDENTIFIERS {
        assert_eq!(actual, expected);
        assert!(dotted(actual), "{actual} is not a dotted lower-case id");
    }
}
