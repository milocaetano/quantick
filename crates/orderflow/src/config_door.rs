//! The one door an order-flow config is read and written through.
//!
//! Contract: whoever owns a live [`HeatmapConfig`] (the app's order-flow view,
//! a test fake) lends it out as [`ConfigDoor::config`] and takes every edit
//! through [`ConfigDoor::edit_config`], so the owner alone decides what a
//! change costs (a resend to the book worker, a dropped frame, a dirty asset).
//! What each layer switch writes is `quantick_chart::orderflow_layers`' rule.
use crate::HeatmapConfig;

/// A live order-flow config, read and written through its owner.
pub trait ConfigDoor {
    /// The config every reader answers from.
    fn config(&self) -> &HeatmapConfig;
    /// Run `edit` on the config and commit it through the owner; answers
    /// whether anything changed.
    fn edit_config(&mut self, edit: &mut dyn FnMut(&mut HeatmapConfig)) -> bool;
}
