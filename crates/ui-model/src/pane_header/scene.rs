//! A pane header's chrome as scene prims, in window points: the strip rule,
//! the indicators button, the flow pane's marked band (backdrop, mark, side
//! segments, bare keys), side headers (plates, window selector, bars control),
//! and docked capsule glyphs and hover patches.
use quantick_appearance::color::rgba_unmultiplied;
use quantick_appearance::scene::{
    Align, Ink, ScenePrim, Span, Spans, Stroke, TextMeasure, TextRun,
};
use quantick_appearance::{BOLD_STRIKE_PX, FontRole, ResolvedTheme, Token};
use quantick_chart::flow_band::plate_word;
use quantick_chart::flow_scene::style_sample::LAMP_LIT;
use quantick_chart::pane_header::HeaderIntent;
use quantick_chart::pane_header::{
    CapsuleSide, GLYPH_SLOT_PX, INDICATORS_GLYPH, INDICATORS_LABEL, KEY_DOT_PX,
    MARK_RULE_HEIGHT_PX, MARK_RULE_PX, SEGMENT_GLYPH_PX, SEGMENT_WORD_GAP_PX, SegmentInk,
    SideSegment, key_dot_inset, mark_px, sample_diameter_px,
};
use quantick_chart_interaction::pane_ask::PaneAsk;
use quantick_workspace::orderflow_panel::{HELP_NAME, LIGHTS_NAME, OrderFlowPanel, PanelControl};

/// The mark: 11.5 pt monospace with .12 em of letter spacing.
pub const MARK_SIZE: f32 = 11.5;
const MARK_LETTER_SPACING: f32 = 1.38;
/// A side's plate: 10 pt monospace with .1 em of letter spacing, its padding and corner.
pub const PLATE_SIZE: f32 = 10.0;
const PLATE_LETTER_SPACING: f32 = 1.0;
pub const PLATE_PADDING: [f32; 2] = [6.0, 2.0];
const PLATE_ROUNDING: f32 = 3.0;
/// The window selector's room either side of its words.
pub const WINDOW_PADDING_X: f32 = 3.0;
/// The bars text and its faint caret.
const BARS_SIZE: f32 = 13.0;
const CARET_SIZE: f32 = 10.0;
const CARET_GAP_PX: f32 = 3.0;
/// The indicators button: 12 pt words, an icon and its gap, its padding.
const INDICATORS_SIZE: f32 = 12.0;
const INDICATORS_ICON_GAP_PX: f32 = 5.0;
const INDICATORS_PADDING_X: f32 = 7.0;
/// A control's hover patch's corner radius.
pub const HOVER_ROUNDING: f32 = 4.0;
/// The outlined sample of bubbles switched off by hand.
const SAMPLE_OFF_DIAMETER_PX: f32 = 12.0;
const SAMPLE_OFF_STROKE_PX: f32 = 1.2;
/// A key's word, and the corners of the gear's well while its panel is open.
pub const SEGMENT_WORD_SIZE: f32 = 11.5;
const SEGMENT_ROUNDING: f32 = 3.0;
/// A lit dot's soft glow, outermost ring first: how far past the dot, how strong;
/// at rest, then under the pointer.
const DOT_GLOW: [(f32, f32); 2] = [(3.0, 0.08), (1.5, 0.2)];
pub const DOT_GLOW_HOVERED: [(f32, f32); 2] = [(3.0, 0.2), (1.5, 0.45)];
/// A key held down dims its dot and word this far: no body to sink.
pub const KEY_PRESSED_OPACITY: f32 = 0.6;
/// The rule after the mark, in the band's ink this strong.
const MARK_RULE_OPACITY: f32 = 0.35;
/// How high the size's value floats over the chart below it.
const VALUE_GAP_PX: f32 = 4.0;
/// Sample value pill text size in reference points.
const VALUE_FONT_SIZE: f32 = 11.0;

/// The rule closing a header strip against the chart below it.
#[must_use]
pub fn rule([left, _, right, bottom]: [f32; 4]) -> ScenePrim {
    ScenePrim::Segment(
        [[left, bottom], [right, bottom]],
        Stroke {
            width: 1.0,
            ink: Token::Border.into(),
        },
    )
}

/// The `ƒx` icon and optional `Indicators` label spans.
#[must_use]
pub fn indicators_spans(word_ink: Option<Ink>) -> Vec<Span> {
    let mut fx = Span::plain(
        INDICATORS_GLYPH,
        Token::TextMuted.into(),
        FontRole::Monospace,
        INDICATORS_SIZE,
    );
    fx.italics = true;
    let mut runs = vec![fx];
    if let Some(ink) = word_ink {
        let mut label = Span::plain(INDICATORS_LABEL, ink, FontRole::Body, INDICATORS_SIZE);
        label.leading_space = INDICATORS_ICON_GAP_PX;
        runs.push(label);
    }
    runs
}

