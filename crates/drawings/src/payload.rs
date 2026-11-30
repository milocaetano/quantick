//! Tool-owned state: the port a tool's own properties travel through.

use std::any::Any;
use std::fmt;

/// Tool-owned state beyond anchors and common style. A property unique to
/// one tool lives here, never in the shared envelope.
pub trait DrawingPayload: fmt::Debug {
    /// Called only for a fresh payload, before applying saved configuration.
    fn apply_theme_defaults(&mut self, _theme: &quantick_appearance::ResolvedTheme) {}
    fn clone_box(&self) -> Box<dyn DrawingPayload>;
    fn eq_dyn(&self, other: &dyn DrawingPayload) -> bool;
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
    /// Whether `other` wears the same look (an edit between them keeps a
    /// factory-look mark): by default the same payload or preset export.
    fn same_look(&self, other: &dyn DrawingPayload) -> bool {
        self.eq_dyn(other) || self.export_preset() == other.export_preset()
    }
    /// Serialize the payload for a named preset. Coordinates, lock and
    /// visibility never travel with a preset, only the tool-owned config.
    fn export_preset(&self) -> Option<toml::Value> {
        None
    }
    /// Apply a previously exported preset. `false` leaves the payload alone.
    fn import_preset(&mut self, _value: &toml::Value) -> bool {
        false
    }
    /// A saved object may also carry state that must not travel with a style preset.
    fn export_saved(&self) -> Option<toml::Value> {
        self.export_preset()
    }
    fn import_saved(&mut self, value: &toml::Value) -> bool {
        self.import_preset(value)
    }
}

impl Clone for Box<dyn DrawingPayload> {
    fn clone(&self) -> Self {
        self.clone_box()
    }
}

/// Payload of tools whose whole state is anchors + common style.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NoPayload;

impl DrawingPayload for NoPayload {
    fn clone_box(&self) -> Box<dyn DrawingPayload> {
        Box::new(Self)
    }
    fn eq_dyn(&self, other: &dyn DrawingPayload) -> bool {
        other.as_any().downcast_ref::<Self>().is_some()
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
