//! The palette a workspace's colour is chosen from, apart from its pixels:
//! sixteen presets plus the last custom colour, who holds each, what a pick
//! does (apply, or ask to swap) and the Custom picker's non-blocking warnings.
//! The create dialogs only choose and lock held colours ([`choosing`]).
//! Lives here: the lowest crate that sees the book and the bundled themes.

use quantick_appearance::contrast::{contrast_ratio, oklab, oklab_distance};
use quantick_appearance::{PremultipliedRgba, ResolvedTheme, Token};
use quantick_workspace::workspace_colour::{
    self, ColourTaken, Colours, PRESETS, Rgb, WorkspaceColour, hex, initials,
};

use super::WorkspaceBook;

/// The seventeenth swatch's key: the last custom colour.
pub const LAST_CUSTOM_KEY: &str = "last_custom";
/// Shown under a malformed Custom field, Apply disabled.
pub const HEX_HINT: &str = "Use #RRGGBB, for example #3A7BD5";
const SEPARATOR: &str = " \u{b7} ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Swatch {
    /// `sky`, or [`LAST_CUSTOM_KEY`].
    pub key: String,
    pub colour: WorkspaceColour,
    /// A preset's name, or the custom `#RRGGBB`.
    pub name: String,
    pub current: bool,
    /// The workspace holding it, if another does.
    pub holder: Option<String>,
    pub initials: Option<String>,
    /// Held, in a palette that only chooses: hatched, no press.
    pub locked: bool,
}

