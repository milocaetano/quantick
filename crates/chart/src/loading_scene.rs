//! What [`crate::connection_state`] decides, laid out as paint lists: the
//! overlay over an empty pane, the header's chip and the job slot. All of it
//! grey. The window blits the lists and keeps what only it has: the layer
//! that puts them under a menu, the hover, the press and the motion clock.
use crate::connection_state::{Dot, DotLook, OverlayWords};
use crate::flow_geometry::FlowRect;
use quantick_appearance::color::RgbaExt as _;
use quantick_appearance::scene::{Align, Ink, ScenePrim, Stroke, TextMeasure, TextRun};
use quantick_appearance::{BOLD_STRIKE_PX, FontRole, PremultipliedRgba, ResolvedTheme, Token};

/// The overlay's words start at this share of its height, under the logo.
const TEXT_AT: f32 = 0.66;
const TITLE_PT: f32 = 14.0;
/// Between the verb and the symbol it names.
const SYMBOL_GAP_PX: f32 = 4.0;
const TITLE_GAP_PX: f32 = 6.0;
const META_PT: f32 = 11.0;
const CONTROL_GAP_PX: f32 = 12.0;
const CONTROL_PT: f32 = 12.0;
/// How far the control's hit region reaches past its words.
const CONTROL_HIT_PAD: [f32; 2] = [6.0, 3.0];

/// The chip: 10 pt monospace in a 1 px pill.
const CHIP_PT: f32 = 10.0;
const CHIP_HEIGHT_PX: f32 = 18.0;
const CHIP_PAD_PX: f32 = 7.0;
const DOT_PX: f32 = 6.0;
const DOT_WORD_GAP_PX: f32 = 4.0;
const DOT_GAP_PX: f32 = 8.0;
const DOT_ONLY_GAP_PX: f32 = 6.0;
/// How far a dot's hover reaches past it on either side.
const DOT_HOVER_PAD_PX: f32 = 2.0;
/// The chip's grades of its one ink: the words and a trying dot, a waiting
/// dot, and the pill's border. An ok dot takes the ink whole.
const CHIP_WORD_SHARE: f32 = 0.75;
const CHIP_FAINT_SHARE: f32 = 0.4;
const CHIP_BORDER_SHARE: f32 = 0.35;

/// The slot: a static glyph and 11 pt words.
const SLOT_PT: f32 = 11.0;
const SLOT_ICON_GAP_PX: f32 = 4.0;

/// `text` with clear dots padding a walking step to three, so the words
/// never shift as the dots walk: the whole that is measured, and how many
/// bytes of it are painted.
#[must_use]
pub fn steady(text: &str) -> (String, usize) {
    let dots = text.len() - text.trim_end_matches('.').len();
    let pad = ".".repeat((3 - dots.min(3)) * usize::from(dots > 0));
    (format!("{text}{pad}"), text.len())
}

/// One row of text placed by its top-left corner.
fn run(at: [f32; 2], text: String, ink: PremultipliedRgba, font: FontRole, size: f32) -> ScenePrim {
    ScenePrim::Text(TextRun {
        at,
        text,
        ink: Ink::Rgba(ink),
        align: Align::TopLeft,
        font,
        size,
    })
}

/// `text` broken at spaces into rows no wider than `width`: each row's byte
/// range in `text` and its measured size; one row when it fits.
fn wrap(
    text: &str,
    width: f32,
    (font, size): (FontRole, f32),
    measure: &dyn TextMeasure,
) -> Vec<(std::ops::Range<usize>, [f32; 2])> {
    let whole = measure.measure(text, font, size);
    if whole[0] <= width {
        return vec![(0..text.len(), whole)];
    }
    let measured = |range: std::ops::Range<usize>| {
        let size = measure.measure(&text[range.clone()], font, size);
        (range, size)
    };
    let mut rows = Vec::new();
    let mut row: Option<std::ops::Range<usize>> = None;
    let mut at = 0;
    for word in text.split(' ') {
        let span = at..at + word.len();
        at = span.end + 1;
        row = Some(match row {
            None => span,
            // A run of spaces stays inside the row it follows.
            Some(current) if word.is_empty() => current,
            Some(current) => {
                let longer = current.start..span.end;
                if measure.measure(&text[longer.clone()], font, size)[0] > width {
                    rows.push(measured(current));
                    span
                } else {
                    longer
                }
            }
        });
    }
    rows.extend(row.map(measured));
    rows
}

