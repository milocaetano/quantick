//! What a pane's header line says about the pane, what it lets a hand do, and
//! what each chart side's capsule, docked in its header, holds. Built from that
//! pane's own state alone, so the line reads the same wherever focus sits; the
//! window only paints the result and hands back a [`HeaderIntent`].

use quantick_chart_interaction::pane_ask::PaneAsk;
use quantick_engine::bar_registry::BarConfiguration;
use quantick_layers::{ChartLayer, LayerBlock};
use quantick_orderflow::{DEFAULT_BUBBLE_DISPLAY_SCALE, LaneSide, LaneView, LaneWindow};
use quantick_orderflow::{MAX_BUBBLE_DISPLAY_SCALE, MIN_BUBBLE_DISPLAY_SCALE};
use quantick_workspace::orderflow_panel::{PanelControl, PanelSection};

pub mod layer_glyph;

/// The icon of the header button that opens the pane's indicators.
pub const INDICATORS_GLYPH: &str = "ƒx";
pub const INDICATORS_LABEL: &str = "Indicators";

pub const ORDER_FLOW_MARK: &str = "ORDER FLOW";

/// What a pane is for, as its header line names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneIdentity {
    /// The order-flow pane: heatmap, bubbles and tape.
    OrderFlow,
    /// A timeframe pane: candles, indicators and drawings.
    Time,
}

/// Width of a layer glyph's slot, in points.
pub const GLYPH_SLOT_PX: f32 = 20.0;
/// Width of a sample bubble's slot: the largest sample fits inside it.
pub const SAMPLE_SLOT_PX: f32 = 24.0;
/// The gap between neighbouring slots: the clear air bare icons stand in, a 26 px
/// pitch between glyph slots on every docked capsule, flow and time alike.
pub const SLOT_GAP_PX: f32 = 6.0;
pub const GROUP_GAP_PX: f32 = 8.0;

/// The capsule's room across each end: the same clear air as between its icons.
pub(crate) const CAPSULE_FRAME_X_PX: f32 = SLOT_GAP_PX;
const CAPSULE_FRAME_Y_PX: f32 = 4.0;
pub const CAPSULE_SLOT_HEIGHT_PX: f32 = 20.0;
/// A floating capsule's height, which the tape's seam plates keep.
pub const CAPSULE_HEIGHT_PX: f32 = CAPSULE_SLOT_HEIGHT_PX + 2.0 * CAPSULE_FRAME_Y_PX;
/// The most a capsule holds: a side's bubbles and its L2, and the trail's
/// footprint and strip.
const CAPSULE_MAX_ITEMS: usize = 4;

/// The sample's diameter at the smallest scale, in points.
const SAMPLE_MIN_DIAMETER_PX: f32 = 6.0;
/// How much diameter the whole scale range adds, in points.
const SAMPLE_DIAMETER_RANGE_PX: f32 = 16.0;

/// How far a bubbles glyph is dragged for one whole `1x` of scale, in points.
const SAMPLE_DRAG_PX_PER_X: f32 = 40.0;
/// How near `1x` a drag catches on it: the way back to the default size.
const SAMPLE_CATCH: f32 = 0.06;

/// The layers a header line toggles, declared once: the header draws from this
/// list and the scene reads what it painted, so a layer cannot wear a glyph an
/// operator cannot read. In reading order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerToggle {
    Bubbles,
    Heatmap,
    Footprint,
    LiveStrip,
    TapeBubbles,
    TapeHeatmap,
}

impl LayerToggle {
    /// Every toggle, left to right.
    pub const ALL: [Self; 6] = [
        Self::Bubbles,
        Self::Heatmap,
        Self::Footprint,
        Self::LiveStrip,
        Self::TapeBubbles,
        Self::TapeHeatmap,
    ];

    /// The canvas layer this glyph switches: a shortcut into the pane's own
    /// layer policy, never a second switch beside it.
    #[must_use]
    pub fn layer(self) -> ChartLayer {
        match self {
            Self::Bubbles => ChartLayer::Bubbles,
            Self::Heatmap => ChartLayer::Heatmap,
            Self::Footprint => ChartLayer::Footprint,
            Self::LiveStrip => ChartLayer::LiveStrip,
            Self::TapeBubbles => ChartLayer::TapeBubbles,
            Self::TapeHeatmap => ChartLayer::TapeHeatmap,
        }
    }

