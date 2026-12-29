//! The selected drawing's context bar, as rules: what it reads about the
//! object ([`BarFacts`]), which cells it shows ([`slots`]), what each icon
//! button says and does ([`button`]), and what a frame of it asked for
//! ([`BarAsk`]), including the edit it hands back. Painting, popovers and
//! input stay with the host.

use std::borrow::Cow;

use crate::arming::DrawAgain;
use crate::position_edit::{PositionAsk, PositionFace, edited_position, position_face};
use crate::{Drawing, DrawingStyle, DrawingTool, GlyphSize, Px, icons};
use smallvec::SmallVec;

/// One cell of the bar, in paint order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    Grip,
    /// Present only for an object an operator other than the trader placed.
    Author,
    /// Arm the tool that drew this object again.
    DrawAgain,
    Color,
    Width,
    /// A position's target zone colour and opacity, ending in its default.
    TargetColor,
    /// A position's stop zone colour and opacity, ending in its default.
    StopColor,
    /// A position's risk/reward, named risk first.
    RiskReward,
    /// Type/glyph size, for the tools drawn as glyphs rather than strokes.
    GlyphSize,
    Separator,
    /// Arm an alert on this drawing; lit while it has one.
    Alarm,
    Duplicate,
    Lock,
    /// This object's own OHLC magnet, for the tools the magnet moves.
    Magnet,
    Hide,
    Sharing,
    Settings,
    Delete,
}

/// What the selected object can actually be asked for. An unsupported
/// property is absent, never a grey button ([`crate::MarkTool`]). Sharing is
/// the exception: its slot stays, disabled with [`UNSHAREABLE_REASON`], so
/// the gear beside it never shifts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    pub stroke_width: bool,
    pub glyph_size: bool,
    pub authored: bool,
    /// Whether the gear earns its slot; not when the inspector is pinned.
    pub settings: bool,
    /// Whether the OHLC magnet moves this object's anchors.
    pub magnet: bool,
    /// A long or short position: zone colours and risk/reward replace the
    /// colour and width cells, and it has no gear.
    pub position: bool,
    /// Whether the bar offers to arm the tool again (a freehand stroke).
    pub draw_again: bool,
    /// The bar edits the armed pencil's preset, not a placed object: nothing
    /// past its colour and width acts on anything.
    pub preset: bool,
    /// Alerts can target this object.
    pub alarm: bool,
}

/// Why a drawing cannot show on other charts, wherever its sharing control
/// is disabled: an anchor names no market time.
pub const UNSHAREABLE_REASON: &str =
    "An anchor has no market time yet, so it cannot show on other charts";

/// The cells of a bar for an object with these capabilities.
///
/// A `SmallVec`: rebuilt every frame something is selected, and the bar never
/// holds more cells than fit inline.
#[must_use]
pub fn slots(caps: Capabilities) -> SmallVec<[Slot; 14]> {
    let mut slots = SmallVec::from_slice(&[Slot::Grip]);
    if caps.authored {
        slots.push(Slot::Author);
        slots.push(Slot::Separator);
    }
    if caps.draw_again {
        slots.push(Slot::DrawAgain);
        slots.push(Slot::Separator);
    }
    if caps.position {
        slots.extend([Slot::TargetColor, Slot::StopColor, Slot::RiskReward]);
    } else {
        slots.push(Slot::Color);
    }
    if caps.stroke_width && !caps.position {
        slots.push(Slot::Width);
    }
    if caps.glyph_size {
        slots.push(Slot::GlyphSize);
    }
    if caps.preset {
        return slots;
    }
    slots.push(Slot::Separator);
    if caps.alarm {
        slots.push(Slot::Alarm);
    }
    slots.push(Slot::Duplicate);
    // A position is a plan to reshape, not a level: no lock, no magnet.
    if !caps.position {
        slots.push(Slot::Lock);
    }
    if caps.magnet && !caps.position {
        slots.push(Slot::Magnet);
    }
    slots.push(Slot::Hide);
    slots.push(Slot::Sharing);
    if caps.settings && !caps.position {
        slots.push(Slot::Settings);
    }
    // The separator widens the gap before the trash (4 px to 9 px), so a
    // near miss of the gear lands on nothing.
    slots.push(Slot::Separator);
    slots.push(Slot::Delete);
    slots
}