/// Width of the indicators button, with its label or icon-only.
#[must_use]
pub fn indicators_width(words: bool, measure: &dyn TextMeasure) -> f32 {
    let spans = indicators_spans(words.then_some(Token::PaneAction.into()));
    measure.measure_spans(&spans, false)[0] + 2.0 * INDICATORS_PADDING_X
}

/// The indicators button's hover patch and centred spans.
#[must_use]
pub fn indicators_button(
    rect: [f32; 4],
    hovered: bool,
    words: bool,
    measure: &dyn TextMeasure,
) -> Vec<ScenePrim> {
    let mut prims = Vec::with_capacity(2);
    if hovered {
        prims.push(ScenePrim::Rect(
            rect,
            HOVER_ROUNDING,
            Token::BareHover.into(),
        ));
    }
    let colour: Ink = if hovered {
        Token::TextPrimary.into()
    } else {
        Token::PaneAction.into()
    };
    let runs = indicators_spans(words.then_some(colour));
    let [w, h] = measure.measure_spans(&runs, false);
    let at = [
        (rect[0] + rect[2]) / 2.0 - w / 2.0,
        (rect[1] + rect[3]) / 2.0 - h / 2.0,
    ];
    prims.push(ScenePrim::Spans(Spans {
        at,
        runs,
        centred: false,
    }));
    prims
}

/// The flow band's solid backdrop and bottom rule.
#[must_use]
pub fn flow_band_backdrop(strip @ [left, _, right, bottom]: [f32; 4]) -> [ScenePrim; 2] {
    [
        ScenePrim::Rect(strip, 0.0, Token::FlowBand.into()),
        ScenePrim::Segment(
            [[left, bottom - 0.5], [right, bottom - 0.5]],
            Stroke {
                width: 1.0,
                ink: Token::FlowBandRule.into(),
            },
        ),
    ]
}

/// The spaced monospace span for the flow band's mark (e.g. `FLOW`).
#[must_use]
pub fn mark_span(mark: &str) -> Span {
    let mut span = Span::plain(mark, Token::FlowInk.into(), FontRole::Monospace, MARK_SIZE);
    span.letter_spacing = MARK_LETTER_SPACING;
    span
}

/// Measured `[width, height]` of the flow band's mark.
#[must_use]
pub fn mark_size(mark: &str, measure: &dyn TextMeasure) -> [f32; 2] {
    measure.measure_spans(&[mark_span(mark)], false)
}

/// The flow band's mark and the vertical rule beside it.
#[must_use]
pub fn mark_prims(left: f32, center_y: f32, mark: &str, size: [f32; 2]) -> [ScenePrim; 2] {
    let x = left + mark_px(size[0]) - MARK_RULE_PX / 2.0;
    let half = MARK_RULE_HEIGHT_PX / 2.0;
    [
        ScenePrim::Spans(Spans {
            at: [left, center_y - size[1] / 2.0],
            runs: vec![mark_span(mark)],
            centred: false,
        }),
        ScenePrim::Segment(
            [[x, center_y - half], [x, center_y + half]],
            Stroke {
                width: MARK_RULE_PX,
                ink: Ink::Token(Token::FlowInk, MARK_RULE_OPACITY),
            },
        ),
    ]
}

/// The spaced monospace span for a side header's `TRAIL`/`TAPE` plate.
#[must_use]
pub fn plate_span(side: CapsuleSide) -> Span {
    let mut span = Span::plain(
        plate_word(side),
        Token::PaneMark.into(),
        FontRole::Monospace,
        PLATE_SIZE,
    );
    span.letter_spacing = PLATE_LETTER_SPACING;
    span
}

/// Measured `[width, height]` of a side plate's text alone.
#[must_use]
pub fn plate_text_size(side: CapsuleSide, measure: &dyn TextMeasure) -> [f32; 2] {
    measure.measure_spans(&[plate_span(side)], false)
}

/// A side header's outlined plate and centred monospace label.
#[must_use]
pub fn side_plate(rect: [f32; 4], side: CapsuleSide) -> [ScenePrim; 2] {
    [
        ScenePrim::Plate(
            rect,
            [PLATE_ROUNDING; 4],
            Token::Inset.into(),
            Some(Stroke {
                width: 1.0,
                ink: Token::Border.into(),
            }),
        ),
        ScenePrim::Spans(Spans {
            at: [rect[0] + PLATE_PADDING[0], rect[1] + PLATE_PADDING[1]],
            runs: vec![plate_span(side)],
            centred: false,
        }),
    ]
}