    /// What the glyph is called: its tooltip, with the shortcut if it has one.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Bubbles => "Bubbles",
            Self::Heatmap => "L2",
            Self::Footprint => "Footprint",
            Self::LiveStrip => "Strip",
            Self::TapeBubbles => "Tape bubbles",
            Self::TapeHeatmap => "Tape L2",
        }
    }
}

/// One of the two bubble sizes a flow pane's bubbles glyphs carry: a drag on
/// the glyph sets it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BubbleSample {
    /// The size of the bubbles over the candles.
    Candle,
    /// The size of the bubbles on the tape.
    Tape,
}

impl BubbleSample {
    /// What the sample is called: its tooltip and its name in the scene.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Candle => "Bubble size on the trail",
            Self::Tape => "Bubble size on the tape",
        }
    }

    /// The bubbles the sample sizes.
    #[must_use]
    pub fn target(self) -> quantick_orderflow::BubbleScaleTarget {
        match self {
            Self::Candle => quantick_orderflow::BubbleScaleTarget::Candle,
            Self::Tape => quantick_orderflow::BubbleScaleTarget::Tape,
        }
    }
}

/// Which control of a pane's header line or capsules this is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderControl {
    /// One segment of the view control.
    Side(LaneSide),
    Layer(LayerToggle),
    Sample(BubbleSample),
    /// The gear at the line's right end, or a control of the panel it opens.
    Settings(PanelControl),
    /// The tape header's window selector.
    TapeWindow,
}

impl HeaderControl {
    /// The control's stable name inside its pane's header. Written by the
    /// layer's declared id, never a position.
    #[must_use]
    pub fn id_in_header(self) -> String {
        match self {
            Self::Side(LaneSide::Trail) => "side.trail".to_owned(),
            Self::Side(LaneSide::Tape) => "side.tape".to_owned(),
            Self::Layer(toggle) => format!("layer.{}", toggle.layer().id()),
            Self::Sample(BubbleSample::Candle) => "sample.candle".to_owned(),
            Self::Sample(BubbleSample::Tape) => "sample.tape".to_owned(),
            Self::Settings(control) => control.id_in_header(),
            Self::TapeWindow => "tape.window".to_owned(),
        }
    }
}

/// What a press on a header control asks the pane for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HeaderIntent {
    SetLayer(LayerToggle, bool),
    /// Looking is not enabling: this never toggles on the way.
    OpenLayerSettings(LayerToggle),
    SetView(LaneView),
    SetSample(BubbleSample, f32),
    ToggleSettings,
    /// The selector's pick, the same write as the tape menu's.
    SetLaneWindow(LaneWindow),
    /// The lamp's click: the flow pane on its white ground, or its dark one.
    SetLights(bool),
}

impl HeaderIntent {
    /// The ask a press stands for when all it does is open something: the
    /// footprint glyph's settings window, another glyph's panel section, the
    /// gear's panel.
    #[must_use]
    pub fn ask(self) -> Option<PaneAsk> {
        match self {
            Self::OpenLayerSettings(LayerToggle::Footprint) => Some(PaneAsk::FootprintSettings),
            Self::OpenLayerSettings(toggle) => Some(PaneAsk::LayerTab(toggle.layer())),
            Self::ToggleSettings => Some(PaneAsk::ToggleFlowSettings),
            _ => None,
        }
    }
}

/// One layer glyph this frame: drawn or not, and what blocks it if anything. A
/// blocked glyph is never painted; the layer read still says why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayerGlyph {
    pub toggle: LayerToggle,
    pub on: bool,
    pub blocked: Option<LayerBlock>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlyphInk {
    /// Switched on: the primary text colour.
    Lit,
    /// Switched off by hand: an outline with a slash through it.
    Off,
}

impl LayerGlyph {
    #[must_use]
    pub fn ink(self) -> GlyphInk {
        if self.on {
            GlyphInk::Lit
        } else {
            GlyphInk::Off
        }
    }

    /// What a left click asks for: nothing while something blocks the layer.
    #[must_use]
    pub fn click(self) -> Option<HeaderIntent> {
        self.blocked
            .is_none()
            .then_some(HeaderIntent::SetLayer(self.toggle, !self.on))
    }
}