impl Swatch {
    /// What hovering it says: `Sky`, `Sky · current`, `Sky · used by Scalp`,
    /// `Last custom #3A7BD5`.
    #[must_use]
    pub fn tip(&self) -> String {
        let name = if self.key == LAST_CUSTOM_KEY {
            format!("Last custom {}", self.name)
        } else {
            self.name.clone()
        };
        match (&self.holder, self.current) {
            (Some(owner), false) if self.locked => {
                format!("Used by {owner}{SEPARATOR}change it in Manage workspaces")
            }
            (_, true) => format!("{name}{SEPARATOR}current"),
            (Some(owner), false) => format!("{name}{SEPARATOR}used by {owner}"),
            (None, false) => name,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Palette {
    pub workspace: String,
    pub current: WorkspaceColour,
    pub presets: Vec<Swatch>,
    /// Present once a custom colour was applied.
    pub last_custom: Option<Swatch>,
    pub next_free: WorkspaceColour,
    /// For a workspace not made yet: a pick only chooses, and a colour
    /// another workspace holds is refused, never swapped.
    pub choosing: bool,
    colours: Colours,
}

/// A colour's name in a sentence: `Sky`, or `Custom #3A7BD5`.
#[must_use]
pub fn said(colour: WorkspaceColour) -> String {
    match colour {
        WorkspaceColour::Preset(_) => colour.name().to_owned(),
        WorkspaceColour::Custom(rgb) => format!("Custom {}", hex(rgb)),
    }
}

#[must_use]
pub fn palette(book: &WorkspaceBook, name: &str) -> Option<Palette> {
    Some(built(book, name, book.colour(name)?, false))
}

/// The palette of a workspace not made yet, in the create dialogs: `chosen`,
/// else the next free colour, current; every held colour locked.
#[must_use]
pub fn choosing(book: &WorkspaceBook, chosen: Option<WorkspaceColour>) -> Palette {
    let held: Vec<WorkspaceColour> = book.list().iter().map(|row| row.colour).collect();
    let current = chosen.unwrap_or_else(|| workspace_colour::next_free(&held, false));
    built(book, "", current, true)
}

fn built(book: &WorkspaceBook, name: &str, current: WorkspaceColour, choosing: bool) -> Palette {
    let listed = book.list();
    let names: Vec<&str> = listed.iter().map(|row| row.name.as_str()).collect();
    let swatch = |key: String, colour: WorkspaceColour, label: String| {
        let holder = (listed.iter())
            .find(|row| row.name != name && row.colour.identical(colour))
            .map(|row| row.name.clone());
        Swatch {
            key,
            colour,
            name: label,
            current: colour == current,
            locked: choosing && holder.is_some(),
            initials: holder.as_deref().map(|owner| initials(owner, &names)),
            holder,
        }
    };
    let presets = (0..PRESETS.len() as u8)
        .filter_map(WorkspaceColour::preset)
        .map(|colour| swatch(colour.key(), colour, colour.name().to_owned()))
        .collect();
    let custom = match current {
        WorkspaceColour::Custom(rgb) => Some(rgb),
        _ => book.last_custom(),
    };
    let last_custom = custom.map(|rgb| {
        swatch(
            LAST_CUSTOM_KEY.to_owned(),
            WorkspaceColour::Custom(rgb),
            hex(rgb),
        )
    });
    let held: Vec<WorkspaceColour> = listed.iter().map(|row| row.colour).collect();
    Palette {
        workspace: name.to_owned(),
        current,
        presets,
        last_custom,
        next_free: workspace_colour::next_free(&held, false),
        choosing,
        colours: listed
            .into_iter()
            .map(|row| (row.name, row.colour))
            .collect(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    /// Free, or the workspace's own: set at once.
    Apply(WorkspaceColour),
    /// One other workspace holds it.
    Ask(SwapQuestion),
    /// No swap can free it.
    Refused(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwapQuestion {
    pub colour: WorkspaceColour,
    pub owner: String,
    /// The workspace's old colour, which the owner gets.
    pub owner_gets: WorkspaceColour,
    /// `Sky is used by Scalp. Swap? Scalp becomes Violet.`
    pub words: String,
}

impl Palette {
    /// Focus order: the presets, then the seventeenth.
    pub fn swatches(&self) -> impl Iterator<Item = &Swatch> {
        self.presets.iter().chain(&self.last_custom)
    }

    #[must_use]
    pub fn swatch(&self, key: &str) -> Option<&Swatch> {
        self.swatches().find(|swatch| swatch.key == key)
    }

    /// What picking `colour` does; `typed` when it came from the Custom
    /// field, whose value equal to a preset says which preset it is.
    #[must_use]
    pub fn pick(&self, colour: WorkspaceColour, typed: bool) -> Pick {
        if self.choosing {
            let owners: Vec<String> = (self.colours.iter())
                .filter(|(_, held)| held.identical(colour))
                .map(|(owner, _)| owner.clone())
                .collect();
            if owners.is_empty() {
                return Pick::Apply(colour);
            }
            let taken = ColourTaken::NewWorkspace { owners };
            return Pick::Refused(super::WorkspaceRefusal::ColourTaken(taken).to_string());
        }
        let mut trial = self.colours.clone();
        if self.workspace == super::DEFAULT_WORKSPACE
            || self
                .colours
                .get(super::DEFAULT_WORKSPACE)
                .is_some_and(|held| held.identical(colour))
        {
            return Pick::Refused(super::WorkspaceRefusal::DefaultProtected.to_string());
        }
        match workspace_colour::pick(&mut trial, &self.workspace, colour, false) {
            Ok(_) => Pick::Apply(colour),
            Err(ColourTaken::Held {
                owner,
                owner_would_get,
            }) => {
                let held = self.colours.get(&owner).copied().unwrap_or(colour);
                // A typed value equal to a preset says which preset it is.
                let subject = match (typed, colour, held) {
                    (true, WorkspaceColour::Custom(rgb), WorkspaceColour::Preset(_)) => {
                        format!("{} is {},", hex(rgb), held.name())
                    }
                    _ => format!("{} is", said(colour)),
                };
                let gets = said(owner_would_get);
                // A typed value equal to a held preset takes the preset.
                let typed_preset = typed && matches!(held, WorkspaceColour::Preset(_));
                Pick::Ask(SwapQuestion {
                    colour: if typed_preset { held } else { colour },
                    words: format!("{subject} used by {owner}. Swap? {owner} becomes {gets}."),
                    owner,
                    owner_gets: owner_would_get,
                })
            }
            Err(taken) => Pick::Refused(super::WorkspaceRefusal::ColourTaken(taken).to_string()),
        }
    }
}

/// Below this OKLab distance in either theme a colour is hard to tell from
/// another workspace's: the palette's tightest pair is 0.036 apart.
pub const CLOSE_DELTA_E: f32 = 0.03;
/// Below this OKLab distance a colour reads as a buy or sell colour.
pub const NEAR_TRADE_DELTA_E: f32 = 0.06;
/// A trade colour with less OKLCh chroma than this is no hue (Light's black
/// `sell`), so nothing is near it.
pub const TRADE_MIN_CHROMA: f32 = 0.05;
/// Below this contrast against a theme's tab strip a colour is lost there.
pub const LOW_STRIP_CONTRAST: f32 = 1.5;

#[must_use]
pub fn is_close(distance: f32) -> bool {
    distance < CLOSE_DELTA_E
}

#[must_use]
pub fn is_near_trade(distance: f32) -> bool {
    distance < NEAR_TRADE_DELTA_E
}

#[must_use]
pub fn is_low_contrast(ratio: f32) -> bool {
    ratio < LOW_STRIP_CONTRAST
}

/// One warning the Custom picker shows under its field. None blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColourWarning {
    /// Hard to tell from `workspace`'s colour, named in `colour`.
    Close {
        workspace: String,
        colour: String,
    },
    NearBuy,
    NearSell,
    /// Lost on the Dark (`dark`) or the Light tab strip.
    LowContrast {
        dark: bool,
    },
}

impl ColourWarning {
    #[must_use]
    pub fn words(&self) -> String {
        match self {
            Self::Close { workspace, colour } => {
                format!("Hard to tell from {workspace}'s colour ({colour}).")
            }
            Self::NearBuy => "Close to the buy green.".to_owned(),
            Self::NearSell => "Close to the sell red.".to_owned(),
            Self::LowContrast { dark } => {
                let theme = if *dark { "Dark" } else { "Light" };
                format!("Low contrast on the {theme} tab strip.")
            }
        }
    }
}

fn ink([r, g, b]: Rgb) -> PremultipliedRgba {
    PremultipliedRgba::from_rgb(r, g, b)
}

/// A bundled theme's `buy` or `sell` colour that is a hue.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TradeInk {
    pub dark: bool,
    pub buy: bool,
    pub ink: PremultipliedRgba,
}

/// The `buy` and `sell` colours of both bundled themes that are hues.
#[must_use]
pub fn trade_inks() -> Vec<TradeInk> {
    let mut found = Vec::new();
    for dark in [true, false] {
        let theme = ResolvedTheme::bundled(dark);
        for (buy, token) in [(true, Token::Buy), (false, Token::Sell)] {
            let ink = theme.color(token);
            let [_, a, b] = oklab(ink);
            if a.hypot(b) >= TRADE_MIN_CHROMA {
                found.push(TradeInk { dark, buy, ink });
            }
        }
    }
    found
}

/// Every warning picking `colour` for `name` raises, in order: close
/// workspaces in book order, buy, sell, then the Dark and Light tab strips.
#[must_use]
pub fn warnings(book: &WorkspaceBook, name: &str, colour: WorkspaceColour) -> Vec<ColourWarning> {
    let mut found = Vec::new();
    for row in book.list().into_iter().filter(|row| row.name != name) {
        let apart = |dark| oklab_distance(ink(colour.rgb(dark)), ink(row.colour.rgb(dark)));
        if is_close(apart(true)) || is_close(apart(false)) {
            let colour = said(row.colour);
            found.push(ColourWarning::Close {
                workspace: row.name,
                colour,
            });
        }
    }
    let trades = trade_inks();
    let near = |buy: bool| {
        (trades.iter()).any(|trade| {
            trade.buy == buy
                && is_near_trade(oklab_distance(ink(colour.rgb(trade.dark)), trade.ink))
        })
    };
    if near(true) {
        found.push(ColourWarning::NearBuy);
    }
    if near(false) {
        found.push(ColourWarning::NearSell);
    }
    for dark in [true, false] {
        let strip = ResolvedTheme::bundled(dark)
            .title_strip()
            .color(Token::TabStrip);
        if is_low_contrast(contrast_ratio(ink(colour.rgb(dark)), strip)) {
            found.push(ColourWarning::LowContrast { dark });
        }
    }
    found
}

#[cfg(test)]
#[path = "palette_tests.rs"]
mod tests;