/// The overlay's one control, laid out: its words and the rect it answers in.
#[derive(Debug, Clone, PartialEq)]
pub struct OverlayControl {
    pub label: String,
    pub hit: FlowRect,
}

/// The overlay's words, laid out; the control is inked when painted, since
/// a hover the window reads after layout decides it.
#[derive(Debug, Clone, PartialEq)]
pub struct Overlay {
    words: Vec<ScenePrim>,
    pub control: Option<OverlayControl>,
}

/// Lay the overlay's group out in `rect`: `{verb} {symbol}`, the meta line
/// under it, and `control` at the foot when given. The group starts at
/// [`TEXT_AT`] of the height, raised until it fits. A title wider than
/// the rect drops the symbol under the verb; a meta line breaks at spaces.
#[must_use]
pub fn overlay(
    rect: FlowRect,
    (symbol, words): (&str, &OverlayWords),
    control: Option<&str>,
    surface: &ResolvedTheme,
    measure: &dyn TextMeasure,
) -> Overlay {
    let (title_ink, meta_ink) = (
        surface.color(Token::LoadingTitle),
        surface.color(Token::LoadingMeta),
    );
    let verb = measure.measure(words.verb, FontRole::Body, TITLE_PT);
    let named = measure.measure(symbol, FontRole::Body, TITLE_PT);
    let one_row = verb[0] + SYMBOL_GAP_PX + named[0];
    // Where the symbol sits from the title's corner, and the title's size.
    let (symbol_at, title) = if one_row <= rect.width() {
        (
            [verb[0] + SYMBOL_GAP_PX, 0.0],
            [one_row, verb[1].max(named[1])],
        )
    } else {
        ([0.0, verb[1]], [verb[0].max(named[0]), verb[1] + named[1]])
    };
    let (padded, painted) = steady(&words.meta);
    let meta_rows = wrap(
        &padded,
        rect.width(),
        (FontRole::Monospace, META_PT),
        measure,
    );
    let meta = meta_rows
        .iter()
        .fold([0.0_f32, 0.0_f32], |[w, h], (_, size)| {
            [w.max(size[0]), h + size[1]]
        });
    let control = control.map(|label| (label, measure.measure(label, FontRole::Body, CONTROL_PT)));
    let mut height = title[1] + TITLE_GAP_PX + meta[1];
    if let Some((_, size)) = control {
        height += CONTROL_GAP_PX + size[1];
    }
    let top = rect.top
        + (rect.height() * TEXT_AT)
            .min(rect.height() - height)
            .max(0.0);
    let centre = (rect.left + rect.right) / 2.0;
    let centred = |width: f32| centre - width / 2.0;
    let corner = [centred(title[0]), top];
    let mut prims = vec![
        run(
            corner,
            words.verb.to_owned(),
            title_ink,
            FontRole::Body,
            TITLE_PT,
        ),
        run(
            [corner[0] + symbol_at[0], corner[1] + symbol_at[1]],
            symbol.to_owned(),
            meta_ink,
            FontRole::Body,
            TITLE_PT,
        ),
    ];
    let (left, mut y) = (centred(meta[0]), top + title[1] + TITLE_GAP_PX);
    for (range, size) in meta_rows {
        // The padding dots stay clear: only the words' own bytes are painted.
        let row = padded[range.start..range.end.min(painted.max(range.start))].to_owned();
        prims.push(run([left, y], row, meta_ink, FontRole::Monospace, META_PT));
        y += size[1];
    }
    let control = control.map(|(label, size)| {
        let at = [centred(size[0]), top + height - size[1]];
        let [pad_x, pad_y] = CONTROL_HIT_PAD;
        OverlayControl {
            label: label.to_owned(),
            hit: FlowRect {
                left: at[0] - pad_x,
                top: at[1] - pad_y,
                right: at[0] + size[0] + pad_x,
                bottom: at[1] + size[1] + pad_y,
            },
        }
    });
    Overlay {
        words: prims,
        control,
    }
}

