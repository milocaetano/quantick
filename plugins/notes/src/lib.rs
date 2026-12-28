//! Throwaway second built-in plugin.

use quantick_plugin_api::plugin::Plugin;
use quantick_plugin_api::top_bar::{Act, Card, Facts, Lamp, Tone, TopBar};

const OPEN_WINDOW: &str = "window.open";

/// This plugin, as quantick lists it. It fills the pretend door too.
pub const PLUGIN: Plugin = Plugin::new("notes", "Notes", env!("CARGO_PKG_VERSION"))
    .top_bar(&Notes)
    .calls(&[OPEN_WINDOW])
    .storage("notes.toml");

struct Notes;

impl TopBar for Notes {
    fn lamp(&self, _: &Facts) -> Option<Lamp> {
        Some(Lamp {
            id: "notes",
            tone: Tone::Calm,
            icon: "",
            word: "NOTES".to_owned(),
            figures: "3".to_owned(),
            fill: None,
            hover: "today's notes".to_owned(),
            card: Some(Card {
                title: "NOTES",
                place: "here".to_owned(),
                rows: Vec::new(),
                why: None,
                lines: Vec::new(),
                note: "three notes".to_owned(),
                acts: vec![
                    Act {
                        label: "Open from notes",
                        hover: None,
                        call: OPEN_WINDOW,
                        input: &[("id", "discipline")],
                    },
                    Act {
                        label: "Not listed",
                        hover: None,
                        call: "trade.lock.lock_now",
                        input: &[],
                    },
                ],
            }),
        })
    }
}