#[must_use]
pub fn view_name(view: LaneView) -> &'static str {
    match view {
        LaneView::Beside => "Trail and tape",
        LaneView::CandlesOnly => "Trail only",
        LaneView::TapeOnly => "Tape only",
    }
}

/// A side's word beside its dot, and its switch's name in the scene.
#[must_use]
pub fn side_word(side: LaneSide) -> &'static str {
    match side {
        LaneSide::Trail => "Trail",
        LaneSide::Tape => "Tape",
    }
}

/// What a side shows, in the words its key's tooltip and the scene both carry.
pub const TRAIL_DESCRIPTION: &str = "Bars with order flow drawn on them: aggression bubbles and the order book (L2) on tick, volume or time bars. Choose the bar type in the TRAIL header.";
pub const TAPE_DESCRIPTION: &str = "Trades as they print, second by second, newest at the right. Aggression bubbles sized by quantity over the order book; green buys at the ask, red sells at the bid. No bars.";

/// A side's description: the tooltip's second line and the scene's description.
#[must_use]
pub fn side_description(side: LaneSide) -> &'static str {
    match side {
        LaneSide::Trail => TRAIL_DESCRIPTION,
        LaneSide::Tape => TAPE_DESCRIPTION,
    }
}

/// How a segment of the view control is inked; the dot beside the word carries the state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentInk {
    /// Its side is chosen: a lit dot with a soft glow, white ink.
    Lit,
    /// Its side is not chosen: a grey dot, muted ink.
    Unlit,
    /// The tape's, while the market holds it folded: a red dot and red ink.
    MarketClosed,
}

/// Why a segment takes no press. Painted as the tooltip's note and listed in the
/// scene as the control's unavailable reason, so the two cannot drift.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SideRefusal {
    /// It is the last side showing, and the pane is never left empty.
    LastSideShowing,
    /// The market holds the tape folded; the first print brings it back.
    MarketClosed,
}

impl SideRefusal {
    /// The stable reason the scene reports.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::LastSideShowing => "the_last_side_showing_stays",
            Self::MarketClosed => "market_closed",
        }
    }

    /// The words a tooltip adds.
    #[must_use]
    pub fn note(self) -> &'static str {
        match self {
            Self::LastSideShowing => "the last side showing stays",
            Self::MarketClosed => "the first print brings it back",
        }
    }
}

/// One segment of the view control this frame: what a hand sees and what a
/// press asks for. The stored view lights the segments (a fold is not a view),
/// so a side the divider folded stays lit; the tooltip says what is on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SideSegment {
    pub side: LaneSide,
    pub ink: SegmentInk,
    pub refusal: Option<SideRefusal>,
    view: LaneView,
}

impl SideSegment {
    /// The control's two segments, left to right.
    #[must_use]
    pub fn pair(state: &FlowHeaderState) -> [Self; 2] {
        [LaneSide::Trail, LaneSide::Tape].map(|side| Self::of(side, state))
    }

    #[must_use]
    pub fn of(side: LaneSide, state: &FlowHeaderState) -> Self {
        let view = state.view;
        let held = state.market_held;
        Self {
            side,
            ink: match (held, side) {
                (true, LaneSide::Tape) => SegmentInk::MarketClosed,
                _ if view.shows(side) => SegmentInk::Lit,
                _ => SegmentInk::Unlit,
            },
            refusal: match (held, side) {
                (true, LaneSide::Tape) => Some(SideRefusal::MarketClosed),
                // The tape is away, so the trail is what is left showing.
                (true, LaneSide::Trail) => Some(SideRefusal::LastSideShowing),
                _ => view
                    .toggled(side)
                    .is_none()
                    .then_some(SideRefusal::LastSideShowing),
            },
            view,
        }
    }

    /// The word beside the glyph, and the control's name in the scene.
    #[must_use]
    pub fn word(self) -> &'static str {
        if self.ink == SegmentInk::MarketClosed {
            MARKET_CLOSED_WORD
        } else {
            side_word(self.side)
        }
    }

    /// What a left click asks for: nothing while the segment refuses.
    #[must_use]
    pub fn click(self) -> Option<HeaderIntent> {
        if self.refusal.is_some() {
            return None;
        }
        self.view.toggled(self.side).map(HeaderIntent::SetView)
    }

    /// What the tooltip adds to the name and the key: why it refuses.
    #[must_use]
    pub fn note(self) -> Option<&'static str> {
        self.refusal.map(SideRefusal::note)
    }

    /// What its side shows, whatever the key reads.
    #[must_use]
    pub fn description(self) -> &'static str {
        side_description(self.side)
    }
}

