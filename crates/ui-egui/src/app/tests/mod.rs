// Keep test modules at this level so their fully qualified names stay stable.
// Helpers are re-exported here for the existing `use super::*` test imports;
// `_support` names avoid shadowing the production modules those imports carry.

use super::control_host::control_quick_range;
use super::drawing_controller::DUPLICATE_OFFSET_BARS;
use super::menu_bar::{
    PAPER_BUY_SHORTCUT, PAPER_CANCEL_SHORTCUT, PAPER_FLATTEN_SHORTCUT, PAPER_REVERSE_SHORTCUT,
    PAPER_SELL_SHORTCUT,
};
use super::replay_and_history::context_menu_point;
use super::*;
use crate::canvas_layout::CANVAS_DIVIDER_PX;
use crate::chart::PriceScale;
use crate::dock::DockTab;
use crate::drawings;
use crate::feed_notice;
use crate::loading::LoadingTask;
use crate::pane;
use crate::pane::PaneSide;
use crate::plot_area::plot_split;
use crate::scene_painter::EguiRect as _;
use crate::state::BarSpec;
use crate::statusbar;
use crate::style::CandlePreset;
use crate::surfaces::drawing_chrome::inline_editor::INLINE_TEXT_HINT;
use crate::surfaces::drawing_chrome::{
    DRAWING_INSPECTOR_DEFAULT_POSITION, DRAWING_MANAGER_GAP_PX, INSPECTOR_AUTO_PIN_CHART_WIDTH_PX,
    INSPECTOR_MIN_WIDTH_PX, InspectorTab,
};
use crate::tabstrip::TabAction;
use crate::toolbar::ToolbarAction;
use crate::toolrail::ToolRailExt as _;
use crate::toolrail::tests::ToolRailTestExt as _;
use crate::toolrail::{Tool, ToolboxDock};
use crate::viewport::Viewport;
use quantick_chart::indicator_session::SlotId;
use quantick_control_handlers::market_palette::MarketPaletteOwner;
use quantick_drawings::DrawingScope;
use quantick_drawings::gesture::DrawingDrag;
use quantick_drawings::{ChartPoint, MAX_DRAWING_WIDTH_PX, PresetHost};
use quantick_engine::civil::TzOffset;
use quantick_feed::{self as feed, FeedCommand};
use quantick_layers::ChartLayer;
use quantick_orderbook::DepthEvent;
use quantick_replay::clock::ReplayControl;
use quantick_session::pane_stack::TabPane;
use quantick_shell_runtime::metrics;
use quantick_sources::feed_event::{FeedConnectionState, FeedEvent, FeedNotice};
use quantick_stores::config::{AppConfig, FeedCapabilities, FeedConfig, ProviderKind};
use quantick_stores::ui_state;
use quantick_ui_model::drawing_chrome::scenario::DrawingsDemo;
use quantick_workspace::arrangement_document::{
    SavedChrome, SavedDockTab, SavedFocus, SavedRailDock, SavedTab,
};
use quantick_workspace::workspace_document::Workspace;

fn demos(app: &QuantickApp) -> &quantick_ui_model::drawing_chrome::scenario::State {
    &app.surfaces.drawing_chrome.model_state.scenario
}
use quantick_ui_model::harness::ContextMenuPane;
use quantick_workspace::canvas_layout::CanvasLayout;
use rust_decimal::Decimal;
use settled_frame::{frame_instant, pin_frame_clock, settle_workers, settled_frame};
use tokio::sync::mpsc;

mod canvas_support;
mod capture_support;
mod drawing_support;
mod gateway_support;
mod history_support;
mod indicator_support;
mod quick_range_support;
mod support;

use canvas_support::*;
pub(super) use canvas_support::{click_at, pane_point, split_harness};
use capture_support::*;
use drawing_support::*;
use gateway_support::*;
use history_support::*;
pub(crate) use indicator_support::update_indicator_settings;
use indicator_support::*;
pub(super) use indicator_support::{pane_set, settle_indicators};
use quick_range_support::*;
use support::*;

mod account_route_tests;
mod alert_target_binding_tests;
mod alerts_control_tests;
mod alerts_native_tests;
mod asset_bubbles_audit_tests;
mod asset_bubbles_tests;
mod bar_registry_tests;
mod bare_canvas;
mod calendar_history_tests;
mod canvas_follow_tests;
mod canvas_layout_tests;
mod capsule_tests;
mod catalog_registration_tests;
mod chart_settings_local_tests;
mod chart_view_tests;
mod context_menu_settings_tests;
mod control_hook_wiring_tests;
mod control_plane_tests;
mod control_port_tests;
mod discipline_tests;
mod drag_to_close_matrix_tests;
mod drawing_bar_dismiss_tests;
mod drawing_color_popover_tests;
mod drawing_demo_wiring_tests;
mod drawing_magnet_tests;
mod drawings_across_charts_tests;
mod drawings_arming_and_shortcuts_tests;
mod drawings_context_bar_tests;
mod drawings_inspector_tests;
mod drawings_placement_tests;
mod drawings_quick_range_tests;
mod drawings_session_and_replay_tests;
mod feed_tape_scope_tests;
mod feeds_sources_tests;
mod floating_pane_tests;
mod frame_tail_tests;
mod history_interaction_tests;
mod history_publication_tests;
mod history_reach_completion_tests;
mod history_run_edges_tests;
mod home_tab_tests;
mod indicator_operations_tests;
mod indicator_recut_tests;
mod indicators_tests;
mod input_ui_tests;
mod journal_payload_pin_tests;
mod launch_phase_tests;
mod layers_tests;
mod layout_readability_tests;
mod live_trade_tests;
mod lock_after_outage_tests;
mod market_switch_tests;
mod market_windows_tests;
mod menu_bar_tests;
mod menu_call_tests;
mod minimised_tests;
mod native_resize_tests;
mod native_split_pane_tests;
mod objects_menu_tests;
mod orderflow_tests;
mod pane_focus_click_tests;
mod pane_menu_tests;
mod panes_layout_tests;
mod paper_host_tests;
mod paper_trading_tests;
mod pencil_bar_tests;
mod profile_grid_tests;
mod profile_pointer_tests;
mod quick_range_band_tests;
mod quick_range_control_tests;
mod quick_range_shape_tests;
mod rail_paint_tests;
mod rectangle_extend_tests;
mod retry_readback_tests;
mod screenshot_evidence_tests;
mod script_editor_tests;
mod script_library_extension_contract;
mod script_strategy_tests;
mod session_length_tests;
mod settled_frame;
mod source_drain_tests;
mod stage_order_tests;
mod strategy_describe_contract_tests;
mod strategy_describe_tests;
mod strategy_desk_wiring_tests;
mod tab_workspace_tests;
mod tape_clock_tests;
mod tape_only_scale_tests;
mod text_note_tests;
mod theme_menu_tests;
mod time_strip_cursor_tests;
mod title_bar_tests;
mod toolrail_tests;
mod unlisted_roll_tests;
mod venue_stays_independent_tests;
mod zz_lock_accounts_tests;
mod widget_surface_tests;
mod window_capture_tests;
mod worker_progress_tests;
mod workspace_lifetime_tests;
mod workspace_manage_tests;
mod workspaces_tests;