/// Side of one button: the toolbar's target, smaller than the rail's so the
/// bar stays short over the candles.
pub const BAR_BUTTON_PX: f32 = 28.0;
/// Height of the bar: one button with 4 px of air.
pub const BAR_HEIGHT_PX: f32 = 2.0 * BAR_PAD_Y_PX + BAR_BUTTON_PX;
/// The bar's horizontal padding.
pub const BAR_PAD_X_PX: f32 = 6.0;
/// The bar's vertical padding.
pub const BAR_PAD_Y_PX: f32 = 4.0;
/// Gap between two neighbouring slots.
pub const ITEM_GAP_PX: f32 = 2.0;
/// Width of the hairline that isolates a group.
pub const SEPARATOR_WIDTH_PX: f32 = 1.0;
/// Width of the drag grip.
pub const GRIP_WIDTH_PX: f32 = 18.0;
/// Room for the widest risk/reward button, `R/R 1:12.5`.
pub const RISK_REWARD_WIDTH_PX: f32 = 72.0;

/// Horizontal room a cell takes.
#[must_use]
pub fn slot_width(slot: Slot) -> f32 {
    match slot {
        Slot::Grip => GRIP_WIDTH_PX,
        Slot::Separator => SEPARATOR_WIDTH_PX,
        Slot::RiskReward => RISK_REWARD_WIDTH_PX,
        _ => BAR_BUTTON_PX,
    }
}

/// Size of a bar made of these cells.
#[must_use]
pub fn bar_size(slots: &[Slot]) -> Px {
    let content: f32 = slots.iter().map(|slot| slot_width(*slot)).sum();
    let gaps = ITEM_GAP_PX * (slots.len().saturating_sub(1)) as f32;
    Px::new(2.0f32.mul_add(BAR_PAD_X_PX, content + gaps), BAR_HEIGHT_PX)
}

/// Duplicate's hover, naming the two-key copy and paste beside it.
pub const DUPLICATE_HOVER_TEXT: &str = "Duplicate (Ctrl+D) · Copy and paste (Ctrl+C, Ctrl+V)";
/// The sharing slot's hover, while kept to this chart and while shared.
pub const SHARING_HOVER: [&str; 2] = ["Show on all timeframes", "Show only on this chart"];

/// Everything the bar reads about the object it is editing.
///
/// The style and glyph size are the bar's working copy: its popovers edit
/// them in place, and [`BarAsk::applied_to`] writes them back as one edit.
#[derive(Debug, Clone, PartialEq)]
pub struct BarFacts {
    pub style: DrawingStyle,
    /// `Some` for a tool drawn as a glyph; the bar offers type size instead
    /// of stroke width.
    pub glyph_size: Option<GlyphSize>,
    pub locked: bool,
    /// This object's own magnet; `None` for a tool the magnet does not move.
    pub magnet: Option<bool>,
    pub hidden: bool,
    pub shared: bool,
    pub shareable: bool,
    pub supports_fill: bool,
    /// Whether the gear earns a slot: false while the inspector is pinned.
    pub settings_available: bool,
    /// A delete was asked for on a protected object and is waiting for the
    /// second step: the one state where the bar speaks in words.
    pub confirming_delete: bool,
    /// Who placed this object, when it was not the trader ("Claude Code
    /// (agent)"). `None` is the trader's own hand and shows nothing: the
    /// chip exists to break the tie, not to decorate every object.
    pub author: Option<String>,
    /// Name of the tool, for the delete tooltip: a trader who cannot tell
    /// *what* was deleted cannot use undo to get it back.
    pub tool_name: &'static str,
    /// The tool that drew this object, offered again; `None` for a tool
    /// drawn once at a time.
    pub draw_again: Option<DrawAgain>,
    /// A long or short position's colours and risk/reward menu.
    pub position: Option<PositionFace>,
    /// The armed pencil's preset rather than an object ([`Self::preset`]).
    pub preset: bool,
    /// How many alerts watch this object; `None` where no alert can target
    /// it. [`Self::of`] answers zero and the host, which owns the alert book,
    /// states the count.
    pub alarms: Option<usize>,
}

impl BarFacts {
    /// The bar's facts for `drawing`, with the tool in hand's offer to draw
    /// it again, whether the inspector is `pinned`, and whether a delete is
    /// waiting for its second step (`delete_confirm`).
    ///
    /// Reads the object, never clones it: this runs every frame something is
    /// selected, and a pencil stroke carries 512 anchors.
    #[must_use]
    pub fn of(
        drawing: &Drawing<DrawingTool>,
        draw_again: Option<DrawAgain>,
        pinned: bool,
        delete_confirm: bool,
    ) -> Self {
        let tool = drawing.tool;
        Self {
            style: drawing.style,
            glyph_size: tool.glyph_size(drawing),
            locked: drawing.locked,
            // A tool that snaps by its own rule has no magnet to switch.
            magnet: drawing.takes_magnet().then_some(drawing.magnet),
            hidden: drawing.hidden,
            shared: drawing.all_timeframes(),
            shareable: drawing.shareable(),
            supports_fill: tool.supports_fill(),
            // Pinned, the full panel is already on screen: a gear leading
            // where the eye already is would be a dead slot.
            settings_available: !pinned,
            confirming_delete: delete_confirm && drawing.locked,
            // Formatted only for an object the trader did not place.
            author: drawing.author.as_ref().map(crate::DrawingAuthor::label),
            tool_name: tool.name(),
            draw_again,
            position: position_face(drawing),
            preset: false,
            alarms: drawing.supports_alert_target().then_some(0),
        }
    }