/// Words in primary ink followed by a faint caret glyph.
#[must_use]
pub fn caret_spans(words: &str, caret_glyph: &str, dark: bool) -> Vec<Span> {
    let caret_ink = if dark {
        Ink::Token(Token::TextFaint, 0.6)
    } else {
        Token::TextSupport.into()
    };
    let mut caret = Span::plain(caret_glyph, caret_ink, FontRole::Body, CARET_SIZE);
    caret.leading_space = CARET_GAP_PX;
    vec![
        Span::plain(words, Token::TextPrimary.into(), FontRole::Body, BARS_SIZE),
        caret,
    ]
}

/// Measured `[width, height]` of a caret-labelled control's text.
#[must_use]
pub fn caret_size(
    words: &str,
    caret_glyph: &str,
    dark: bool,
    measure: &dyn TextMeasure,
) -> [f32; 2] {
    measure.measure_spans(&caret_spans(words, caret_glyph, dark), false)
}

/// The tape window selector: optional hover patch and centred caret label.
#[must_use]
pub fn window_selector(
    rect: [f32; 4],
    hovered: bool,
    words: &str,
    caret_glyph: &str,
    dark: bool,
    measure: &dyn TextMeasure,
) -> Vec<ScenePrim> {
    let mut prims = Vec::with_capacity(2);
    if hovered {
        prims.push(ScenePrim::Rect(
            rect,
            HOVER_ROUNDING,
            Token::BareHover.into(),
        ));
    }
    let runs = caret_spans(words, caret_glyph, dark);
    let [w, h] = measure.measure_spans(&runs, false);
    let at = [
        (rect[0] + rect[2]) / 2.0 - w / 2.0,
        (rect[1] + rect[3]) / 2.0 - h / 2.0,
    ];
    prims.push(ScenePrim::Spans(Spans {
        at,
        runs,
        centred: false,
    }));
    prims
}

/// The bars control: optional hover patch and either a single pass while
/// rebuilding or a double-struck faux-bold pass at rest.
#[must_use]
pub fn bars_control(
    rect: [f32; 4],
    padding: [f32; 2],
    hovered: bool,
    rebuilding: bool,
    words: &str,
    caret_glyph: &str,
    dark: bool,
) -> Vec<ScenePrim> {
    let mut prims = Vec::with_capacity(3);
    if hovered {
        prims.push(ScenePrim::Rect(
            rect,
            HOVER_ROUNDING,
            Token::BareHover.into(),
        ));
    }
    let at = [rect[0] + padding[0], rect[1] + padding[1]];
    let runs = caret_spans(words, caret_glyph, dark);
    if rebuilding {
        prims.push(ScenePrim::Spans(Spans {
            at,
            runs,
            centred: false,
        }));
    } else {
        prims.push(ScenePrim::Spans(Spans {
            at: [at[0] + BOLD_STRIKE_PX, at[1]],
            runs: runs.clone(),
            centred: false,
        }));
        prims.push(ScenePrim::Spans(Spans {
            at,
            runs,
            centred: false,
        }));
    }
    prims
}

/// The icon font's question mark, gear, and bulb unlit and lit.
const HELP_GLYPH: &str = "\u{E3E8}";
const GEAR_GLYPH: &str = "\u{E270}";
const LAMP_GLYPHS: [&str; 2] = ["\u{E2DC}", "\u{E63C}"];
/// The gear's name, on its tooltip.
pub const GEAR_NAME: &str = "Order flow settings";

