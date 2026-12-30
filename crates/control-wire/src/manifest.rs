//! The control family manifest: compile-time bindings, resolved by consumers
//! in this crate and in the host. This crate owns it, so a family docks here.
//!
//! A family docks by adding its files and one row. Support modules also have
//! rows so module declarations have no second list; this file and `families.rs`
//! are plain `mod`s, as an exported macro an expansion declares is unreachable by path.
//! `wire: none` declares no `wire::<family>` module; `wire: [..]` declares it
//! and names the facets it publishes, `catalog` then `readbacks`. A family whose wire types live with
//! its handlers names that module instead: `handler_readbacks: <module>` for
//! its readbacks alone, or `handler_catalog_readbacks: <module>` for its
//! documents and readbacks. Empty bindings opt out;
//! runtime-argument actions such as strategy_describe are registered by the host.
//! A trailing `ui: BEHAVIOURS` joins the handler module's `BEHAVIOURS` rows
//! into the UI behaviour matrix.

/// Pass the complete table and optional arguments to a local consumer macro.
/// Bindings are tokens, never dependencies from this crate into the host.
#[macro_export]
macro_rules! control_families {
    ($($consumer:ident)::+ $(, $argument:expr)* $(,)?) => {
        $($consumer)::+! {
            [$($argument),*]
            addressed_pane { wire: none, handlers: [pub addressed_pane], actions: [] }
            alerts { wire: [catalog, readbacks], handlers: [pub alerts], actions: [register], ui: BEHAVIOURS }
            analysis { wire: [], handlers: [pub analysis], actions: [] }
            annotate { wire: [handler_readbacks: annotate], handlers: [pub annotate], actions: [register], ui: BEHAVIOURS }
            appearance { wire: [catalog, readbacks], handlers: [pub appearance], actions: [register_actions], ui: BEHAVIOURS }
            attention { wire: [readbacks], handlers: [pub attention], actions: [register], ui: BEHAVIOURS }
            axis_pane { wire: none, handlers: [pub axis_pane], actions: [] }
            bubble_pane { wire: none, handlers: [pub bubble_pane], actions: [] }
            bubble_preset { wire: [catalog, readbacks], handlers: [pub bubble_preset], actions: [register_tick, register] }
            bubble_save { wire: [readbacks], handlers: [pub bubble_save], actions: [register] }
            bubble_scale { wire: [catalog, readbacks], handlers: [pub bubble_scale], actions: [register] }
            canvas { wire: [catalog, readbacks], handlers: [pub canvas], actions: [register], ui: BEHAVIOURS }
            chart { wire: [], handlers: [pub chart], actions: [] }
            chart_context { wire: none, handlers: [pub chart_context], actions: [register] }
            chart_layer { wire: none, handlers: [pub chart_layer], actions: [] }
            chart_settings { wire: [catalog, readbacks], handlers: [pub chart_settings], actions: [register], ui: BEHAVIOURS }
            connection { wire: none, handlers: [pub connection], actions: [] }
            contract_roll { wire: [], handlers: [pub contract_roll], actions: [register], ui: BEHAVIOURS }
            deal_recorder { wire: none, handlers: [pub deal_recorder], actions: [] }
            deal_recording { wire: [], handlers: [pub deal_recording], actions: [register], ui: BEHAVIOURS }
            desk { wire: [handler_catalog_readbacks: desk], handlers: [pub desk], actions: [register], ui: BEHAVIOURS }
            drawing_autosave { wire: [catalog, readbacks], handlers: [pub drawing_autosave], actions: [register] }
            drawing_magnet { wire: [readbacks], handlers: [pub drawing_magnet], actions: [register] }
            drawing_object { wire: [handler_readbacks: drawing_object], handlers: [pub drawing_object], actions: [register] }
            drawing_position { wire: [readbacks], handlers: [pub drawing_position], actions: [register] }
            drawing_scope { wire: [readbacks], handlers: [pub drawing_scope], actions: [] }
            drawing_text { wire: [handler_readbacks: drawing_text::wire], handlers: [pub drawing_text], actions: [register] }
            evidence { wire: [], handlers: [], actions: [] }
            families { wire: none, handlers: [], actions: [] }
            feed_source { wire: [handler_catalog_readbacks: feed_source], handlers: [pub feed_source], actions: [register], ui: BEHAVIOURS }
            feed_status { wire: none, handlers: [pub feed_status], actions: [] }
            flow_door { wire: none, handlers: [pub flow_door], actions: [] }
            health { wire: [], handlers: [pub health], actions: [] }
            heatmap_look_set { wire: [readbacks], handlers: [pub heatmap_look_set], actions: [register] }
            history { wire: [readbacks], handlers: [pub history], actions: [register], ui: BEHAVIOURS }
            home_tab { wire: [readbacks], handlers: [pub home_tab], actions: [register], ui: BEHAVIOURS }
            indicator_guide { wire: [readbacks], handlers: [pub indicator_guide], actions: [register] }
            indicator_host { wire: [], handlers: [pub indicator_host], actions: [] }
            indicator_picker { wire: [catalog, readbacks], handlers: [pub indicator_picker], actions: [register] }
            interaction { wire: [], handlers: [pub interaction], actions: [] }
            journal_sessions { wire: [catalog, readbacks], handlers: [pub journal_sessions], actions: [register] }
            launch_calls { wire: [], handlers: [], actions: [] }
            launch_values { wire: [], handlers: [], actions: [] }
            layers { wire: [readbacks], handlers: [pub layers], actions: [register], ui: BEHAVIOURS }
            layout { wire: [handler_readbacks: layout], handlers: [pub layout], actions: [register], ui: BEHAVIOURS }
            lock_list { wire: none, handlers: [pub lock_list], actions: [register] }
            lock_script { wire: [readbacks], handlers: [pub lock_script], actions: [register] }
            market_palette { wire: [readbacks], handlers: [pub market_palette], actions: [register], ui: BEHAVIOURS }
            market_switch { wire: none, handlers: [pub market_switch], actions: [] }
            market_tab { wire: none, handlers: [pub market_tab], actions: [] }
            market_windows { wire: [handler_catalog_readbacks: market_windows], handlers: [pub market_windows], actions: [register], ui: BEHAVIOURS }
            native_indicator { wire: [readbacks], handlers: [pub native_indicator], actions: [register], ui: BEHAVIOURS }
            native_window { wire: [catalog, readbacks], handlers: [pub native_window], actions: [register], ui: BEHAVIOURS }
            notify { wire: [readbacks], handlers: [pub notify], actions: [register] }
            observer { wire: none, handlers: [pub observer], actions: [] }
            opening_scale { wire: [catalog, readbacks], handlers: [pub opening_scale], actions: [register] }
            orderflow { wire: none, handlers: [pub orderflow], actions: [] }
            orderflow_settings { wire: [readbacks], handlers: [pub orderflow_settings], actions: [register], ui: BEHAVIOURS }
            pane_marks { wire: none, handlers: [pub pane_marks], actions: [] }
            pane_menu { wire: [handler_catalog_readbacks: pane_menu], handlers: [pub pane_menu], actions: [register] }
            plugin_list { wire: none, handlers: [pub plugin_list], actions: [register] }
            plugin_notice { wire: [readbacks], handlers: [pub plugin_notice], actions: [register] }
            plugin_storage { wire: [handler_readbacks: plugin_storage], handlers: [pub plugin_storage], actions: [register] }
            pnl_display { wire: [readbacks], handlers: [pub pnl_display], actions: [register] }
            price_axis { wire: [catalog, readbacks], handlers: [pub price_axis], actions: [register], ui: BEHAVIOURS }
            price_axis_flip { wire: [catalog, readbacks], handlers: [], actions: [] }
            price_tag_progress { wire: [catalog, readbacks], handlers: [], actions: [] }
            readback { wire: [], handlers: [], actions: [] }
            recovery { wire: [], handlers: [pub recovery], actions: [register] }
            replay { wire: [handler_readbacks: replay::wire], handlers: [pub replay], actions: [register] }
            retry_matrix { wire: [], handlers: [pub retry_matrix], actions: [] }
            scene { wire: [catalog], handlers: [pub scene], actions: [] }
            schema_documents { wire: none, handlers: [pub schema_documents], actions: [] }
            script { wire: [readbacks], handlers: [pub script], actions: [register], ui: BEHAVIOURS }
            script_alarms { wire: [catalog], handlers: [pub script_alarms], actions: [register] }
            script_drawings { wire: none, handlers: [pub script_drawings], actions: [register] }
            script_editor { wire: [catalog, readbacks], handlers: [pub script_editor], actions: [register], ui: BEHAVIOURS }
            script_strategy { wire: [handler_readbacks: script_strategy], handlers: [pub script_strategy], actions: [register] }
            script_tools { wire: [handler_readbacks: script_tools], handlers: [pub script_tools], actions: [register] }
            semantic { wire: none, handlers: [pub semantic], actions: [] }
            session { wire: [catalog], handlers: [pub session], actions: [] }
            session_reports { wire: [catalog, readbacks], handlers: [pub session_reports], actions: [register] }
            set_aside { wire: none, handlers: [pub set_aside], actions: [register] }
            settings { wire: none, handlers: [pub settings], actions: [], ui: BEHAVIOURS }
            settings_sections { wire: [], handlers: [], actions: [] }
            standard { wire: none, handlers: [pub standard], actions: [] }
            strategy_describe { wire: [catalog, readbacks], handlers: [pub strategy_describe], actions: [], ui: BEHAVIOURS }
            strategy_desk { wire: [handler_catalog_readbacks: strategy_desk], handlers: [pub strategy_desk], actions: [register], ui: BEHAVIOURS }
            tabs { wire: none, handlers: [tabs], actions: [] }
            tape_fold { wire: [readbacks], handlers: [pub tape_fold], actions: [register] }
            tape_market_fold { wire: [readbacks], handlers: [pub tape_market_fold], actions: [] }
            tape_view { wire: [catalog, readbacks], handlers: [], actions: [] }
            tape_view_set { wire: [readbacks], handlers: [pub tape_view_set], actions: [register], ui: BEHAVIOURS }
            tick_bubbles { wire: [readbacks], handlers: [], actions: [] }
            ticket_money { wire: none, handlers: [pub ticket_money], actions: [] }
            time_axis { wire: [readbacks], handlers: [pub time_axis], actions: [register], ui: BEHAVIOURS }
            trace_replay { wire: [], handlers: [], actions: [] }
            trade { wire: [handler_readbacks: trade], handlers: [pub trade], actions: [register], ui: BEHAVIOURS }
            trade_account { wire: [handler_readbacks: trade_account], handlers: [pub trade_account], actions: [], ui: BEHAVIOURS }
            session_journal_export { wire: [handler_readbacks: session_journal_export], handlers: [pub session_journal_export], actions: [] }
            trade_kill { wire: [handler_readbacks: trade_kill], handlers: [pub trade_kill], actions: [register], ui: BEHAVIOURS }
            trade_lock { wire: [readbacks], handlers: [pub trade_lock], actions: [], ui: BEHAVIOURS }
            trade_position { wire: [handler_readbacks: trade_position], handlers: [pub trade_position], actions: [register], ui: BEHAVIOURS }
            trade_reconcile { wire: [handler_readbacks: trade_reconcile], handlers: [pub trade_reconcile], actions: [register] }
            widget { wire: [catalog, readbacks], handlers: [], actions: [] }
            widgets { wire: none, handlers: [pub widgets], actions: [register] }
            window_menu { wire: [], handlers: [], actions: [] }
            window_surface { wire: [catalog, readbacks], handlers: [pub window_surface], actions: [register], ui: BEHAVIOURS }
            windows { wire: [], handlers: [], actions: [] }
            workspace { wire: [], handlers: [pub workspace], actions: [] }
            workspace_book { wire: [handler_readbacks: workspace_book], handlers: [pub workspace_book], actions: [register], ui: BEHAVIOURS }
            workspace_calls { wire: [catalog], handlers: [], actions: [] }
            workspace_colour { wire: [readbacks], handlers: [], actions: [] }
            workspace_manage { wire: [readbacks], handlers: [], actions: [] }
        }
    };
}