impl Overlay {
    /// Whether the control lies wholly inside `rect`: a clipped control is
    /// omitted, and the status bar offers it instead.
    #[must_use]
    pub fn control_fits(&self, rect: FlowRect) -> bool {
        self.control.as_ref().is_some_and(|control| {
            let hit = control.hit;
            rect.left <= hit.left
                && hit.right <= rect.right
                && rect.top <= hit.top
                && hit.bottom <= rect.bottom
        })
    }

    /// The words straight on the surface, then the control: in
    /// `connection_action` at rest and `loading_title` while `lit`, struck
    /// twice on a light surface so it reads bold.
    #[must_use]
    pub fn prims(self, lit: bool, surface: &ResolvedTheme) -> Vec<ScenePrim> {
        let mut prims = self.words;
        if let Some(control) = self.control {
            let ink = surface.color(if lit {
                Token::LoadingTitle
            } else {
                Token::ConnectionAction
            });
            let [pad_x, pad_y] = CONTROL_HIT_PAD;
            let at = [control.hit.left + pad_x, control.hit.top + pad_y];
            let strikes: &[f32] = if surface.dark {
                &[0.0]
            } else {
                &[BOLD_STRIKE_PX, 0.0]
            };
            for nudge in strikes {
                let text = control.label.clone();
                prims.push(run(
                    [at[0] + nudge, at[1]],
                    text,
                    ink,
                    FontRole::Body,
                    CONTROL_PT,
                ));
            }
        }
        prims
    }
}

/// The width of the chip with its words, and with its dots alone.
#[must_use]
pub fn chip_widths(dots: &[Dot; 3], measure: &dyn TextMeasure) -> (f32, f32) {
    let words: f32 = dots
        .iter()
        .map(|dot| DOT_PX + DOT_WORD_GAP_PX + word_size(dot.name, measure)[0])
        .sum();
    let pad = 2.0 * CHIP_PAD_PX;
    (
        pad + words + 2.0 * DOT_GAP_PX,
        pad + 3.0 * DOT_PX + 2.0 * DOT_ONLY_GAP_PX,
    )
}

fn word_size(word: &str, measure: &dyn TextMeasure) -> [f32; 2] {
    measure.measure(word, FontRole::Monospace, CHIP_PT)
}

/// How the chip is inked this frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChipLook {
    /// The surface's own ink, graded for every part: on the order-flow band
    /// that is the band's light ink.
    pub ink: PremultipliedRgba,
    /// Write each dot's name beside it.
    pub words: bool,
    /// How lit a pulsing dot is this frame, `0.0..=1.0`.
    pub pulse: f32,
}