/// A rail's name in the scene: what a click on it brings back.
#[must_use]
pub fn rail_word(closed: LaneSide) -> &'static str {
    match closed {
        LaneSide::Trail => "Trail rail",
        LaneSide::Tape => "Tape rail",
    }
}

/// A rail's hover hint: what a click and a drag on it do.
#[must_use]
pub fn rail_hint(closed: LaneSide) -> &'static str {
    match closed {
        LaneSide::Trail => "click to show the candles again, or drag right",
        LaneSide::Tape => "click to show the tape again, or drag left",
    }
}

pub const MARKET_FOLD_SETTING: &str = "Fold the tape while the market is closed";
pub const MARKET_FOLD_SETTING_HOVER: &str = "beside the candles, while the feed is quiet or offline; the first print brings it back. Off, or with the tape alone, the tape stays up to a seam at the last print";

/// What the tape's segment reads while the market holds it away.
pub const MARKET_CLOSED_WORD: &str = "Market closed";

/// Width of the gear's glyph.
pub const SEGMENT_GLYPH_PX: f32 = 14.0;
/// Diameter of a key's dot, which stands where a glyph would.
pub const KEY_DOT_PX: f32 = 5.0;
/// A key's height on the band: the Trail and Tape keys and the gear alike.
pub const SEGMENT_HEIGHT_PX: f32 = 20.0;
/// The gap between the Trail and Tape keys; no frame encloses the pair.
pub const SEGMENT_GAP_PX: f32 = 4.0;
/// A worded key's padding either side of its dot.
const SEGMENT_PAD_PX: f32 = 4.0;
pub const SEGMENT_WORD_GAP_PX: f32 = 5.0;
/// The gear's key: its glyph and 3 px either side, with no body.
pub const GEAR_KEY_PX: f32 = 2.0 * 3.0 + SEGMENT_GLYPH_PX;
pub const GEAR_END_PX: f32 = GROUP_GAP_PX + GEAR_KEY_PX;
/// The rule between the mark and the keys: 1 px wide, this tall.
pub const MARK_RULE_PX: f32 = 1.0;
pub const MARK_RULE_HEIGHT_PX: f32 = 14.0;

/// What the mark takes on the band, its text this wide: the text, a group gap
/// and the rule after it. No mark, no rule.
#[must_use]
pub fn mark_px(text_px: f32) -> f32 {
    if text_px > 0.0 {
        text_px + GROUP_GAP_PX + MARK_RULE_PX
    } else {
        0.0
    }
}

/// A key's width: its padded dot and a word this wide beside it, or, with no
/// word, a bare key as wide as it is tall, so a hand still hits the small dot.
#[must_use]
pub fn segment_px(word_px: Option<f32>) -> f32 {
    word_px.map_or(SEGMENT_BARE_PX, |word| {
        SEGMENT_DOT_PX + SEGMENT_WORD_GAP_PX + word
    })
}

/// Where a key's dot centres from its left edge: in its padding beside a word, else mid-key.
#[must_use]
pub fn key_dot_inset(worded: bool) -> f32 {
    if worded {
        SEGMENT_DOT_PX / 2.0
    } else {
        SEGMENT_BARE_PX / 2.0
    }
}

const SEGMENT_DOT_PX: f32 = 2.0 * SEGMENT_PAD_PX + KEY_DOT_PX;
const SEGMENT_BARE_PX: f32 = SEGMENT_HEIGHT_PX;

/// What the words beside the dots add to the band, these words being this wide.
#[must_use]
pub fn side_words_px(words: [f32; 2]) -> f32 {
    words
        .map(|word| segment_px(Some(word)) - SEGMENT_BARE_PX)
        .iter()
        .sum()
}

/// How far along its range a bubble scale stands, `0..=1`: the glyph's largest
/// dot grows by it.
#[must_use]
pub fn sample_fraction(scale: f32) -> f32 {
    let range = MAX_BUBBLE_DISPLAY_SCALE - MIN_BUBBLE_DISPLAY_SCALE;
    ((scale - MIN_BUBBLE_DISPLAY_SCALE) / range).clamp(0.0, 1.0)
}

