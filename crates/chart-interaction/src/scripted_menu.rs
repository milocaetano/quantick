//! Named menu paths for the scripted hand; the UI supplies actual rectangles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScriptedMenu(&'static [&'static str], u8);

impl ScriptedMenu {
    /// `window` is the `⋮` menu; the theme choice sits in Settings' Display
    /// section, which the menu's Settings row opens.
    pub const ALL: [(&'static str, Self); 5] = [
        ("window", Self(&["Window"], 2)),
        ("history", Self(&["History"], 2)),
        ("theme", Self(&["Window", "Settings", "Theme"], 2)),
        (
            "theme-dark",
            Self(&["Window", "Settings", "Theme", "Dark"], 2),
        ),
        (
            "theme-light",
            Self(&["Window", "Settings", "Theme", "Light"], 2),
        ),
    ];

    pub fn from_token(token: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(token))
            .map(|(_, menu)| menu)
    }

    /// Let egui finish a popup's initial placement before using its hit rectangle.
    pub fn ready(&mut self) -> Option<Self> {
        if self.1 > 0 {
            self.1 -= 1;
            None
        } else {
            Some(*self)
        }
    }

    pub fn target(self) -> &'static str {
        self.0[0]
    }

    pub fn next(self) -> Option<Self> {
        (self.0.len() > 1).then(|| Self(&self.0[1..], 2))
    }
}

#[cfg(test)]
#[path = "scripted_menu_tests.rs"]
mod scripted_menu_tests;