/// The chip, with its right edge at `right`, centred on `strip`: a pill, its
/// three dots and, with `words`, their names. Also answers each dot's hover
/// region, which the window turns into a tooltip.
#[must_use]
pub fn chip(
    right: f32,
    strip: FlowRect,
    dots: &[Dot; 3],
    look: ChipLook,
    measure: &dyn TextMeasure,
) -> (Vec<ScenePrim>, [FlowRect; 3]) {
    let ChipLook { ink, words, pulse } = look;
    let (with_words, alone) = chip_widths(dots, measure);
    let width = if words { with_words } else { alone };
    let word_ink = ink.gamma_multiply(CHIP_WORD_SHARE);
    let height = CHIP_HEIGHT_PX.max(if words {
        word_size(dots[0].name, measure)[1] + 4.0
    } else {
        0.0
    });
    let top = (strip.top + strip.bottom) / 2.0 - height / 2.0;
    let (left, bottom) = (right - width, top + height);
    let middle = (top + bottom) / 2.0;
    let border = Stroke {
        width: 1.0,
        ink: Ink::Rgba(ink.gamma_multiply(CHIP_BORDER_SHARE)),
    };
    let mut prims = vec![ScenePrim::RectStroke(
        [left, top, left + width, bottom],
        height / 2.0,
        border,
    )];
    let mut areas = [FlowRect::NOTHING; 3];
    let mut x = left + CHIP_PAD_PX;
    for (dot, area) in dots.iter().zip(&mut areas) {
        let colour = match dot.look {
            DotLook::Faint => ink.gamma_multiply(CHIP_FAINT_SHARE),
            DotLook::Solid => ink,
            DotLook::Pulsing => ink.gamma_multiply(CHIP_WORD_SHARE * pulse),
        };
        prims.push(ScenePrim::Circle(
            [x + DOT_PX / 2.0, middle],
            DOT_PX / 2.0,
            Ink::Rgba(colour),
        ));
        let start = x;
        x += DOT_PX;
        if words {
            let size = word_size(dot.name, measure);
            let at = [x + DOT_WORD_GAP_PX, middle - size[1] / 2.0];
            prims.push(run(
                at,
                dot.name.to_owned(),
                word_ink,
                FontRole::Monospace,
                CHIP_PT,
            ));
            x += DOT_WORD_GAP_PX + size[0];
        }
        *area = FlowRect {
            left: start - DOT_HOVER_PAD_PX,
            top,
            right: x + DOT_HOVER_PAD_PX,
            bottom,
        };
        x += if words { DOT_GAP_PX } else { DOT_ONLY_GAP_PX };
    }
    (prims, areas)
}

/// The slot's content: words, with a static glyph while a job runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slot<'a> {
    pub job: bool,
    pub text: &'a str,
    /// The glyph a running job shows, from the window's icon font.
    pub glyph: &'a str,
}

/// The slot's glyph and words, measured; the glyph only while a job runs.
fn slot_sizes(slot: &Slot<'_>, measure: &dyn TextMeasure) -> (Option<[f32; 2]>, [f32; 2]) {
    let glyph = slot
        .job
        .then(|| measure.measure(slot.glyph, FontRole::Body, SLOT_PT));
    let words = measure.measure(&steady(slot.text).0, FontRole::Body, SLOT_PT);
    (glyph, words)
}

/// How wide a slot is, the walking dots' full width included.
#[must_use]
pub fn slot_width(slot: &Slot<'_>, measure: &dyn TextMeasure) -> f32 {
    let (glyph, words) = slot_sizes(slot, measure);
    words[0] + glyph.map_or(0.0, |glyph| glyph[0] + SLOT_ICON_GAP_PX)
}

/// The slot, with its right edge at `right`, centred on `strip`, in `ink`;
/// the dots padding a walking step stay clear.
#[must_use]
pub fn slot(
    right: f32,
    strip: FlowRect,
    slot: &Slot<'_>,
    ink: PremultipliedRgba,
    measure: &dyn TextMeasure,
) -> Vec<ScenePrim> {
    let (glyph, words) = slot_sizes(slot, measure);
    let mut x = right - slot_width(slot, measure);
    let y = (strip.top + strip.bottom) / 2.0;
    let mut prims = Vec::new();
    if let Some(size) = glyph {
        let text = slot.glyph.to_owned();
        prims.push(run(
            [x, y - size[1] / 2.0],
            text,
            ink,
            FontRole::Body,
            SLOT_PT,
        ));
        x += size[0] + SLOT_ICON_GAP_PX;
    }
    let text = slot.text.to_owned();
    prims.push(run(
        [x, y - words[1] / 2.0],
        text,
        ink,
        FontRole::Body,
        SLOT_PT,
    ));
    prims
}

#[cfg(test)]
#[path = "loading_scene/golden_tests.rs"]
mod golden_tests;
