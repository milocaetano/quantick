//! Deterministic interaction owners, driven by supplied chart facts.
//! Rendering, transport admission and drawing-store mutation belong to callers.

#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable
    )
)]

mod invariant;

pub mod annotation;
mod constants;
pub mod drawing_commands;
pub mod drawing_model;
pub mod frame_stats;
pub mod input_probe;
pub mod live_trade_plan;
pub mod panel_placement;
pub mod quick_range;
pub mod scripted_hand;
pub mod scripted_menu;

#[cfg(test)]
mod tests;

pub mod frame_plan;
pub mod frame_tail_plan;

pub mod source_drain_plan;

pub mod stage_registry;

pub mod tab_drain_plan;

pub mod tape_drag;

pub mod tool_rail;

pub mod pane;
pub mod pane_focus;
pub mod paper_press;
pub mod viewport;

pub mod pane_axis;
pub mod pane_history;

pub mod pane_ask;
pub mod pane_menu;
