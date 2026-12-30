//! The paper-trading surfaces' colour decisions: the chart's order plates,
//! the ledger's nested cards and the report's equity paint, so every
//! painter of them reads the same answer and a test grades it headless.
//!
//! Light writes its chart levels on one near-black plate and lets only the
//! ink say what a level is, except a level under the hand or aimed, which
//! wears the white paper plate; Dark keeps its accent and side colours. Light's
//! slate flow pane is a dark surface, so it keeps Dark's look too.
use std::cmp::Ordering;

pub use crate::panel_chrome::Plate;
use crate::panel_chrome::{
    self, BAND, BLOCK, BLOCK_EDGE, CAPTION_RULE, FOOTER, LIVE_ROW, TITLE_PLATE,
};
use crate::scene::{Align, FixedFont, FixedRun, Ink, ScenePrim, Stroke, TextRun};
use crate::{
    FontRole, PremultipliedRgba, ResolvedTheme, Token, Typography, color::rgba_unmultiplied,
    contrast::relative_luminance,
};

/// Whether `theme` lays plates under its chart's levels: a light theme over
/// a light chart.
#[must_use]
pub fn plates_on_chart(theme: &ResolvedTheme) -> bool {
    !theme.dark && relative_luminance(theme.color(Token::ChartCanvas)) > 0.5
}

/// The plate a light chart lays under a level whose line Dark draws in
/// `line` (the accent for an entry order, the side colour for a stop, a
/// target or the position), its words in the plate's white and its stop,
/// target and position prices in the loss or gain ink. `None` keeps the
/// surface's own colours. The line itself is drawn in the plate's fill.
#[must_use]
pub fn plate_for(theme: &ResolvedTheme, line: PremultipliedRgba) -> Option<Plate> {
    let ink = if line == theme.color(Token::Buy) {
        Token::PlateGain
    } else if line == theme.color(Token::Sell) {
        Token::PlateLoss
    } else {
        Token::OrderPlateInk
    };
    plates_on_chart(theme).then_some(Plate {
        fill: Token::OrderPlate,
        ink,
    })
}

/// What a paper-trading level on the chart is doing, which decides how its
/// tag and price-axis chip are painted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LevelState {
    /// In the book and left alone: a working order, a live leg.
    Resting,
    /// A protective leg riding an unfilled order: it arms on the fill.
    Pending,
    /// Under the hand: a leg being dragged, or a stop or target the aim
    /// carries before the click.
    Moving,
    /// The aim itself (the Alt ghost): the order the next click sends.
    Aimed,
}

impl LevelState {
    /// A leg under the hand wears the paper plate on a light chart.
    #[must_use]
    pub fn of(dragging: bool) -> Self {
        if dragging {
            Self::Moving
        } else {
            Self::Resting
        }
    }
}

/// Whether a level's tag is outlined rather than filled. A pending leg is
/// outlined in both themes; a light chart also writes a level under the
/// hand on its paper plate (white, edged in the side's tag colour, only the
/// money coloured) instead of the near-black order plate. Dark fills it.
#[must_use]
pub fn outlined_tag(theme: &ResolvedTheme, state: LevelState) -> bool {
    match state {
        LevelState::Resting => false,
        LevelState::Pending => true,
        LevelState::Moving | LevelState::Aimed => plates_on_chart(theme),
    }
}

/// The paper plate: its fill, its one-pixel edge, the words on it, and
/// whether the edge is dashed. The edge is dashed exactly while the order
/// is not sent (the aim); a solid edge is an order in the book or a level
/// that moves with one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaperPlate {
    pub fill: Token,
    pub edge: Token,
    pub ink: Token,
    pub dashed: bool,
}

/// The dash and gap of a paper plate's unsent edge, in logical pixels.
pub const PAPER_DASH_PX: f32 = 3.0;
pub const PAPER_GAP_PX: f32 = 2.0;

