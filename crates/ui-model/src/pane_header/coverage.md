# Pane-header test ledger

What the header shows, refuses and lists is decided headlessly and tested where it is
decided: `chart::pane_header`, `chart::flow_band`, `ui-model`'s `pane_header`,
`orderflow::config`, `session`, `workspace::orderflow_panel` and
`control-handlers`. The app's `ui-egui/src/app/tests/pane_header_tests.rs` keeps only
wiring no owner can see: real egui input reaching the pane it names, painted pixels and
hit targets, frame order, and the scene agreeing with the paint. All of it runs on the
`egui_kittest` harness.

## Where each app test went

The app file held 68 tests. 22 kittest tests remain; 37 were folded into them; 2 moved
to an owner crate; 7 were deleted because the owner test named proves the same case.

| App test | Now |
| --- | --- |
| `the_flow_chart_starts_below_its_header` | Folded into `the_headers_sit_on_the_band_grid_and_follow_the_divider`. |
| `the_bars_control_changes_only_its_own_pane_and_leaves_focus_alone` | Folded into `each_pane_header_drives_its_own_pane_and_leaves_focus_alone` (the flow and a lower time pane's menu, focus elsewhere). |
| `stacked_panes_each_own_their_menu_and_focus_never_moves` | Folded into `each_pane_header_drives_its_own_pane_and_leaves_focus_alone`. |
| `each_pane_paints_only_the_controls_it_accepts` | Folded into `the_headers_sit_on_the_band_grid_and_follow_the_divider` (the keys standing left, the time pane's capsule in its header, clear of the `⋯`). Which controls each side holds: `chart::pane_header::each_side_holds_its_own_controls`. |
| `the_side_switches_wear_their_words_and_lose_them_on_a_narrow_line` | Folded into `a_narrow_flow_header_neither_overlaps_nor_clips_and_keeps_its_fx`. |
| `each_side_wears_its_label` | Folded into `the_plates_and_keys_say_their_words_in_the_tooltip` (plates, and the TAPE plate's "prints to" clock on hover). |
| `a_capsule_at_rest_answers_and_the_scene_does_not_see_its_tier` | Folded into `the_scene_names_what_the_header_paints`; the glyph's click is in `each_pane_header_drives_its_own_pane_and_leaves_focus_alone`. |
| `the_view_keys_toggle_their_side_alone_and_never_open_a_tab_or_replay` | Folded into `the_view_keys_reach_the_focused_flow_pane_alone`. The moves: `orderflow::config::lane_view_tests::the_tape_key_goes_to_tape_only_and_from_there_beside` and `the_trail_key_mirrors_the_tape_key`. |
| `a_glyph_switches_its_own_pane_wherever_focus_sits` | Folded into `each_pane_header_drives_its_own_pane_and_leaves_focus_alone`. |
| `a_right_click_opens_a_layers_settings_and_switches_nothing` | Folded into `the_gear_opens_the_panel_the_chart_shrinks_for`. |
| `candles_hidden_take_their_capsule_and_keep_their_state` | Folded into `the_view_keys_reach_the_focused_flow_pane_alone` (glyphs gone, `Ctrl+B` and `Ctrl+F` refused, state kept, both back beside). |
| `a_glyph_the_data_blocks_is_not_painted_and_returns_with_the_data` | Folded into `the_scene_names_what_the_header_paints`. Which data blocks which glyph: `chart::pane_header::what_the_data_blocks_is_left_out`. |
| `a_press_on_a_capsule_never_reaches_the_chart` | Folded into `a_press_on_the_header_stays_in_the_header`. |
| `a_narrow_tape_keeps_its_capsule` | Kept as `a_narrow_tapes_header_spans_the_price_axis`. |
| `a_sample_hides_with_its_target_and_its_slot_stays` | Deleted: `chart::pane_header::a_sample_follows_its_bubbles`. |
| `the_header_is_painted_in_all_three_views` | Folded into `the_side_switches_carry_the_header_through_every_view`. Which side each view keeps: `chart::flow_band::the_view_decides_the_sides`. |
| `dragging_a_sample_moves_its_own_target_and_never_the_chart` | Folded into `a_press_on_the_header_stays_in_the_header`. The scale: `chart::pane_header::dragging_a_sample_up_grows_it_within_the_range`. |
| `the_window_projection_reads_the_same_frames_chart_reference` | Kept. |
| `a_wheel_over_the_header_is_private_and_the_chart_below_it_still_zooms` | Folded into `a_press_on_the_header_stays_in_the_header`. |
| `the_header_hovers_and_resizes_without_id_diagnostics_at_each_density` | Kept as `the_header_hovers_without_id_diagnostics_at_each_density`. |
| `the_scene_names_each_header_control_and_its_call` | Folded into `the_scene_names_what_the_header_paints`. Each row: `ui-model` `pane_header::tests::the_scene_rows_of_glyphs_samples_window_and_panel`. |
| `a_narrow_header_never_overlaps_or_lists_a_clipped_control` | Folded into `a_narrow_flow_header_neither_overlaps_nor_clips_and_keeps_its_fx`. The order things give way: `chart::pane_header::a_narrowing_strip_gives_things_up_in_order`. |
| `a_right_click_on_the_flow_footprint_glyph_focuses_the_flow_pane` | Folded into `each_pane_header_drives_its_own_pane_and_leaves_focus_alone`. |
| `a_panned_view_survives_tape_only_and_the_way_back` | Folded into `the_candles_keep_their_place_while_the_tape_shows_alone`. |
| `a_tape_closed_unlights_its_switch_and_the_switch_brings_it_back` | Folded into `the_side_switches_carry_the_header_through_every_view` (the switch brings the tape back at the default width). The last lit side: `orderflow::config::lane_fold_tests::the_last_lit_rule_sees_a_drag_closed_side` and `chart::pane_header::the_last_lit_segment_stays_lit_and_refuses_the_click`. |
| `a_tab_market_reset_reaches_the_tapes_hold` | Moved to `session` `tab_tests::a_market_reset_lets_go_of_the_tapes_hold`. |
| `a_rail_click_ends_a_hold_at_the_default` | Folded into `a_market_hold_refuses_the_header_until_the_rail_is_clicked`. |
| `an_indicator_pane_gesture_in_tape_only_leaves_the_candles_following_live` | Kept. |
| `a_snapshot_in_tape_only_names_the_slots_on_screen` | Folded into `the_candles_keep_their_place_while_the_tape_shows_alone`. |
| `a_held_tape_key_acts_once_and_never_opens_a_tab` | Folded into `the_view_keys_reach_the_focused_flow_pane_alone`. |
| `the_indicators_glyph_opens_the_library_on_its_own_pane` | Folded into `the_fx_opens_the_library_on_its_pane_and_a_click_off_hands_the_app_back`. |
| `the_toolbar_leaves_bars_and_indicators_to_the_panes` | Folded into `each_pane_header_drives_its_own_pane_and_leaves_focus_alone` (no "bars", one `ƒx` per pane). |
| `a_narrow_pane_keeps_its_indicators_glyph_in_reach` | Folded into `a_narrow_flow_header_neither_overlaps_nor_clips_and_keeps_its_fx` (the `ƒx` over its pane and clicked at 240 px). Kept last as the strip narrows: `chart` `flow_band::the_indicators_button_keeps_its_icon_when_its_word_cannot_fit`. |
| `a_click_outside_the_library_hands_the_app_back` | Folded into `the_fx_opens_the_library_on_its_pane_and_a_click_off_hands_the_app_back`. |
| `the_gear_opens_a_panel_the_chart_shrinks_for_and_closes_it` | Kept as `the_gear_opens_the_panel_the_chart_shrinks_for`. |
| `the_panel_key_opens_and_closes_it` | Folded into `the_gear_opens_the_panel_the_chart_shrinks_for`. |
| `the_gears_right_click_offers_the_two_sections` | Folded into `the_gear_opens_the_panel_the_chart_shrinks_for`. |
| `the_panel_is_operated_by_name_and_read_back_in_the_scene` | Folded into `the_panel_sections_fold_by_click_and_stand_in_the_scene` (a click on a section header folds it). The calls: `control-handlers` `orderflow_settings_tests::open_with_a_section_expands_it_requests_the_scroll_and_a_repeat_says_so`, `a_fold_names_its_section_and_its_value`, `an_unknown_section_keeps_nothing_and_a_tab_without_its_flow_pane_refuses` and `close_and_a_fold_read_back_and_retry_safely`. |
| `a_fold_follows_the_asset_and_open_follows_the_tab` | Deleted: `workspace` `orderflow_panel_tests::both_sections_start_folded_and_an_open_one_belongs_to_its_asset`; open is a field of each tab's own panel. |
| `a_tab_without_its_flow_pane_has_no_gear_and_refuses_the_call` | Folded into `the_gear_opens_the_panel_the_chart_shrinks_for` (no gear, the key opens nothing). The call's refusal: `control-handlers` `orderflow_settings_tests::an_unknown_section_keeps_nothing_and_a_tab_without_its_flow_pane_refuses`. |
| `an_old_l2_or_bubbles_dock_tab_restores_to_the_panel` | Moved to `workspace` `arrangement_document_tests::an_old_l2_or_bubbles_dock_tab_opens_the_panel_on_its_section`; no dock tab: `dock_tests::an_old_l2_or_bubbles_tab_opens_no_dock_tab`. |
| `a_restored_section_lands_on_top_at_any_frame_rate` | Deleted: `workspace` `orderflow_panel_tests::opening_on_a_section_expands_it_once_and_lands_it_over_a_bounded_run_of_frames` and `a_header_has_landed_on_the_viewports_top_or_just_under_it`; egui's scroll animation ending within that run at a fast frame rate is no longer pinned. |
| `a_restored_section_stays_on_top_when_the_book_arrives_above_it` | Deleted: the same two `workspace` landing tests; the landing re-aims every frame of its run. |
| `a_wheel_over_the_panel_ends_a_landing` | Folded into `the_panel_sections_fold_by_click_and_stand_in_the_scene`. The rule: `workspace` `orderflow_panel_tests::a_hand_ends_the_landing`. |
| `the_settings_scope_reads_the_panel_without_a_paint` | Deleted: `control-handlers` `orderflow_settings_tests::the_result_reads_the_panel_and_the_assets_folds`, read back through the real gateway by the `orderflow.settings.*` rows of `retry_readback_tests`. |
| `a_folded_flow_pane_restores_no_panel_from_an_old_dock_tab` | Folded into `the_panel_survives_a_save_and_a_restore_only_where_flow_shows` (the restore asks the tab whether it shows flow). The rule: `workspace` `arrangement_document_tests::an_old_dock_tab_that_was_not_showing_opens_no_panel`. |
| `the_panel_survives_a_save_and_a_restore` | Kept as `the_panel_survives_a_save_and_a_restore_only_where_flow_shows`. |
| `a_sections_state_stands_right_and_never_over_its_title` | Folded into `the_panel_sections_fold_by_click_and_stand_in_the_scene`. |
| `the_tape_alone_prints_nothing_over_its_top` | Folded into `the_plates_and_keys_say_their_words_in_the_tooltip`. |
| `the_scene_lists_both_sections_while_the_panel_is_open` | Folded into `the_panel_sections_fold_by_click_and_stand_in_the_scene`. |
| `a_section_asked_for_lands_at_the_top_of_the_scroll` | Folded into `the_panel_sections_fold_by_click_and_stand_in_the_scene` (Bubbles landing on a panel opening from closed, and the bubbles, L2, bubbles round trip); the landing's frames are `workspace`'s. |
| `each_gear_menu_entry_opens_its_section` | Folded into `the_gear_opens_the_panel_the_chart_shrinks_for`. |
| `a_market_hold_refuses_both_segments_and_both_keys` | Folded into `a_market_hold_refuses_the_header_until_the_rail_is_clicked`. The refusal: `chart::pane_header::a_market_hold_turns_the_tape_segment_and_refuses_both`. |
| `the_flow_pane_wears_its_band_frame_and_side_headers` | Kept as `the_headers_sit_on_the_band_grid_and_follow_the_divider`. The frame: `chart::flow_band::the_pane_carves_band_row_and_chart_inside_the_frame`. |
| `the_side_headers_follow_a_dragged_divider` | Folded into `the_headers_sit_on_the_band_grid_and_follow_the_divider`. |
| `a_closed_side_leaves_one_header_at_full_width` | Deleted: `chart::flow_band::the_headers_split_where_the_chart_does` and `the_view_decides_the_sides`. |
| `a_tape_alone_shows_no_bars_and_no_indicators_button` | Folded into `the_scene_names_what_the_header_paints` (neither painted nor named tape alone; the TAPE plate and the selector left of its capsule tape alone; back beside, the bars left of the `ƒx` left of the divider). Where the row carries the bars: `chart::flow_band::the_row_carries_bars_with_the_trail`. |
| `the_flow_time_axis_stands_on_the_frame_tone` | Folded into `the_header_band_paints_bare_glyphs_in_both_themes`. |
| `the_headers_paint_no_wrapper_behind_their_icons` | Folded into `the_header_band_paints_bare_glyphs_in_both_themes`. |
| `the_band_keys_wear_a_dot_and_no_body` | Kept as `a_band_key_wears_a_dot_that_answers_the_hand`. |
| `a_bodiless_key_answers_hover_and_press` | Folded into `a_band_key_wears_a_dot_that_answers_the_hand`. |
| `the_band_reads_mark_rule_keys_and_gear_in_both_themes` | Kept as `the_header_band_paints_bare_glyphs_in_both_themes`. |
| `a_key_tooltip_names_the_key_and_says_what_its_side_shows` | Folded into `the_plates_and_keys_say_their_words_in_the_tooltip`. The words: `chart::pane_header::each_side_describes_what_it_shows`. |
| `the_scene_lists_the_bars_and_indicators_only_with_the_trail` | Folded into `the_scene_names_what_the_header_paints`. The rule: `control-handlers` `scene_tests::a_flow_pane_whose_view_carries_no_bars_lists_no_header_line`. |
| `the_live_strip_stands_on_the_trail` | Deleted: `chart::flow_band::the_strip_is_the_trails` (the strip's span beside the tape, its gutter width alone and none tape alone) and `a_narrow_trail_keeps_its_candles_before_the_strip`. |
| `the_window_list_closes_when_its_selector_goes` | Kept; `the_window_list_closes_when_its_pane_or_its_tab_goes` folded into it. |
| `the_window_list_closes_when_its_pane_or_its_tab_goes` | Folded into `the_window_list_closes_when_its_selector_goes`. |
| `only_the_focused_pane_of_a_split_wears_the_focus_frame` | Kept. |

## Already in owners before this cut

`every_pane_reads_its_own_bars_without_a_click`,
`the_side_switches_set_the_view_and_the_last_lit_stays`, `the_scene_reads_the_side_switches`
and `a_dragged_sample_sizes_its_bubbles_and_a_double_click_returns_to_one` are `ui-model`
`pane_header` tests; `header_intents_preserve_behavior` pins the held segment's refusal there.
Earlier merges left these owners: `orderflow::config::lane_fold_tests::the_last_lit_rule_sees_a_drag_closed_side`
(`candles_closed_are_tape_only_and_the_last_lit_rule_sees_them`),
`chart::market_fold::a_hold_leaves_the_stored_view_and_share_untouched`
(`a_market_hold_reads_in_the_scene_and_never_in_the_stored_view`),
`control-handlers` `scene_tests::a_flow_pane_whose_view_carries_no_bars_lists_no_header_line`
(`the_scene_names_each_panes_bars_and_indicators_calls`) and
`chart::pane_header::a_narrowing_strip_gives_things_up_in_order`
(`a_narrow_header_drops_the_mark_and_never_overlaps`, `the_header_lists_only_controls_wholly_inside_the_strip`).

## `flow_lights_tests`

The lights' seven app tests stay in `ui-egui/src/app/tests/flow_lights_tests.rs`, on the
same kittest fixture: the plate paint order, lit candles on plates, the band without a
lights key, Dark's refusal, the call's readback and retry, a layout hiding the flow pane, and a
save and restart.