/// A sample's diameter at this scale: it grows with what it controls.
#[must_use]
pub fn sample_diameter_px(scale: f32) -> f32 {
    let range = MAX_BUBBLE_DISPLAY_SCALE - MIN_BUBBLE_DISPLAY_SCALE;
    SAMPLE_MIN_DIAMETER_PX + (scale - MIN_BUBBLE_DISPLAY_SCALE) / range * SAMPLE_DIAMETER_RANGE_PX
}

/// The scale a double click on a sample returns to.
pub const SAMPLE_RESET_SCALE: f32 = DEFAULT_BUBBLE_DISPLAY_SCALE;

/// The scale a sample dragged `up_px` above where it was pressed shows, from
/// the scale it had then: up grows, and the range holds.
#[must_use]
pub fn sample_dragged_scale(pressed_at: f32, up_px: f32) -> f32 {
    (pressed_at + up_px / SAMPLE_DRAG_PX_PER_X)
        .clamp(MIN_BUBBLE_DISPLAY_SCALE, MAX_BUBBLE_DISPLAY_SCALE)
}

/// The scale a bubbles glyph dragged `up_px` above where it was pressed shows,
/// from the scale it had then: up grows, the range holds, and the drag catches
/// on `1x`.
#[must_use]
pub fn dragged_scale(pressed_at: f32, up_px: f32) -> f32 {
    let scale = sample_dragged_scale(pressed_at, up_px);
    if (scale - DEFAULT_BUBBLE_DISPLAY_SCALE).abs() < SAMPLE_CATCH {
        DEFAULT_BUBBLE_DISPLAY_SCALE
    } else {
        scale
    }
}

/// What a bubbles glyph's tooltip adds while a drag on it sets the size.
pub const SIZE_DRAG_HINT: &str = "drag up or down for the size";

/// What the glyph shows below itself while it is dragged, and only then.
#[must_use]
pub fn sample_value_text(scale: f32) -> String {
    format!("{scale:.2}x")
}

/// What a flow pane shows of its tape: its view, and each sample's scale while
/// its target is there to scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlowHeaderState {
    /// The stored view, which the segments light and switch.
    pub view: LaneView,
    /// The side on screen, the market's hold included; capsules and labels follow it.
    pub shown_view: LaneView,
    /// The market holds the tape away: it reads so, and both segments refuse.
    pub market_held: bool,
    pub candle_sample: Option<f32>,
    pub tape_sample: Option<f32>,
    /// How much market time the tape shows, and what following the bars works
    /// out to while the frame knows.
    pub window: LaneWindow,
    pub window_reference_ms: Option<i64>,
    /// The window the asset files, which a double click returns to and a pick
    /// is judged against ([`quantick_orderflow::lane_window_pick`]).
    pub window_setting: LaneWindow,
}

impl FlowHeaderState {
    #[must_use]
    pub fn sample_of(&self, side: CapsuleSide) -> Option<f32> {
        match side {
            CapsuleSide::Candles => self.candle_sample,
            CapsuleSide::Tape => self.tape_sample,
            CapsuleSide::Time => None,
        }
    }

    /// What this lane shows, with each sample's scale while it may be scaled.
    #[must_use]
    pub fn of(
        lane: &quantick_orderflow::LiveLaneStyle,
        candle_sample: Option<f32>,
        tape_sample: Option<f32>,
        window_reference_ms: Option<i64>,
        window_setting: LaneWindow,
    ) -> Self {
        Self {
            view: lane.view(),
            shown_view: lane.shown_view(),
            market_held: lane.market_held(),
            candle_sample,
            tape_sample,
            window: lane.window,
            window_reference_ms,
            window_setting,
        }
    }
}

/// What a flow pane's header line keeps at a given width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeaderFit {
    pub mark: bool,
    /// The job slot, left of the chip.
    pub slot: bool,
    /// The chip at all: three dots.
    pub chip: bool,
    pub chip_words: bool,
    /// The words beside the view control's glyphs.
    pub side_words: bool,
}

/// What the band always keeps at its barest: the two keys without their words,
/// then the gear's end.
pub const FLOW_CONTROLS_PX: f32 = 2.0 * SEGMENT_BARE_PX + SEGMENT_GAP_PX + GEAR_END_PX;
/// The lamp's key, as bare as the gear's, standing right of it.
pub const LAMP_KEY_PX: f32 = GEAR_KEY_PX;
pub const LAMP_END_PX: f32 = SEGMENT_GAP_PX + LAMP_KEY_PX;