/// The paper plate a light chart lays under a level drawn in `line` while it
/// is `state`, or `None` where it keeps its own look (Dark, and every
/// resting level). The edge is the side's tag colour, the one its filled
/// price-axis chip wears ([`level_chip`]), so each side has one colour; an
/// entry's is the order plate. A pending leg's plate here is the one
/// `chip_tag` outlines.
#[must_use]
pub fn paper_plate(
    theme: &ResolvedTheme,
    line: PremultipliedRgba,
    state: LevelState,
) -> Option<PaperPlate> {
    let plate = plate_for(theme, line)?;
    let edge = match plate.ink {
        Token::PlateGain => Token::PaperTagGain,
        Token::PlateLoss => Token::PaperTagLoss,
        _ => Token::OrderPlate,
    };
    (state != LevelState::Resting).then_some(PaperPlate {
        fill: Token::Inset,
        edge,
        ink: Token::TextPrimary,
        dashed: state == LevelState::Aimed,
    })
}

/// The price-axis chip of a level drawn in `line`: on a light chart a level
/// under the hand or aimed is filled in its side's tag colour with white
/// digits, so it reads as the paper plate's twin; every other level keeps
/// [`plate_for`] (`None` in Dark: the side colour and `chip_ink`).
#[must_use]
pub fn level_chip(
    theme: &ResolvedTheme,
    line: PremultipliedRgba,
    state: LevelState,
) -> Option<Plate> {
    let plate = plate_for(theme, line)?;
    let fill = match plate.ink {
        Token::PlateGain => Token::PaperTagGain,
        Token::PlateLoss => Token::PaperTagLoss,
        _ => return Some(plate),
    };
    Some(match state {
        LevelState::Moving | LevelState::Aimed => Plate {
            fill,
            ink: Token::ChipInk,
        },
        LevelState::Resting | LevelState::Pending => plate,
    })
}

/// How a light chart writes a measurement's readout: a grey edge round its
/// plate, the signed price line in the gain or loss ink and every other line
/// in the primary ink. `None` keeps the surface's own readout (Dark: no
/// edge, every line in the move's colour).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaperReadout {
    pub edge: Token,
    pub ink: Token,
    pub gain: Token,
    pub loss: Token,
}

/// The readout look of `theme`'s chart; see [`PaperReadout`].
#[must_use]
pub fn paper_readout(theme: &ResolvedTheme) -> Option<PaperReadout> {
    plates_on_chart(theme).then(|| PaperReadout {
        edge: Token::ReadoutEdge,
        ink: Token::TextPrimary,
        gain: pnl_ink(theme, Token::ChartCanvas, Ordering::Greater),
        loss: pnl_ink(theme, Token::ChartCanvas, Ordering::Less),
    })
}

/// The ink of a signed amount written on `surface` (a panel's inset, the
/// chart canvas): Dark's candle colours and a muted zero; a light theme's
/// buy ink and loss ink where the surface is pale, and its bright inks where
/// it is dark, such as its slate flow pane.
#[must_use]
pub fn pnl_ink(theme: &ResolvedTheme, surface: Token, sign: Ordering) -> Token {
    if theme.dark {
        return match sign {
            Ordering::Greater => Token::Buy,
            Ordering::Less => Token::Sell,
            Ordering::Equal => Token::TextMuted,
        };
    }
    let pale = relative_luminance(theme.color(surface)) > 0.5;
    match sign {
        Ordering::Greater if pale => Token::BuyInk,
        Ordering::Less if pale => Token::LossInk,
        Ordering::Greater => Token::BrightGainInk,
        Ordering::Less => Token::BrightLossInk,
        Ordering::Equal => Token::TextPrimary,
    }
}

/// A panel's inset and the words written on it, where a figure is written
/// when no plate says otherwise.
pub const INSET: Plate = Plate {
    fill: Token::Inset,
    ink: Token::TextPrimary,
};

/// The ink of a signed amount written on `surface`, a settings panel's
/// footer plate among them: [`pnl_ink`]'s, save Light's gains on the
/// footer, where its buy ink reads 4.0:1 on the grey and the panels' deeper
/// gain ink stands in.
#[must_use]
pub fn plate_pnl_ink(theme: &ResolvedTheme, surface: Token, sign: Ordering) -> Token {
    match sign {
        Ordering::Greater if !theme.dark && surface == FOOTER.fill => Token::PanelGainInk,
        _ => pnl_ink(theme, surface, sign),
    }
}