    /// The bar's facts for the armed pencil `tool` with nothing selected:
    /// `style` is what its next stroke opens with, and `draw_again` its lit
    /// pencil, whose click puts it down.
    #[must_use]
    pub fn preset(tool: DrawingTool, style: DrawingStyle, draw_again: Option<DrawAgain>) -> Self {
        Self {
            style,
            glyph_size: None,
            locked: false,
            magnet: None,
            hidden: false,
            shared: false,
            shareable: false,
            supports_fill: tool.supports_fill(),
            settings_available: false,
            confirming_delete: false,
            author: None,
            tool_name: tool.name(),
            draw_again,
            position: None,
            preset: true,
            alarms: None,
        }
    }
}

/// Which controls this object earns a slot for.
///
/// One derivation, not two. The host has to know the bar's width before it can
/// repair a parked position into the pane — and a second `Capabilities` literal
/// written beside this one would agree today and drift on the PR that adds a
/// capability to one of them, leaving the bar drawn wider than the rectangle it
/// was repaired into, out over the live lane, with nothing failing.
#[must_use]
pub fn capabilities(facts: &BarFacts) -> Capabilities {
    Capabilities {
        // A glyph object has type size, not stroke width: a width control on
        // a text note moves nothing.
        stroke_width: facts.glyph_size.is_none(),
        glyph_size: facts.glyph_size.is_some(),
        authored: facts.author.is_some(),
        settings: facts.settings_available,
        magnet: facts.magnet.is_some(),
        draw_again: facts.draw_again.is_some(),
        position: facts.position.is_some(),
        preset: facts.preset,
        alarm: facts.alarms.is_some(),
    }
}

/// What a press on one of the bar's controls asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarPress {
    /// Arm this object's tool again: the pencil after a finished stroke.
    DrawAgain,
    /// Open the alert editor on this object.
    Alarm,
    Duplicate,
    ToggleLock,
    ToggleMagnet,
    ToggleHidden,
    ToggleShared,
    OpenSettings,
    Delete,
    /// The second step of a protected delete was taken…
    ForceDelete,
    /// …or abandoned.
    CancelDelete,
}

/// One icon button of the bar: what it shows, says and does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarButton {
    pub glyph: &'static str,
    /// Said on hover while enabled.
    pub hover: Cow<'static, str>,
    /// Lit: the state the button switches is on.
    pub active: bool,
    pub enabled: bool,
    /// Said on hover while disabled; empty for a button that never is.
    pub disabled_reason: &'static str,
    /// Painted in the support ink rather than the accent: an indicator.
    pub support_accent: bool,
    /// What a click asks for; `None` for an indicator.
    pub press: Option<BarPress>,
}

impl BarButton {
    fn plain(glyph: &'static str, hover: &'static str, press: BarPress) -> Self {
        Self {
            glyph,
            hover: Cow::Borrowed(hover),
            active: false,
            enabled: true,
            disabled_reason: "",
            support_accent: false,
            press: Some(press),
        }
    }

    fn lit(self, active: bool) -> Self {
        Self { active, ..self }
    }
}

