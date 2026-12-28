//! The order-flow settings panel, before anything draws it: one per tab, attached
//! to the flow pane, holding the L2 and Bubbles bodies under two collapsible
//! headers. Whether it is open and how wide travels with the tab; which sections
//! are folded travels with the asset, across every tab showing it.
//!
//! An old workspace that left the L2 or Bubbles dock tab open still names them
//! ([`SavedDockTab`](crate::arrangement_document::SavedDockTab)), and opens here on
//! that section.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Narrowest panel, as narrow as the dock body it is drawn like.
pub const PANEL_MIN_WIDTH_PX: f32 = 280.0;
/// Widest panel.
pub const PANEL_MAX_WIDTH_PX: f32 = 360.0;
/// The width a panel first opens at: L2 carries the densest controls.
pub const PANEL_DEFAULT_WIDTH_PX: f32 = 340.0;
/// The chart a panel leaves beside itself. Short of this it stays closed on
/// screen: a chart too narrow to read is not one a settings panel may ask for.
pub const CHART_BESIDE_PANEL_MIN_PX: f32 = 160.0;

/// How many frames an asked-for section is kept at the top: long enough for the fold
/// animations under and over it to settle, and on a launch for the book's first
/// ladder, whose rows grow the L2 body above it some seconds in.
pub const LANDING_FRAMES: u16 = 600;

/// How far from where it lands a section's header still counts as landed.
const LANDED_TOLERANCE_PX: f32 = 1.0;

/// Whether a header stands at the top of a scroll whose viewport starts at
/// `viewport_top`: a scrolled header lands `spacing` below it, the first one on it.
fn section_landed(header_top: f32, viewport_top: f32, spacing: f32) -> bool {
    let band = viewport_top - LANDED_TOLERANCE_PX..=viewport_top + spacing + LANDED_TOLERANCE_PX;
    band.contains(&header_top)
}

/// Whether `section`, its header at `header_top`, still has to be brought to the top
/// by a `landing` of `(asked, viewport_top, spacing)`. No scroll once it stands there,
/// so a section that landed costs no repaint.
#[must_use]
pub fn still_landing(
    landing: Option<(PanelSection, f32, f32)>,
    section: PanelSection,
    header_top: f32,
) -> bool {
    landing.is_some_and(|(asked, viewport_top, spacing)| {
        asked == section && !section_landed(header_top, viewport_top, spacing)
    })
}

/// One collapsible section of the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelSection {
    L2,
    Bubbles,
}

impl PanelSection {
    /// Every section, top to bottom.
    pub const ALL: [Self; 2] = [Self::L2, Self::Bubbles];

    /// The stable wire name.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::L2 => "l2",
            Self::Bubbles => "bubbles",
        }
    }

    /// The header's words.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::L2 => "L2 · liquidity map",
            Self::Bubbles => "Aggression bubbles",
        }
    }
}

/// One control of the panel's, as the flow pane's header line lists it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelControl {
    /// The gear that opens and closes the panel.
    Gear,
    /// A section's collapsible header.
    Section(PanelSection),
    /// The title line's ×.
    Close,
    /// The lamp right of the gear: the flow pane's ground, white while lit.
    Lights,
    /// The `?` left of the gear: what each mark of the pane means.
    Help,
}

/// The lamp's name, on its tooltip and in the scene.
pub const LIGHTS_NAME: &str = "Light";
/// What the lamp does, in the words the scene carries.
pub const LIGHTS_DESCRIPTION: &str = "Switches the order-flow pane, Trail and Tape, between the dark ground and the white one. The L2 colours stay.";

/// The `?`'s name, on its tooltip, its popup and in the scene.
pub const HELP_NAME: &str = "What the marks mean";
/// What the `?` does, in the words the scene carries.
pub const HELP_DESCRIPTION: &str =
    "Opens a popup naming each mark of the order-flow pane, the ones switched off dimmed.";

impl PanelControl {
    /// The control's stable name inside its pane's header.
    #[must_use]
    pub fn id_in_header(self) -> String {
        match self {
            Self::Gear => "settings".to_owned(),
            Self::Section(section) => format!("settings.{}", section.id()),
            Self::Close => "settings.close".to_owned(),
            Self::Lights => "lights".to_owned(),
            Self::Help => "help".to_owned(),
        }
    }
}

/// One asset's two headers. Both folded is what an asset never touched reads:
/// the page above them carries what is changed most.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SectionFolds {
    #[serde(default)]
    pub l2: bool,
    #[serde(default)]
    pub bubbles: bool,
}

/// Which sections are open, per asset, for the whole window. An asset left at
/// the default is not stored, so a file only carries an opinion its owner formed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AssetFolds(BTreeMap<String, SectionFolds>);

impl AssetFolds {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether `section` is open on `asset`.
    #[must_use]
    pub fn section_open(&self, asset: &str, section: PanelSection) -> bool {
        let folds = self.0.get(asset).copied().unwrap_or_default();
        match section {
            PanelSection::L2 => folds.l2,
            PanelSection::Bubbles => folds.bubbles,
        }
    }