/// The opacity of a plate's close glyph: dimmed at rest, the plate's full
/// ink under the pointer, so the glyph still answers a hover.
#[must_use]
pub const fn close_glyph_alpha(hovered: bool) -> u8 {
    if hovered { 255 } else { 150 }
}

/// The words on an order action filled in `fill`: BUY and SELL resolve their
/// own ink without changing candles or other chips, so Light's buy fill
/// takes the primary ink and every other fill the chip ink.
#[must_use]
pub fn trade_action_ink(theme: &ResolvedTheme, fill: PremultipliedRgba) -> Token {
    if !theme.dark && fill == theme.color(Token::Buy) {
        Token::TextPrimary
    } else {
        Token::ChipInk
    }
}

/// One of the trade ledger's row kinds. Each day is a block under its
/// graphite date band, each session a box inside its block opened by its
/// live row, each trade a card inside its box with its stripe: the borders
/// say what holds what, in both themes, and only the tokens' values differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    /// A civil day's header, the top of its card.
    Day,
    /// A Live or Replay session's header, the top of its box.
    Session,
    /// A closed trade, or the open position (`result` `None`: its move is
    /// not settled), its side and the sign of its result.
    Trade {
        long: bool,
        result: Option<Ordering>,
    },
}

/// How a ledger row is painted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RowLook {
    /// The row's own plate; `None` leaves its card or box showing.
    pub fill: Option<Token>,
    /// The rule down the row's left edge.
    pub edge: Option<Token>,
    /// The leading words: the date, the session, the side and size.
    pub ink: Token,
    /// The words behind them: prices, the detail line, counts.
    pub detail: Token,
    /// Gain and loss inks of the row's signed amounts.
    pub pnl: [Token; 2],
    /// The same inks while the row is lit (hovered, focused), on its hover
    /// fill.
    pub lit_pnl: [Token; 2],
    /// The fill a hovered or focused row takes instead of its own.
    pub hover_fill: Option<Token>,
    /// The fill a selected row takes.
    pub selected_fill: Option<Token>,
    /// The ink a row's marks (the source glyph) take instead of their own.
    pub mark: Option<Token>,
    /// The corner radius of the row's plate or hover fill.
    pub radius: f32,
}

/// Corner radius of a day card, in logical pixels: a panel block's.
pub const CARD_RADIUS_PX: f32 = panel_chrome::BLOCK_RADIUS_PX;
/// Corner radius of a session box.
pub const SESSION_RADIUS_PX: f32 = 5.0;
/// Corner radius of a trade row's plate.
pub const TRADE_RADIUS_PX: f32 = 3.0;
/// Width of a trade row's side rule.
pub const TRADE_EDGE_PX: f32 = 3.0;
/// The space under each trade row's plate.
pub const TRADE_GAP_PX: f32 = 3.0;
/// The space above each day card.
pub const CARD_GAP_PX: f32 = 8.0;
/// How far a session box (or a trade no session holds) stands in from its
/// card's sides, and the space under the box inside the card.
pub const SESSION_INSET_PX: f32 = 8.0;
/// The box's own padding under its last row.
pub const SESSION_PAD_PX: f32 = 4.0;
/// How far a trade row stands in from its session box's sides.
pub const TRADE_INSET_PX: f32 = 5.0;
/// The fold caret's size: larger than the words it leads.
pub const CARET_PX: f32 = 14.0;
/// The size of a row's leading line, and of its detail line.
pub const TITLE_PX: f32 = 11.0;
pub const DETAIL_PX: f32 = 10.0;
/// The space between a trade's two lines.
pub const LINE_GAP_PX: f32 = 2.0;
/// The space between a line's left words and its right-hand figure.
pub const SIDE_GAP_PX: f32 = 8.0;
/// A day header's words inside its card.
pub const DAY_PAD: Margin = Margin {
    left: 10.0,
    right: 10.0,
    top: 9.0,
    bottom: 9.0,
};
/// A session header's words inside its box.
pub const SESSION_HEAD_PAD: Margin = Margin {
    left: 9.0,
    right: 9.0,
    top: 7.0,
    bottom: 5.0,
};
/// A trade's words inside its plate, the left counted from its side rule.
pub const TRADE_PAD: Margin = Margin {
    left: 9.0,
    right: 10.0,
    top: 6.0,
    bottom: 6.0,
};