/// The icon button `slot` shows for an object with these facts; `None` for
/// a cell that is not one (the grip, a separator, the swatches, the
/// risk/reward, the glyph size and the delete, which the host paints).
#[must_use]
pub fn button(slot: Slot, facts: &BarFacts) -> Option<BarButton> {
    let button = match slot {
        // An indicator, not a control: the glyph says an operator placed
        // this, the tooltip says which one.
        Slot::Author => BarButton {
            glyph: icons::ROBOT,
            hover: Cow::Owned(format!("Placed by {}, not by you", facts.author.as_ref()?)),
            active: false,
            enabled: true,
            disabled_reason: "",
            support_accent: true,
            press: None,
        },
        Slot::DrawAgain => {
            let face = facts.draw_again?;
            BarButton::plain(face.glyph, face.hover, BarPress::DrawAgain).lit(face.active)
        }
        Slot::Alarm => {
            let count = facts.alarms?;
            let hover = match count {
                0 => Cow::Borrowed("Create alert"),
                1 => Cow::Borrowed("1 alert on this drawing - click to edit"),
                _ => Cow::Owned(format!(
                    "{count} alerts on this drawing - click to list them"
                )),
            };
            BarButton {
                hover,
                ..BarButton::plain(icons::ALARM, "", BarPress::Alarm).lit(count > 0)
            }
        }
        Slot::Duplicate => BarButton::plain(
            icons::COPY_SIMPLE,
            DUPLICATE_HOVER_TEXT,
            BarPress::Duplicate,
        ),
        Slot::Lock if facts.locked => {
            BarButton::plain(icons::LOCK_SIMPLE, "Unlock drawing", BarPress::ToggleLock).lit(true)
        }
        Slot::Lock => BarButton::plain(
            icons::LOCK_SIMPLE_OPEN,
            "Lock drawing",
            BarPress::ToggleLock,
        ),
        Slot::Magnet => {
            let on = facts.magnet?;
            let (glyph, hover) = magnet_control(on);
            BarButton::plain(glyph, hover, BarPress::ToggleMagnet).lit(on)
        }
        Slot::Hide if facts.hidden => BarButton::plain(
            icons::EYE_SLASH,
            "Show this drawing again",
            BarPress::ToggleHidden,
        )
        .lit(true),
        Slot::Hide => BarButton::plain(icons::EYE, "Hide drawing", BarPress::ToggleHidden),
        Slot::Sharing => BarButton {
            enabled: facts.shareable,
            disabled_reason: UNSHAREABLE_REASON,
            ..BarButton::plain(
                icons::GRID_FOUR,
                SHARING_HOVER[usize::from(facts.shared)],
                BarPress::ToggleShared,
            )
            .lit(facts.shared)
        },
        Slot::Settings => BarButton::plain(
            icons::GEAR,
            "Settings - every property of this drawing",
            BarPress::OpenSettings,
        ),
        Slot::Grip
        | Slot::Color
        | Slot::Width
        | Slot::TargetColor
        | Slot::StopColor
        | Slot::RiskReward
        | Slot::GlyphSize
        | Slot::Separator
        | Slot::Delete => return None,
    };
    Some(button)
}

/// The rail's magnet glyph, named for this object alone: the rail's switch
/// is a different one and stays where it is.
#[must_use]
pub fn magnet_control(on: bool) -> (&'static str, &'static str) {
    if on {
        (icons::MAGNET, "Stop snapping this drawing to OHLC")
    } else {
        (icons::MAGNET, "Snap this drawing to OHLC")
    }
}

/// What the bar asked for this frame.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct BarAsk {
    /// The control pressed, if any.
    pub press: Option<BarPress>,
    /// A position's colour, opacity, ratio or default, from its own menus.
    pub position: Option<PositionAsk>,
    /// A popover changed the style or the glyph size this frame.
    pub restyled: bool,
    /// How far the grip was dragged this frame.
    pub drag_delta: Px,
    /// The grip was double-clicked: back to automatic placement.
    pub reset_position: bool,
}

impl BarAsk {
    /// Whether `press` was this frame's.
    #[must_use]
    pub fn pressed(&self, press: BarPress) -> bool {
        self.press == Some(press)
    }

    /// Whether the object itself changed: the caller folds it into its undo
    /// coalescing, exactly as it does for the inspector.
    #[must_use]
    pub fn edited(&self) -> bool {
        self.restyled
            || self.pressed(BarPress::ToggleShared)
            || self.pressed(BarPress::ToggleMagnet)
            || matches!(self.position, Some(PositionAsk::Edit(_)))
    }

    /// The edit applied to a copy of `drawing` — never through a `&mut` into
    /// the pane: `style` and `glyph_px` are the bar's working copy as it left
    /// them, the switches and a position edit are this frame's asks.
    #[must_use]
    pub fn applied_to(
        &self,
        drawing: &Drawing<DrawingTool>,
        style: DrawingStyle,
        glyph_px: Option<f32>,
    ) -> Drawing<DrawingTool> {
        let mut edited = drawing.clone();
        edited.style = style;
        if self.pressed(BarPress::ToggleShared) {
            edited.set_all_timeframes(!edited.all_timeframes());
        }
        edited.magnet ^= self.pressed(BarPress::ToggleMagnet);
        if let Some(px) = glyph_px {
            drawing.tool.set_glyph_size(&mut edited, px);
        }
        // A refused edit (a locked plan's ratio) leaves the copy as it was.
        if let Some(PositionAsk::Edit(edit)) = self.position {
            edited = edited_position(&edited, edit).unwrap_or(edited);
        }
        edited
    }
}

#[cfg(test)]
#[path = "context_bar_inline_tests.rs"]
mod context_bar_inline_tests;

#[cfg(test)]
#[path = "context_bar_tests.rs"]
mod context_bar_tests;
