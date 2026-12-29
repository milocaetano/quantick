//! What a plugin built into quantick is: its name and the doors it answers at.
//!
//! A door is a field with its own setter, empty until the plugin fills it, so a
//! new one changes no plugin that is there.

use crate::settings::Row;
use crate::storage::Storage;
use crate::top_bar::TopBar;

/// One built-in plugin.
#[derive(Clone, Copy)]
pub struct Plugin {
    /// Never changed: programs name the plugin by it.
    pub id: &'static str,
    /// The name the trader reads.
    pub name: &'static str,
    pub version: &'static str,
    /// The named calls its card and its settings may send. Quantick shows no
    /// button for another.
    pub calls: &'static [&'static str],
    pub top_bar: Option<&'static dyn TopBar>,
    /// What it lets the trader set, as quantick lays it out; empty for nothing.
    pub settings: &'static [Row],
    /// What quantick keeps for it over a restart.
    pub storage: Option<Storage>,
}

impl Plugin {
    #[must_use]
    pub const fn new(id: &'static str, name: &'static str, version: &'static str) -> Self {
        Self {
            id,
            name,
            version,
            calls: &[],
            top_bar: None,
            settings: &[],
            storage: None,
        }
    }

    #[must_use]
    pub const fn calls(self, calls: &'static [&'static str]) -> Self {
        Self { calls, ..self }
    }

    #[must_use]
    pub const fn top_bar(self, lamp: &'static dyn TopBar) -> Self {
        Self {
            top_bar: Some(lamp),
            ..self
        }
    }

    #[must_use]
    pub const fn settings(self, settings: &'static [Row]) -> Self {
        Self { settings, ..self }
    }

    #[must_use]
    pub const fn storage(self, storage: Storage) -> Self {
        Self {
            storage: Some(storage),
            ..self
        }
    }

    /// The doors it answers at, by name.
    #[must_use]
    pub fn doors(&self) -> Vec<&'static str> {
        let doors = [
            ("top_bar", self.top_bar.is_some()),
            ("settings", !self.settings.is_empty()),
            ("calls", !self.calls.is_empty()),
            ("storage", self.storage.is_some()),
        ];
        let open = doors.into_iter().filter(|(_, open)| *open);
        open.map(|(door, _)| door).collect()
    }
}
