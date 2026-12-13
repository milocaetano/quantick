//! The settings panels' block structure: the order-flow settings panel and
//! the TRADES · SIM dock share one ground, one title plate, white blocks
//! under graphite header bands, uppercase subgroup captions and one footer
//! plate. Every painter of them reads its colours and sizes here, so the two
//! panels cannot drift apart and a test grades the answer headless.
use std::cmp::Ordering;

use crate::Token;

pub mod band_scene;

/// A section block's corner radius and its border width.
pub const BLOCK_RADIUS_PX: f32 = 4.0;
pub const BLOCK_EDGE_PX: f32 = 1.0;
/// What stands between two blocks.
pub const BLOCK_GAP_PX: f32 = 8.0;
/// A block's padding around its body.
pub const BLOCK_PAD_PX: f32 = 8.0;
/// A header band's padding: across, then above and below its words.
pub const BAND_PAD_X_PX: f32 = 8.0;
pub const BAND_PAD_Y_PX: f32 = 6.0;
/// A full-bleed plate's padding: across, then above and below its words.
pub const PLATE_PAD_X_PX: f32 = 10.0;
pub const PLATE_PAD_Y_PX: f32 = 7.0;
/// A subgroup caption's size, and the rule under it.
pub const CAPTION_SIZE: f32 = 10.5;
pub const CAPTION_RULE_PX: f32 = 1.0;
/// The size of a band's state words.
pub const BAND_STATE_SIZE: f32 = 11.0;
/// The panel's own margin around its blocks, which a full-bleed plate
/// reaches back across: across, then above and below.
pub const PANEL_MARGIN_X_PX: f32 = 10.0;
pub const PANEL_MARGIN_Y_PX: f32 = 8.0;
/// The space above a subgroup caption, where a separator used to stand.
pub const CAPTION_GAP_PX: f32 = 6.0;
/// A caption's extra space between letters.
pub const CAPTION_TRACKING_PX: f32 = 0.7;
/// The fold triangle's side on a band or a folding caption.
pub const FOLD_ICON_PX: f32 = 9.0;

/// A filled shape and the words written on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plate {
    pub fill: Token,
    pub ink: Token,
}

/// Each part of a panel, as the theme paints it.
pub const GROUND: Plate = Plate {
    fill: Token::PanelGround,
    ink: Token::TextPrimary,
};
pub const TITLE_PLATE: Plate = Plate {
    fill: Token::PanelPlate,
    ink: Token::PanelPlateInk,
};
pub const BLOCK: Plate = Plate {
    fill: Token::PanelBlock,
    ink: Token::TextPrimary,
};
pub const BAND: Plate = Plate {
    fill: Token::PanelBand,
    ink: Token::PanelPlateInk,
};
/// The state words on a band's right.
pub const BAND_STATE: Plate = Plate {
    fill: Token::PanelBand,
    ink: Token::PanelBandState,
};
pub const CAPTION: Plate = Plate {
    fill: Token::PanelBlock,
    ink: Token::PanelCaption,
};
pub const FOOTER: Plate = Plate {
    fill: Token::PanelFooter,
    ink: Token::PanelStrongInk,
};
pub const FILTER_BAR: Plate = Plate {
    fill: Token::PanelFilterBar,
    ink: Token::TextPrimary,
};
pub const LIVE_ROW: Plate = Plate {
    fill: Token::PanelLiveRow,
    ink: Token::TextPrimary,
};
/// THIS SESSION / EARLIER SESSIONS, bold on the ground.
pub const SESSION_CAPTION: Plate = Plate {
    fill: Token::PanelGround,
    ink: Token::PanelStrongInk,
};

/// Every surface that carries words, for the contrast tests.
pub const WORDED: [Plate; 10] = [
    GROUND,
    TITLE_PLATE,
    BLOCK,
    BAND,
    BAND_STATE,
    CAPTION,
    FOOTER,
    FILTER_BAR,
    LIVE_ROW,
    SESSION_CAPTION,
];

/// A band under the pointer, as its state words read on it: Light's is the
/// title plate's darker graphite. Dark's title plate sits below its band and
/// block and would read as a hole there, so its hover steps lighter (the
/// session box's edge), its state words lifting to the band's ink where the
/// muted state ink would fall to 3.9:1.
#[must_use]
pub const fn band_hover(dark: bool) -> Plate {
    if dark {
        Plate {
            fill: Token::LedgerSessionEdge,
            ink: BAND.ink,
        }
    } else {
        Plate {
            fill: TITLE_PLATE.fill,
            ink: BAND_STATE.ink,
        }
    }
}

/// A band's fill and its state words' ink, at rest or `hovered`.
#[must_use]
pub const fn band_look(dark: bool, hovered: bool) -> Plate {
    if hovered {
        band_hover(dark)
    } else {
        BAND_STATE
    }
}

/// The border of a block, and the rule under the filter bar.
pub const BLOCK_EDGE: Token = Token::PanelBlockEdge;
/// The rule under a subgroup caption.
pub const CAPTION_RULE: Token = Token::PanelCaptionRule;

/// A subgroup caption's words: the name in capitals.
#[must_use]
pub fn caption_words(name: &str) -> String {
    name.to_uppercase()
}

/// A trade card's stripe for a result of `sign`: the theme's buy ink for a
/// win, the loss stripe for a loss, and the block's edge for a flat trade.
#[must_use]
pub const fn result_stripe(sign: Ordering) -> Token {
    match sign {
        Ordering::Greater => Token::BuyInk,
        Ordering::Less => Token::PanelStripeLoss,
        Ordering::Equal => Token::PanelBlockEdge,
    }
}

#[cfg(test)]
#[path = "panel_chrome_tests.rs"]
mod panel_chrome_tests;