/// The band's bare controls, the lamp's included where the theme offers it.
#[must_use]
pub fn flow_controls_px(lamp: bool) -> f32 {
    FLOW_CONTROLS_PX + if lamp { LAMP_END_PX } else { 0.0 }
}

impl HeaderControl {
    /// A section's header, as the flow pane's line lists it, on screen or not.
    #[must_use]
    pub const fn section(section: PanelSection) -> Self {
        Self::Settings(PanelControl::Section(section))
    }
}

/// The layer glyph a section of the panel configures, for the gear's menu: the
/// right click that opens that section from a capsule's glyph.
#[must_use]
pub const fn section_layer(section: PanelSection) -> LayerToggle {
    match section {
        PanelSection::L2 => LayerToggle::Heatmap,
        PanelSection::Bubbles => LayerToggle::Bubbles,
    }
}

/// A status label's first words, for a section's header: `book live`, with no
/// generation or reason.
#[must_use]
pub fn book_headline(status: &quantick_orderflow::engine::CaptureStatus) -> String {
    let label = status.label();
    label.split(" · ").next().unwrap_or_default().to_owned()
}

/// The panel section that configures a layer. The strip reads the same book the
/// depth map draws, so one section configures both.
#[must_use]
pub fn layer_section(layer: ChartLayer) -> PanelSection {
    match layer {
        ChartLayer::Bubbles | ChartLayer::TapeBubbles => PanelSection::Bubbles,
        _ => PanelSection::L2,
    }
}

/// The widths a flow pane's band has to fit. An absent item is zero.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct HeaderWidths {
    pub strip: f32,
    pub mark: f32,
    /// The band's keys and gear at their barest ([`FLOW_CONTROLS_PX`]), the
    /// gap between them included; zero without a tape.
    pub controls: f32,
    pub side_words: f32,
    pub slot: f32,
    pub chip_with_words: f32,
    pub chip_dots: f32,
    /// The market holds the tape: the side words are the fold's only trace.
    pub market_held: bool,
}

/// What an item takes on a line where items stand `gap` apart: its width and the
/// gap after it, or nothing for an item that is not there.
#[must_use]
pub(crate) fn item_px(width: f32, gap: f32) -> f32 {
    if width > 0.0 { width + gap } else { 0.0 }
}

/// The narrow rule of a flow pane's band, in the order things go: the slot, then
/// the words beside the view control's glyphs, then the mark, then the chip's
/// words, then the chip's dots. While the market holds the tape its words outlast
/// the status: "Market closed" is all that says where the tape went.
#[must_use]
pub fn flow_fit(widths: &HeaderWidths) -> HeaderFit {
    let item = |width: f32| item_px(width, GROUP_GAP_PX);
    let mark = item(widths.mark);
    let fits = |extra: f32| widths.controls + extra <= widths.strip;
    let (full_chip, dots) = (item(widths.chip_with_words), item(widths.chip_dots));
    let slot = fits(widths.side_words + mark + full_chip + item(widths.slot));
    let (side_words, kept) = if widths.market_held {
        let keep = fits(widths.side_words);
        (keep, if keep { widths.side_words } else { 0.0 })
    } else {
        (fits(widths.side_words + mark + full_chip), 0.0)
    };
    let keep_mark = fits(kept + mark + full_chip);
    let chip_words = fits(kept + full_chip);
    let chip = chip_words || fits(kept + dots);
    HeaderFit {
        // The mark goes before the chip's words, but with no chip to make room
        // for it answers only to its own width.
        mark: keep_mark,
        slot: slot && widths.slot > 0.0,
        chip: chip && widths.chip_dots > 0.0,
        chip_words: chip_words && widths.chip_with_words > 0.0,
        side_words: side_words && widths.side_words > 0.0,
    }
}

/// The chart side a capsule floats over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapsuleSide {
    Candles,
    Tape,
    /// A timeframe pane: one side, candles only.
    Time,
}