/// The look of one ledger row kind. Light and Dark share the structure; a
/// loss is Dark's soft sell ink and Light's own loss ink, and Light marks a
/// replay in its violet replay ink, never Dark's amber. A day's header is
/// the band of its block, its count in the band's state ink; Light writes
/// its net there too, where Dark keeps the net in its sign's ink. A lit
/// session row (the one F2 and Del act on) takes Light's footer grey, a
/// clear step from its live row, its gains there in the panels' deeper gain
/// ink, where Dark keeps its hover fill. A trade's stripe is Dark's side
/// rule and Light's result ([`trade_stripe`]).
#[must_use]
pub const fn ledger_row(dark: bool, row: RowKind) -> RowLook {
    let pnl = [
        Token::BuyInk,
        if dark { Token::SellInk } else { Token::LossInk },
    ];
    let base = RowLook {
        fill: None,
        edge: None,
        ink: Token::TextPrimary,
        detail: Token::TextMuted,
        pnl,
        lit_pnl: pnl,
        hover_fill: Some(Token::HoverFill),
        selected_fill: None,
        mark: None,
        radius: CARD_RADIUS_PX,
    };
    match row {
        RowKind::Day => RowLook {
            fill: Some(BAND.fill),
            ink: BAND.ink,
            detail: panel_chrome::BAND_STATE.ink,
            pnl: if dark { pnl } else { DAY_NET },
            lit_pnl: if dark { pnl } else { DAY_NET },
            hover_fill: Some(TITLE_PLATE.fill),
            ..base
        },
        RowKind::Session => RowLook {
            fill: Some(LIVE_ROW.fill),
            lit_pnl: if dark {
                pnl
            } else {
                [Token::PanelGainInk, pnl[1]]
            },
            hover_fill: Some(if dark {
                Token::HoverFill
            } else {
                Token::PanelFooter
            }),
            mark: if dark { None } else { Some(Token::ReplayInk) },
            radius: SESSION_RADIUS_PX,
            ..base
        },
        RowKind::Trade { long, result } => RowLook {
            fill: Some(BLOCK.fill),
            edge: Some(trade_stripe(dark, long, result)),
            selected_fill: Some(Token::LedgerSelection),
            mark: if dark { None } else { Some(Token::ReplayInk) },
            radius: TRADE_RADIUS_PX,
            ..base
        },
    }
}

/// Light's day net, in its band's state ink.
const DAY_NET: [Token; 2] = [panel_chrome::BAND_STATE.ink; 2];

/// A trade's stripe: Dark's side rule, buy for a long and sell for a short;
/// Light's result stripe ([`panel_chrome::result_stripe`]) once the trade
/// has closed, and the block's edge while it is open, so a position near its
/// entry does not flip colour with every print.
#[must_use]
pub const fn trade_stripe(dark: bool, long: bool, result: Option<Ordering>) -> Token {
    match (dark, result) {
        (true, _) if long => Token::Buy,
        (true, _) => Token::Sell,
        (false, Some(sign)) => panel_chrome::result_stripe(sign),
        (false, None) => BLOCK_EDGE,
    }
}

impl RowLook {
    /// The plate under the row: the selection, else the hover fill while
    /// `lit`, else its own.
    #[must_use]
    pub fn fill_at(&self, lit: bool, selected: bool) -> Option<Token> {
        self.selected_fill
            .filter(|_| selected)
            .or(self.hover_fill.filter(|_| lit))
            .or(self.fill)
    }

    /// The row as it is painted while `lit` (hovered, focused): its signed
    /// amounts in their lit inks.
    #[must_use]
    pub const fn lit_if(self, lit: bool) -> Self {
        if lit {
            Self {
                pnl: self.lit_pnl,
                ..self
            }
        } else {
            self
        }
    }