    /// Open or fold `section` on `asset`; answers whether that moved anything.
    pub fn set(&mut self, asset: &str, section: PanelSection, open: bool) -> bool {
        if self.section_open(asset, section) == open {
            return false;
        }
        let folds = self.0.entry(asset.to_owned()).or_default();
        match section {
            PanelSection::L2 => folds.l2 = open,
            PanelSection::Bubbles => folds.bubbles = open,
        }
        if *folds == SectionFolds::default() {
            self.0.remove(asset);
        }
        true
    }
}

fn is_false(value: &bool) -> bool {
    !value
}

fn default_width() -> f32 {
    PANEL_DEFAULT_WIDTH_PX
}

fn is_default_width(width: &f32) -> bool {
    *width == PANEL_DEFAULT_WIDTH_PX
}

/// One tab's panel: whether it is open, how wide, and which section it was last
/// asked for, which stands until the next frame draws it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrderFlowPanel {
    #[serde(default, skip_serializing_if = "is_false")]
    open: bool,
    #[serde(default = "default_width", skip_serializing_if = "is_default_width")]
    width: f32,
    /// The white ground: the flow pane paints on its theme's lit
    /// surface, where the theme authors one.
    #[serde(default, skip_serializing_if = "is_false")]
    lights: bool,
    /// The help popup is open. A saved tab never opens on it.
    #[serde(skip)]
    help: bool,
    #[serde(skip)]
    requested: Option<PanelSection>,
    /// The section kept at the top, and the frames that may still take.
    #[serde(skip)]
    landing: Option<(PanelSection, u16)>,
}

impl Default for OrderFlowPanel {
    fn default() -> Self {
        Self {
            open: false,
            width: PANEL_DEFAULT_WIDTH_PX,
            lights: false,
            help: false,
            requested: None,
            landing: None,
        }
    }
}

impl OrderFlowPanel {
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.open
    }

    #[must_use]
    pub const fn width(&self) -> f32 {
        self.width
    }

    /// Nothing a file needs to say.
    #[must_use]
    pub fn is_default(&self) -> bool {
        !self.open && is_default_width(&self.width) && !self.lights
    }

    /// Whether the flow pane's lights are on.
    #[must_use]
    pub const fn lights_on(&self) -> bool {
        self.lights
    }

    /// Switch the flow pane's lights; answers whether they changed.
    pub fn set_lights(&mut self, on: bool) -> bool {
        std::mem::replace(&mut self.lights, on) != on
    }

    /// Whether the help popup is open.
    #[must_use]
    pub const fn help_open(&self) -> bool {
        self.help
    }

    /// Open or close the help popup; answers whether that moved it.
    pub fn set_help(&mut self, open: bool) -> bool {
        std::mem::replace(&mut self.help, open) != open
    }

    /// Open the panel, on `section` if one is named: the next frame expands it
    /// and scrolls it into view. Answers whether the panel opened.
    pub fn open_on(&mut self, section: Option<PanelSection>) -> bool {
        let opened = !self.open;
        self.open = true;
        self.requested = section.or(self.requested);
        opened
    }

    /// Close it; answers whether it was open.
    pub fn close(&mut self) -> bool {
        self.requested = None;
        self.landing = None;
        std::mem::replace(&mut self.open, false)
    }

    /// A fold asked for after an open on the same section: the later call wins, so
    /// the request standing from the earlier one must not undo it at the next frame.
    pub fn drop_request(&mut self, section: PanelSection) {
        if self.requested == Some(section) {
            self.requested = None;
        }
        self.landing = self.landing.filter(|(landing, _)| *landing != section);
    }

    /// Whether a hand is on the panel this frame: what it scrolls to stands.
    pub fn hand_moved(&mut self, moved: bool) {
        if moved {
            self.landing = None;
        }
    }

    /// What a frame drawing the panel does first: expands the section asked for on
    /// `asset`, once, and answers the section to keep at the top for
    /// [`LANDING_FRAMES`] frames, as what is above it may still be growing. A hand
    /// is free to fold it after the first, and ends it ([`Self::hand_moved`]).
    pub fn take_request(&mut self, asset: &str, folds: &mut AssetFolds) -> Option<PanelSection> {
        if let Some(section) = self.requested.take() {
            folds.set(asset, section, true);
            self.landing = Some((section, LANDING_FRAMES));
        }
        let (section, left) = self.landing?;
        self.landing = (left > 1).then_some((section, left - 1));
        Some(section)
    }

    /// Keep what a hand dragged, inside the range.
    pub fn remember_width(&mut self, width: f32) {
        self.width = width.clamp(PANEL_MIN_WIDTH_PX, PANEL_MAX_WIDTH_PX);
    }

    /// Whether the open panel has room beside a chart this wide. It asks for its
    /// narrowest: the width a hand left does not close it on a smaller window.
    #[must_use]
    pub fn fits(chart_width: f32) -> bool {
        chart_width - PANEL_MIN_WIDTH_PX >= CHART_BESIDE_PANEL_MIN_PX
    }
}

#[cfg(test)]
#[path = "orderflow_panel_tests.rs"]
mod orderflow_panel_tests;
