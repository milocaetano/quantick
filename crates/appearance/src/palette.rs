//! Stable semantic names and the historical Dark bytes.
use crate::PremultipliedRgba;

mod table;
pub use table::Token;

pub const CANVAS: PremultipliedRgba = PremultipliedRgba::from_premultiplied([19, 23, 34, 255]);
pub const CHROME: PremultipliedRgba = PremultipliedRgba::from_premultiplied([23, 27, 38, 255]);
pub const INSET: PremultipliedRgba = PremultipliedRgba::from_premultiplied([16, 20, 29, 255]);
pub const CONTROL: PremultipliedRgba = PremultipliedRgba::from_premultiplied([35, 41, 54, 255]);
pub const BORDER: PremultipliedRgba = PremultipliedRgba::from_premultiplied([46, 54, 72, 255]);
pub const TEXT_PRIMARY: PremultipliedRgba =
    PremultipliedRgba::from_premultiplied([210, 218, 226, 255]);
pub const TEXT_MUTED: PremultipliedRgba =
    PremultipliedRgba::from_premultiplied([150, 160, 175, 255]);
pub const TEXT_FAINT: PremultipliedRgba =
    PremultipliedRgba::from_premultiplied([110, 120, 135, 255]);
pub const BUY: PremultipliedRgba = PremultipliedRgba::from_premultiplied([38, 166, 154, 255]);
pub const SELL: PremultipliedRgba = PremultipliedRgba::from_premultiplied([239, 83, 80, 255]);
pub const POC: PremultipliedRgba = PremultipliedRgba::from_premultiplied([255, 213, 79, 255]);
pub const ACCENT: PremultipliedRgba = PremultipliedRgba::from_premultiplied([138, 180, 248, 255]);
pub const AMBER: PremultipliedRgba = PremultipliedRgba::from_premultiplied([240, 185, 11, 255]);
pub const PANE_MARK: PremultipliedRgba = PremultipliedRgba::from_premultiplied([190, 156, 63, 217]);
pub const PANE_ACTION: PremultipliedRgba =
    PremultipliedRgba::from_premultiplied([170, 176, 191, 255]);
pub const OFF: PremultipliedRgba = PremultipliedRgba::from_premultiplied([242, 154, 75, 255]);
pub const CAPSULE_FILL: PremultipliedRgba = PremultipliedRgba::from_premultiplied([8, 10, 15, 189]);
pub const CAPSULE_BORDER: PremultipliedRgba =
    PremultipliedRgba::from_premultiplied([23, 23, 23, 23]);
pub const CAPSULE_SHADOW: PremultipliedRgba = PremultipliedRgba::from_premultiplied([0, 0, 0, 115]);
pub const BARE_HOVER: PremultipliedRgba = PremultipliedRgba::from_premultiplied([15, 15, 15, 15]);
pub const SEAM_LINE: PremultipliedRgba = PremultipliedRgba::from_premultiplied([60, 60, 60, 60]);
pub const DAY_RULE: PremultipliedRgba = PremultipliedRgba::from_premultiplied([30, 30, 30, 30]);
pub const SEAM_LABEL: PremultipliedRgba = PremultipliedRgba::from_premultiplied([80, 80, 80, 80]);
pub const WARN: PremultipliedRgba = PremultipliedRgba::from_premultiplied([255, 99, 71, 255]);
pub const REC: PremultipliedRgba = PremultipliedRgba::from_premultiplied([255, 77, 77, 255]);
pub const GAP_LINE: PremultipliedRgba = PremultipliedRgba::from_premultiplied([120, 92, 10, 150]);
pub const GAP_LABEL: PremultipliedRgba = PremultipliedRgba::from_premultiplied([154, 130, 58, 255]);
pub const TAG_BG: PremultipliedRgba = PremultipliedRgba::from_premultiplied([55, 63, 80, 255]);
pub const TEXT_SUPPORT: PremultipliedRgba =
    PremultipliedRgba::from_premultiplied([134, 146, 164, 255]);
pub const CHIP_INK: PremultipliedRgba = PremultipliedRgba::from_premultiplied([14, 18, 26, 255]);
pub const CASING: PremultipliedRgba = PremultipliedRgba::from_premultiplied([5, 7, 12, 235]);
pub const DRAW_VIOLET: PremultipliedRgba =
    PremultipliedRgba::from_premultiplied([197, 138, 249, 255]);
pub const DRAW_CYAN: PremultipliedRgba = PremultipliedRgba::from_premultiplied([77, 208, 225, 255]);
pub const FLOAT_SHADOW: PremultipliedRgba = PremultipliedRgba::from_premultiplied([0, 0, 0, 96]);
pub const CANDLE_BULL_OUTLINE: PremultipliedRgba =
    PremultipliedRgba::from_premultiplied([104, 224, 201, 255]);
pub const CANDLE_BEAR_OUTLINE: PremultipliedRgba =
    PremultipliedRgba::from_premultiplied([255, 137, 139, 255]);
pub const CANDLE_WICK: PremultipliedRgba =
    PremultipliedRgba::from_premultiplied([160, 169, 184, 255]);
pub const BUY_INK: PremultipliedRgba = PremultipliedRgba::from_rgb(136, 206, 199);
pub const SELL_INK: PremultipliedRgba = PremultipliedRgba::from_rgb(246, 160, 159);
pub const CASING_EXTRA_PX: f32 = 2.0;
pub const DRAWING_SWATCHES: [PremultipliedRgba; 8] = [
    ACCENT,
    TEXT_PRIMARY,
    TEXT_MUTED,
    BUY,
    SELL,
    POC,
    DRAW_VIOLET,
    DRAW_CYAN,
];
/// Pure red, green and blue, their pairwise mixes and white: the additive
/// wheel, offered beside the theme swatches. Theme-independent on purpose —
/// a trader who picks pure red means pure red on either canvas.
pub const DRAWING_PRIMARIES: [PremultipliedRgba; 7] = [
    PremultipliedRgba::from_rgb(255, 0, 0),
    PremultipliedRgba::from_rgb(0, 255, 0),
    PremultipliedRgba::from_rgb(0, 0, 255),
    PremultipliedRgba::from_rgb(255, 255, 0),
    PremultipliedRgba::from_rgb(0, 255, 255),
    PremultipliedRgba::from_rgb(255, 0, 255),
    PremultipliedRgba::from_rgb(255, 255, 255),
];

impl Token {
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|token| token.key() == key)
    }
}