/// One bare key at the flow band's right end: a row of [`BAND_KEYS`].
#[derive(Debug, Clone, Copy)]
pub struct BandKey {
    pub control: PanelControl,
    pub name: &'static str,
    /// Its icon while off, then while on.
    glyphs: [&'static str; 2],
    /// On, it lights in the lamp's yellow; else it sinks into a well.
    lights: bool,
    /// Its ink at rest.
    rest: Token,
    offered: fn(&ResolvedTheme) -> bool,
    is_on: fn(&OrderFlowPanel) -> bool,
    pub press: KeyPress,
}

/// What carries out a press on a band key.
#[derive(Debug, Clone, Copy)]
pub enum KeyPress {
    /// The window opens or closes something.
    Ask(PaneAsk),
    /// The panel takes the state the press asks for, with no call and no trace row.
    Set(fn(&mut OrderFlowPanel, bool) -> bool),
}

/// The band's bare keys, left to right, ending at its right edge. The band's
/// width, paint and press all read these rows. The help comes first, so the gear
/// and the lamp keep their place.
pub const BAND_KEYS: &[BandKey] = &[
    BandKey {
        control: PanelControl::Help,
        name: HELP_NAME,
        glyphs: [HELP_GLYPH; 2],
        lights: false,
        rest: Token::FlowKeyUnlitInk,
        offered: |_| true,
        is_on: OrderFlowPanel::help_open,
        press: KeyPress::Set(OrderFlowPanel::set_help),
    },
    BandKey {
        control: PanelControl::Gear,
        name: GEAR_NAME,
        glyphs: [GEAR_GLYPH; 2],
        lights: false,
        rest: Token::FlowGearInk,
        offered: |_| true,
        is_on: OrderFlowPanel::is_open,
        press: KeyPress::Ask(PaneAsk::ToggleFlowSettings),
    },
    BandKey {
        control: PanelControl::Lights,
        name: LIGHTS_NAME,
        glyphs: LAMP_GLYPHS,
        lights: true,
        rest: Token::FlowGearInk,
        offered: ResolvedTheme::has_lit_flow,
        is_on: OrderFlowPanel::lights_on,
        press: KeyPress::Set(OrderFlowPanel::set_lights),
    },
];

/// Whether each of [`BAND_KEYS`] is on, in their order.
pub type KeyStates = [bool; BAND_KEYS.len()];

#[must_use]
pub fn key_states(panel: &OrderFlowPanel) -> KeyStates {
    std::array::from_fn(|at| (BAND_KEYS[at].is_on)(panel))
}

/// The keys `theme` offers, each with whether it is on.
pub fn band_keys(
    states: KeyStates,
    theme: &ResolvedTheme,
) -> impl Iterator<Item = (&'static BandKey, bool)> + Clone {
    (BAND_KEYS.iter().zip(states)).filter(|(key, _)| (key.offered)(theme))
}

impl BandKey {
    /// Whether the key stands in its well, `on` or not.
    #[must_use]
    pub const fn sunk(&self, on: bool) -> bool {
        on && !self.lights
    }

    /// What a click on the key asks for: the state it is not in.
    #[must_use]
    pub const fn click(&self, on: bool) -> HeaderIntent {
        HeaderIntent::SetKey(self.control, !on)
    }