impl CapsuleSide {
    /// The layers this side's capsule switches, left to right: a flow side's
    /// bubbles then its L2. The trail's goes on to its footprint and ends with
    /// the strip, against the divider the strip stands beside.
    #[must_use]
    pub fn toggles(self) -> &'static [LayerToggle] {
        match self {
            Self::Candles => &[
                LayerToggle::Bubbles,
                LayerToggle::Heatmap,
                LayerToggle::Footprint,
                LayerToggle::LiveStrip,
            ],
            Self::Tape => &[LayerToggle::TapeBubbles, LayerToggle::TapeHeatmap],
            Self::Time => &[LayerToggle::Footprint],
        }
    }

    /// The size this side's bubbles glyph carries, if any.
    fn sample(self, toggle: LayerToggle) -> Option<BubbleSample> {
        match (self, toggle) {
            (Self::Candles, LayerToggle::Bubbles) => Some(BubbleSample::Candle),
            (Self::Tape, LayerToggle::TapeBubbles) => Some(BubbleSample::Tape),
            _ => None,
        }
    }
}

/// One glyph of a capsule: a click switches its layer, and a drag on a bubbles
/// glyph sets the size it carries, while there is something to size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CapsuleItem {
    pub glyph: LayerGlyph,
    pub sample: Option<(BubbleSample, f32)>,
    /// The sample right of a bubbles glyph.
    pub dot: Option<SampleDot>,
}

/// The sample bubble right of a bubbles glyph: a drag sets the size, a double
/// click returns it to `1x`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SampleDot {
    At(BubbleSample, f32),
    /// Its bubbles are switched off by hand: nothing to scale, so it takes no
    /// hand and no scene entry, and its ink says why.
    Off,
}

/// What one chart side's capsule holds this frame: only what a hand can switch.
/// A layer the data blocks is left out until the data arrives.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Capsule {
    items: [Option<CapsuleItem>; CAPSULE_MAX_ITEMS],
}

impl Capsule {
    /// `glyph` reads each layer of the side; `scale` is the side's sample scale
    /// while its target may be scaled.
    #[must_use]
    pub fn of(
        side: CapsuleSide,
        glyph: impl Fn(LayerToggle) -> LayerGlyph,
        scale: Option<f32>,
    ) -> Self {
        let mut items = [None; CAPSULE_MAX_ITEMS];
        let mut slots = items.iter_mut();
        for &toggle in side.toggles() {
            let glyph = glyph(toggle);
            if glyph.blocked.is_some() {
                continue;
            }
            if let Some(slot) = slots.next() {
                let sample = side.sample(toggle).zip(scale);
                let dot = match (side.sample(toggle), scale, glyph.on) {
                    (Some(which), Some(scale), _) => Some(SampleDot::At(which, scale)),
                    (Some(_), None, false) => Some(SampleDot::Off),
                    _ => None,
                };
                *slot = Some(CapsuleItem { glyph, sample, dot });
            }
        }
        Self { items }
    }

    /// The slots, left to right.
    pub fn items(&self) -> impl Iterator<Item = CapsuleItem> + '_ {
        self.items.iter().copied().flatten()
    }

    /// With nothing left to switch, the capsule is not painted at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items().next().is_none()
    }

    /// The whole capsule's width, frame included.
    #[must_use]
    pub fn width_px(&self) -> f32 {
        let count = self.items().count() as f32;
        let dots = self.items().filter(|item| item.dot.is_some()).count() as f32;
        count * GLYPH_SLOT_PX
            + (count - 1.0).max(0.0) * SLOT_GAP_PX
            + dots * (SLOT_GAP_PX + SAMPLE_SLOT_PX)
            + 2.0 * CAPSULE_FRAME_X_PX
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneHeader {
    /// The pane's name, when it needs one; a time pane's bars already say what it is.
    pub mark: Option<&'static str>,
    /// The bars this pane builds, as the bars control reads: the kind and its
    /// parameter, "Time · 5m" as "Tick · 2000".
    pub bars_text: String,
}

impl PaneHeader {
    #[must_use]
    pub fn of(identity: PaneIdentity, bars: BarConfiguration) -> Self {
        Self {
            mark: (identity == PaneIdentity::OrderFlow).then_some(ORDER_FLOW_MARK),
            bars_text: format!("{} · {}", bars.kind_name(), bars.parameter_summary()),
        }
    }
}

#[cfg(test)]
#[path = "pane_header_tests.rs"]
mod pane_header_tests;