    /// The secondary words' ink: a selected row lifts them to its primary
    /// ink, which keeps 4.5:1 on the selection where the muted ink would not.
    #[must_use]
    pub fn detail_at(&self, selected: bool) -> Token {
        if selected && self.selected_fill.is_some() {
            self.ink
        } else {
            self.detail
        }
    }

    /// The ink of a signed amount on this row.
    #[must_use]
    pub const fn pnl_ink(&self, sign: Ordering) -> Token {
        match sign {
            Ordering::Greater => self.pnl[0],
            Ordering::Less => self.pnl[1],
            Ordering::Equal => self.ink,
        }
    }
}

/// Where a row stands in one container, a day card or a session box, as
/// `[opens, closes]`: its first row opens the container, its last closes
/// it. The ledger's nesting (`paper::report::ledger_rows::RowNest`) hands
/// these over as they are.
pub type Ends = [bool; 2];

/// Space around a rectangle, in logical pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Margin {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

/// One container's slice behind one row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameLayer {
    pub fill: Token,
    pub stroke: Token,
    pub radius: f32,
    /// The slice, inset from the row's rectangle.
    pub inset: Margin,
    /// Whether this row opens or closes the container: only those ends are
    /// rounded and stroked across.
    pub ends: Ends,
}

impl FrameLayer {
    /// The slice's top and bottom corner radii: rounded only at the ends
    /// this row closes.
    #[must_use]
    pub fn corners(&self) -> [f32; 2] {
        self.ends
            .map(|closes| if closes { self.radius } else { 0.0 })
    }

    /// How far the container's outline runs past the slice above and below:
    /// past an end this row leaves open, so a clip to the row keeps only
    /// its sides there.
    #[must_use]
    pub fn reach(&self) -> [f32; 2] {
        self.ends
            .map(|closes| if closes { 0.0 } else { self.radius + 1.0 })
    }
}

/// What a row paints behind its content, outermost first, and where its
/// content stands inside its rectangle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RowFrame {
    pub layers: [Option<FrameLayer>; 2],
    pub content: Margin,
}

/// The frame of a row inside `day`'s card and, when it has one, `session`'s
/// box. A row in neither (a caption, the "show older" control) is bare.
/// Light paints the card as a panel block and rules the box inside it in a
/// caption's rule; Dark keeps its ledger card and session box.
#[must_use]
pub fn ledger_frame(dark: bool, day: Option<Ends>, session: Option<Ends>) -> RowFrame {
    let mut frame = RowFrame {
        layers: [None, None],
        content: Margin::default(),
    };
    let Some(day) = day else {
        return frame;
    };
    let [day_opens, day_closes] = day;
    let top = if day_opens { CARD_GAP_PX } else { 0.0 };
    let [card, edge, box_fill, box_edge] = if dark {
        [
            Token::LedgerCard,
            Token::LedgerCardEdge,
            Token::LedgerSession,
            Token::LedgerSessionEdge,
        ]
    } else {
        [BLOCK.fill, BLOCK_EDGE, BLOCK.fill, CAPTION_RULE]
    };
    frame.layers[0] = Some(FrameLayer {
        fill: card,
        stroke: edge,
        radius: CARD_RADIUS_PX,
        inset: Margin {
            top,
            ..Margin::default()
        },
        ends: day,
    });
    frame.content.top = top;
    let side = match session {
        Some(session) => {
            let [opens, closes] = session;
            let below = if closes { SESSION_INSET_PX } else { 0.0 };
            frame.layers[1] = Some(FrameLayer {
                fill: box_fill,
                stroke: box_edge,
                radius: SESSION_RADIUS_PX,
                inset: Margin {
                    left: SESSION_INSET_PX,
                    right: SESSION_INSET_PX,
                    top,
                    bottom: below,
                },
                ends: session,
            });
            frame.content.bottom = if closes { below + SESSION_PAD_PX } else { 0.0 };
            // The session's header spans its box; its trades stand in.
            if opens {
                SESSION_INSET_PX
            } else {
                SESSION_INSET_PX + TRADE_INSET_PX
            }
        }
        // The day's header spans its card.
        None if day_opens => 0.0,
        // A trade no session holds stands where a box would.
        None => {
            if day_closes {
                frame.content.bottom = SESSION_INSET_PX;
            }
            SESSION_INSET_PX
        }
    };
    frame.content.left = side;
    frame.content.right = side;
    frame
}

