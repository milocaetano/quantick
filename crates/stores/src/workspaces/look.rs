//! A workspace's colour as one theme paints it, on every surface that wears
//! it: the one place a [`WorkspaceColour`] turns into inks and tints, so a
//! new surface reads a field instead of deriving its own.
use super::{Rgb, WorkspaceColour};
use quantick_appearance::{
    PremultipliedRgba, ResolvedTheme, Token, contrast::contrast_ratio, tab_strip,
};

/// How much of the workspace's colour tints the toolbar workspace buttons'
/// fill; their borders take the colour whole (the trader's pick of 2026-11-12, option 7).
const WORKSPACE_TINT: f32 = 0.12;
/// The tint a toolbar workspace button takes under the pointer or while its
/// popover is open (design A-3 of 2026-11-23).
const WORKSPACE_HOVER_TINT: f32 = 0.28;
/// The least the open tab's symbol, inked in its workspace's colour, keeps
/// against the tab's sheet: the graphics floor of WCAG 1.4.11 for a heavy
/// 13 pt symbol. Below it the symbol keeps the tab's normal ink.
const WORKSPACE_SYMBOL_CONTRAST: f32 = 3.0;
/// How finely the symbol's ink walks a colour toward black or white.
const SYMBOL_SHIFT_STEPS: u8 = 32;

/// Every ink and tint a workspace's colour paints on one theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkspaceLook {
    /// The colour itself: every tab's corner, the capsule's borders, links
    /// and bar, the layout miniature.
    pub ink: Rgb,
    /// The open tab's symbol: [`Self::ink`] walked toward black or white
    /// (whichever is further from the sheet) by the fewest steps that keep
    /// `WORKSPACE_SYMBOL_CONTRAST`. Black or white keeps 4.58:1 on any
    /// sheet, so the walk always ends.
    pub symbol_ink: Rgb,
    /// The toolbar workspace button's fill at rest, and while `lit` (hovered
    /// or open): the control fill tinted toward the colour. The name keeps
    /// 4.5:1 on both for every preset; the border's 3:1 holds at rest only,
    /// as a deeper tint closes on the colour.
    pub capsule_fill: [u8; 4],
    pub lit_fill: [u8; 4],
}

impl WorkspaceLook {
    /// `colour` as `theme` paints it.
    #[must_use]
    pub fn of(colour: WorkspaceColour, theme: &ResolvedTheme) -> Self {
        let ink = colour.rgb(theme.dark);
        let base = theme.color(Token::Control).to_array();
        Self {
            ink,
            symbol_ink: symbol_ink(ink, theme),
            capsule_fill: tint(base, ink, WORKSPACE_TINT),
            lit_fill: tint(base, ink, WORKSPACE_HOVER_TINT),
        }
    }

    /// The capsule's fill, lit or at rest.
    #[must_use]
    pub const fn fill(&self, lit: bool) -> [u8; 4] {
        if lit {
            self.lit_fill
        } else {
            self.capsule_fill
        }
    }
}

fn symbol_ink(rgb: Rgb, theme: &ResolvedTheme) -> Rgb {
    let sheet = theme.color(tab_strip::tab_fill(true));
    let ratio = |[r, g, b]: Rgb| contrast_ratio(PremultipliedRgba::from_rgb(r, g, b), sheet);
    let pole: u8 = if ratio([0; 3]) >= ratio([0xFF; 3]) {
        0
    } else {
        0xFF
    };
    (0..=SYMBOL_SHIFT_STEPS)
        .map(|step| {
            mix(
                rgb,
                [pole; 3],
                f32::from(step) / f32::from(SYMBOL_SHIFT_STEPS),
            )
        })
        .find(|&ink| ratio(ink) >= WORKSPACE_SYMBOL_CONTRAST)
        .unwrap_or([pole; 3])
}

/// `base`, straight sRGB, tinted `share` of the way toward `colour`; the
/// base's alpha kept.
fn tint([r, g, b, a]: [u8; 4], colour: Rgb, share: f32) -> [u8; 4] {
    let [r, g, b] = mix([r, g, b], colour, share);
    [r, g, b, a]
}

fn mix(from: Rgb, to: Rgb, share: f32) -> Rgb {
    std::array::from_fn(|at| {
        let (f, t) = (f32::from(from[at]), f32::from(to[at]));
        (f + (t - f) * share).round().clamp(0.0, 255.0) as u8
    })
}