    /// The key's prims in `rect`; `pressed` is [`Self::sunk`] or a held pointer.
    #[must_use]
    pub fn prims(
        &self,
        on: bool,
        rect: [f32; 4],
        pressed: bool,
        hovered: bool,
        scale: f32,
    ) -> Vec<ScenePrim> {
        let glyph = self.glyphs[usize::from(on)];
        let lit = on && self.lights;
        bare_key(rect, glyph, (pressed, hovered), lit, self.rest, scale)
    }
}

/// A bare key on the flow band (the help, the settings gear or the ground's
/// lamp): optional pressed well and top shade lip, and centred glyph, in `rest`
/// ink until hovered or pressed and in the lamp's yellow when `lit`. No glow:
/// at this size it would hide the bulb's shape.
#[must_use]
pub fn bare_key(
    rect: [f32; 4],
    glyph: &str,
    (pressed, hovered): (bool, bool),
    lit: bool,
    rest: Token,
    font_scale: f32,
) -> Vec<ScenePrim> {
    let mut prims = Vec::with_capacity(3);
    let [r, g, b] = LAMP_LIT;
    let ink: Ink = if lit {
        Ink::Rgba(rgba_unmultiplied(r, g, b, u8::MAX))
    } else if pressed || hovered {
        Token::FlowKeyUpInk.into()
    } else {
        rest.into()
    };
    if pressed {
        prims.push(ScenePrim::Rect(
            rect,
            SEGMENT_ROUNDING,
            Token::FlowKeyDown.into(),
        ));
        prims.push(ScenePrim::Segment(
            [
                [rect[0] + SEGMENT_ROUNDING, rect[1] + 1.5],
                [rect[2] - SEGMENT_ROUNDING, rect[1] + 1.5],
            ],
            Stroke {
                width: 1.0,
                ink: Token::FlowKeyDownShade.into(),
            },
        ));
    }
    let center = [(rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0];
    prims.push(ScenePrim::Text(TextRun {
        at: center,
        text: glyph.to_owned(),
        ink,
        align: Align::Centre,
        font: FontRole::Body,
        size: SEGMENT_GLYPH_PX / font_scale,
    }));
    prims
}

/// The outlined ring shown when a bubble sample is switched off.
#[must_use]
pub fn sample_off(center: [f32; 2]) -> ScenePrim {
    ScenePrim::Ring(
        center,
        SAMPLE_OFF_DIAMETER_PX / 2.0,
        Stroke {
            width: SAMPLE_OFF_STROKE_PX,
            ink: Token::Off.into(),
        },
    )
}

/// The filled bubble sample dot at its current scale.
#[must_use]
pub fn sample_dot(center: [f32; 2], scale: f32) -> ScenePrim {
    ScenePrim::Circle(
        center,
        sample_diameter_px(scale) / 2.0,
        Token::TextPrimary.into(),
    )
}

/// The floating scale pill painted below a dragged bubbles glyph.
#[must_use]
pub fn sample_value(
    rect: [f32; 4],
    capsule_height_px: f32,
    text: &str,
    measure: &dyn TextMeasure,
) -> [ScenePrim; 2] {
    let [w, h] = measure.measure(text, FontRole::Monospace, VALUE_FONT_SIZE);
    let x = (rect[0] + rect[2]) / 2.0 - w / 2.0;
    let y = rect[1] + (rect[3] - rect[1]).max(capsule_height_px) + VALUE_GAP_PX;
    [
        ScenePrim::Rect(
            [x - 2.0, y - 2.0, x + w + 2.0, y + h + 2.0],
            2.0,
            Token::Chrome.into(),
        ),
        ScenePrim::Text(TextRun {
            at: [x, y],
            text: text.to_owned(),
            ink: Token::TextPrimary.into(),
            align: Align::TopLeft,
            font: FontRole::Monospace,
            size: VALUE_FONT_SIZE,
        }),
    ]
}

/// The square hover patch behind a docked layer glyph.
#[must_use]
pub fn layer_hover(rect: [f32; 4]) -> ScenePrim {
    let side = GLYPH_SLOT_PX.min(rect[3] - rect[1]);
    let cx = (rect[0] + rect[2]) / 2.0;
    let cy = (rect[1] + rect[3]) / 2.0;
    ScenePrim::Rect(
        [
            cx - side / 2.0,
            cy - side / 2.0,
            cx + side / 2.0,
            cy + side / 2.0,
        ],
        HOVER_ROUNDING,
        Token::BareHover.into(),
    )
}

/// One Trail/Tape key on the flow band: optional lit glow, status dot, and
/// optional label word. `market_closed_ink` is used only when `segment.ink` is
/// [`SegmentInk::MarketClosed`] (already dimmed if `pressed`).
#[must_use]
pub fn side_segment(
    rect: [f32; 4],
    segment: SideSegment,
    words: bool,
    hovered: bool,
    pressed: bool,
    market_closed_ink: Ink,
) -> Vec<ScenePrim> {
    let dim = if pressed { KEY_PRESSED_OPACITY } else { 1.0 };
    let [dot, word_ink] = match segment.ink {
        SegmentInk::Lit => [
            Ink::Token(Token::FlowKeyLitDot, dim),
            Ink::Token(Token::FlowKeyUpInk, dim),
        ],
        SegmentInk::Unlit if hovered => [
            Ink::Token(Token::FlowKeyUnlitDot, dim),
            Ink::Token(Token::FlowKeyUpInk, dim),
        ],
        SegmentInk::Unlit => [
            Ink::Token(Token::FlowKeyUnlitDot, dim),
            Ink::Token(Token::FlowKeyUnlitInk, dim),
        ],
        SegmentInk::MarketClosed => [market_closed_ink, market_closed_ink],
    };
    let center = [rect[0] + key_dot_inset(words), (rect[1] + rect[3]) / 2.0];
    let radius = KEY_DOT_PX / 2.0;
    let mut prims = Vec::with_capacity(4);
    if segment.ink == SegmentInk::Lit {
        let glow = if hovered { DOT_GLOW_HOVERED } else { DOT_GLOW };
        for (past, strength) in glow {
            prims.push(ScenePrim::Circle(
                center,
                radius + past,
                Ink::Token(Token::FlowKeyLitDot, dim * strength),
            ));
        }
    }
    prims.push(ScenePrim::Circle(center, radius, dot));
    if words {
        prims.push(ScenePrim::Text(TextRun {
            at: [center[0] + radius + SEGMENT_WORD_GAP_PX, center[1]],
            text: segment.word().to_owned(),
            ink: word_ink,
            align: Align::Left,
            font: FontRole::Body,
            size: SEGMENT_WORD_SIZE,
        }));
    }
    prims
}

#[cfg(test)]
#[path = "scene_tests.rs"]
mod tests;