/// The report's equity area above (`gain`) or below its baseline. Light's
/// gains take the readable buy ink and its losses the warning red, where
/// Dark keeps its candle colours.
#[must_use]
pub const fn equity_area(dark: bool, gain: bool) -> Token {
    match (dark, gain) {
        (true, true) => Token::Buy,
        (true, false) => Token::Sell,
        (false, true) => Token::BuyInk,
        (false, false) => Token::Warn,
    }
}

/// The chip that prints the deepest drawdown on the equity curve.
#[must_use]
pub const fn drawdown_chip(dark: bool) -> Plate {
    if dark {
        Plate {
            fill: Token::Sell,
            ink: Token::ChipInk,
        }
    } else {
        Plate {
            fill: Token::OrderPlate,
            ink: Token::OrderPlateInk,
        }
    }
}

/// How [`disabled_action_label`] lays out its label within `max_width`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisabledLabelWrap {
    Truncate,
    Wrap,
    Extend,
}

/// The 3 px side rail down the position HUD card's left edge, inside the
/// border and rounded with the card.
#[must_use]
pub fn hud_side_rail([left, top, _, bottom]: [f32; 4], side: Token) -> Vec<ScenePrim> {
    vec![ScenePrim::Plate(
        [left + 1.0, top + 1.0, left + 4.0, bottom - 1.0],
        [3.0, 0.0, 3.0, 0.0],
        side.into(),
        None,
    )]
}

/// A disabled action button's legible label, centred on `center`.
#[must_use]
pub fn disabled_action_label(
    center: [f32; 2],
    max_width: f32,
    label: &str,
    typography: &Typography,
    wrap: DisabledLabelWrap,
) -> Vec<ScenePrim> {
    let button = typography.get(FontRole::Button);
    let prim = match wrap {
        DisabledLabelWrap::Truncate => ScenePrim::FittedText(
            TextRun {
                at: center,
                text: label.to_owned(),
                ink: Token::TextPrimary.into(),
                align: Align::Centre,
                font: FontRole::Button,
                size: FontRole::Button.reference_size(),
            },
            max_width,
        ),
        DisabledLabelWrap::Wrap | DisabledLabelWrap::Extend => ScenePrim::FixedText(FixedRun {
            at: center,
            text: label.to_owned(),
            ink: Token::TextPrimary.into(),
            align: Align::Centre,
            font: FixedFont {
                family: button.family,
                size: button.size,
                bold: false,
                italic: false,
            },
            wrap: (wrap == DisabledLabelWrap::Wrap).then_some(max_width),
        }),
    };
    vec![prim]
}

/// The hold-to-confirm sweep across an account route row.
#[must_use]
pub fn confirm_sweep(
    [left, top, right, bottom]: [f32; 4],
    progress: f32,
    rgb: [u8; 3],
) -> Vec<ScenePrim> {
    let [r, g, b] = rgb;
    let width = (right - left) * progress;
    vec![ScenePrim::Rect(
        [left, top, left + width, bottom],
        0.0,
        Ink::Rgba(rgba_unmultiplied(r, g, b, 41)),
    )]
}

/// The short accent dash beside a working order in the ticket.
#[must_use]
pub fn order_legend_dash([left, top, right, bottom]: [f32; 4]) -> Vec<ScenePrim> {
    let y = (top + bottom) * 0.5;
    vec![ScenePrim::Segment(
        [[left, y], [right, y]],
        Stroke {
            width: 2.0,
            ink: Token::Accent.into(),
        },
    )]
}

#[cfg(test)]
#[path = "paper_tests.rs"]
mod tests;
