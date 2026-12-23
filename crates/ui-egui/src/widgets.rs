//! Shared chrome widgets, starting with the four-state icon button.
//!
//! One widget owns the icon-state grammar — idle, hover, active (tinted in
//! the layer's accent), disabled (40% opacity that explains itself on hover)
//! — so the toolbar, the tool rail and the dock's tab strip cannot drift
//! apart. Glyphs come from the bundled Phosphor icon font; ad-hoc emoji are
//! no longer welcome in chrome.

use eframe::egui;
use quantick_appearance::chrome_widgets::{self, IconGlyph};
use quantick_appearance::scene::Ink;

use crate::scene_painter::{self, boxed, premultiplied};
use crate::theme;

pub use quantick_appearance::chrome_widgets::MarkerEdge;
#[cfg(test)]
pub(crate) use quantick_appearance::chrome_widgets::{ICON_DOT_RADIUS_RATIO, ICON_STROKE_WIDTH_PX};

/// Toolbar geometry: a 16 px glyph centred on a 28×28 px hit target.
pub const TOOLBAR_ICON: IconSize = IconSize {
    glyph: 16.0,
    hit: 28.0,
};

/// Rail/tab-strip geometry: a 20 px glyph on a 30×30 px hit target.
pub const RAIL_ICON: IconSize = IconSize {
    glyph: 20.0,
    hit: 30.0,
};

/// Drawing-rail geometry: an 18 px glyph on a 32 px hit target — the 32 px
/// touch target the accessibility contract requires, with enough padding
/// around the glyph that a 44 px rail does not read as cramped.
pub const TOOLRAIL_ICON: IconSize = IconSize {
    glyph: 18.0,
    hit: quantick_chart_interaction::tool_rail::BUTTON_HIT_PX,
};

/// Opacity of a disabled glyph.
const DISABLED_OPACITY: f32 = 0.4;

/// Glyph and hit-target sizes for one icon-button family.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IconSize {
    /// Font size of the glyph, in pixels.
    pub glyph: f32,
    /// Side of the square hit target, in pixels.
    pub hit: f32,
}

/// How one icon button should be painted this frame — the §4 state table,
/// resolved before any egui call so it stays unit-testable.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IconPaint {
    /// Backdrop fill, or `None` for the bare chrome.
    pub fill: Option<egui::Color32>,
    /// Glyph colour, opacity already applied.
    pub glyph: egui::Color32,
}

/// Resolve the §4 state table, in precedence order: disabled beats pressed
/// beats active beats hover beats idle. The focus ring is painted on top of
/// whichever state won — a keyboard affordance, not a state of its own.
#[must_use]
pub fn icon_paint(
    palette: &theme::Palette,
    enabled: bool,
    pressed: bool,
    active: bool,
    hovered: bool,
    accent: egui::Color32,
) -> IconPaint {
    if !enabled {
        return IconPaint {
            fill: None,
            glyph: palette.text_muted().gamma_multiply(DISABLED_OPACITY),
        };
    }
    if pressed {
        return IconPaint {
            fill: Some(theme::press_tint(accent)),
            glyph: accent,
        };
    }
    if active {
        return IconPaint {
            fill: Some(theme::active_tint(accent)),
            glyph: accent,
        };
    }
    if hovered {
        return IconPaint {
            fill: Some(palette.hover_fill()),
            glyph: palette.text_primary(),
        };
    }
    IconPaint {
        fill: None,
        glyph: palette.text_muted(),
    }
}

/// A chrome icon button: one Phosphor glyph, four states, fixed hit target.
pub struct IconButton<'a> {
    glyph: &'a str,
    strokes: quantick_drawings::IconStrokes,
    dots: quantick_drawings::IconDots,
    letter: Option<quantick_drawings::IconLetter>,
    size: IconSize,
    hit: egui::Vec2,
    strong: bool,
    active: bool,
    enabled: bool,
    accent: Option<egui::Color32>,
    hover_text: &'a str,
    disabled_text: &'a str,
    marker_edge: Option<MarkerEdge>,
}

impl<'a> IconButton<'a> {
    /// A button showing `glyph` at the given geometry, idle and enabled.
    #[must_use]
    pub fn new(glyph: &'a str, size: IconSize) -> Self {
        Self {
            glyph,
            strokes: &[],
            dots: &[],
            letter: None,
            size,
            hit: egui::Vec2::splat(size.hit),
            strong: false,
            active: false,
            enabled: true,
            accent: None,
            hover_text: "",
            disabled_text: "",
            marker_edge: None,
        }
    }

    /// Paint this vector icon instead of the glyph when its strokes are
    /// non-empty — registry data from [`quantick_drawings::IconStrokes`] and
    /// [`quantick_drawings::IconDots`], so the button stays one code path for
    /// every tool.
    ///
    /// Strokes, dots and letter arrive together on purpose. They are three
    /// parts of one drawing, and a caller that could ask for the lines alone
    /// would paint a Fib retracement that reads exactly like the extension
    /// beside it — the anchors and the letter are what tell them apart.
    #[must_use]
    pub fn vector_icon(
        mut self,
        strokes: quantick_drawings::IconStrokes,
        dots: quantick_drawings::IconDots,
        letter: Option<quantick_drawings::IconLetter>,
    ) -> Self {
        self.strokes = strokes;
        self.dots = dots;
        self.letter = letter;
        self
    }

    /// Paint a 2 px accent bar on this outer edge while the button is active
    /// — the marker that keeps the armed tool findable in peripheral vision.
    #[must_use]
    pub fn active_marker(mut self, edge: MarkerEdge) -> Self {
        self.marker_edge = Some(edge);
        self
    }

    /// Paint the idle glyph in primary ink, for a strip read at a glance.
    #[must_use]
    pub fn strong(mut self) -> Self {
        self.strong = true;
        self
    }

    /// Whether the button renders in its active (tinted) state.
    #[must_use]
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// The accent that tints the active state — the owning layer's colour.
    #[must_use]
    pub fn accent(mut self, accent: egui::Color32) -> Self {
        self.accent = Some(accent);
        self
    }

    /// Enable or disable the button. Disabled ≠ hidden: the glyph stays at
    /// 40% opacity and [`Self::disabled_explanation`] says why on hover.
    #[must_use]
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Tooltip while the button is enabled.
    #[must_use]
    pub fn hover_text(mut self, text: &'a str) -> Self {
        self.hover_text = text;
        self
    }

    /// Tooltip while the button is disabled — the explanation §3.4 requires.
    #[must_use]
    pub fn disabled_explanation(mut self, text: &'a str) -> Self {
        self.disabled_text = text;
        self
    }

    /// Draw the button and return its response. Clicks only register while
    /// enabled; the disabled state still hovers so it can explain itself.
    pub fn show(self, ui: &mut egui::Ui) -> egui::Response {
        let palette = theme::get(ui.ctx());
        let accent = self.accent.unwrap_or(palette.accent());
        let sense = if self.enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        };
        let (rect, response) = ui.allocate_exact_size(self.hit, sense);
        if ui.is_rect_visible(rect) {
            let paint = icon_paint(
                &palette,
                self.enabled,
                response.is_pointer_button_down_on(),
                self.active,
                response.hovered(),
                accent,
            );
            let idle = self.strong && self.enabled && paint.fill.is_none();
            let ink = if idle {
                palette.text_primary()
            } else {
                paint.glyph
            };
            let glyph = if self.strokes.is_empty() {
                IconGlyph::Glyph {
                    text: self.glyph,
                    size: self.size.glyph,
                }
            } else {
                IconGlyph::Vector {
                    box_size: self.size.glyph,
                    strokes: self.strokes,
                    dots: self.dots,
                    letter: self.letter.map(|l| (l.text, l.at, l.height)),
                }
            };
            let accent_ink = Ink::Rgba(premultiplied(accent));
            let prims = chrome_widgets::icon_button(
                boxed(rect),
                paint.fill.map(|c| Ink::Rgba(premultiplied(c))),
                glyph,
                Ink::Rgba(premultiplied(ink)),
                self.marker_edge
                    .filter(|_| self.active)
                    .map(|e| (e, accent_ink)),
                response.has_focus().then_some(accent_ink),
            );
            scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
        }
        let hover = if self.enabled {
            self.hover_text
        } else {
            self.disabled_text
        };
        if hover.is_empty() {
            response
        } else {
            response.on_hover_text(hover)
        }
    }
}

/// Paint `prompt` centred over a scrim, above every overlay (a drawing's bar
/// too), buttons right, Enter's in the accent; Esc and Enter press theirs.
pub fn ask(ctx: &egui::Context, prompt: &quantick_session::prompt::Prompt) -> Option<usize> {
    ask_noting(ctx, prompt, &mut |_, _| {})
}

/// [`ask`], telling `drawn` where each answer's button stands.
pub(crate) fn ask_noting(
    ctx: &egui::Context,
    prompt: &quantick_session::prompt::Prompt,
    drawn: &mut dyn FnMut(usize, egui::Rect),
) -> Option<usize> {
    let (id, screen, mut chosen) = (
        egui::Id::unique(prompt.id.as_str()),
        ctx.content_rect(),
        None,
    );
    let palette = theme::get(ctx);
    let scrim = egui::Area::new(id.with("scrim")).order(egui::Order::Tooltip);
    scrim.fixed_pos(screen.min).show(ctx, |ui| {
        ui.allocate_exact_size(screen.size(), egui::Sense::click_and_drag())
    });
    let shown = egui::Window::new(prompt.title.as_str())
        .id(id)
        .order(egui::Order::Tooltip)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            ui.label(prompt.body.as_str());
            if let Some(note) = &prompt.note {
                ui.label(
                    egui::RichText::new(note)
                        .small()
                        .color(palette.text_support()),
                );
            }
            let (font, gap) = (egui::TextStyle::Button.resolve(ui.style()), ui.spacing());
            let pad = gap.button_padding.x * 2.0 + gap.item_spacing.x;
            let wide = |label: &String| {
                let galley = ui
                    .fonts_mut(|f| f.layout_no_wrap(label.clone(), font.clone(), palette.accent()));
                galley.size().x + pad
            };
            let width = prompt.buttons.iter().map(wide).sum::<f32>();
            let row = egui::vec2(ui.min_rect().width().max(width), 0.0);
            let layout = egui::Layout::right_to_left(egui::Align::Center);
            ui.allocate_ui_with_layout(row, layout, |ui| {
                for (at, label) in prompt.buttons.iter().enumerate().rev() {
                    let button = if at == prompt.enter {
                        accent_button(&palette, label)
                    } else {
                        egui::Button::new(label.as_str())
                    };
                    let response = ui.add(button);
                    drawn(at, response.rect);
                    chosen = chosen.or(response.clicked().then_some(at));
                }
            });
        });
    if let Some(shown) = shown {
        ctx.move_to_top(shown.response.layer_id);
    }
    let pressed = |key| ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, key));
    if pressed(egui::Key::Escape) {
        Some(prompt.escape)
    } else if pressed(egui::Key::Enter) {
        Some(prompt.enter)
    } else {
        chosen
    }
}

/// The one inline confirm row: the question, Keep, then the `deed` in the
/// warning ink. Keep takes the keyboard as the row opens, so Enter keeps, and
/// Esc keeps while the row holds it. `Some(true)` only when the deed's own
/// button was chosen, `Some(false)` to keep, `None` while unanswered.
pub(crate) fn confirm_row(
    ui: &mut egui::Ui,
    question: &str,
    deed: &str,
    deed_hover: &str,
) -> Option<bool> {
    let palette = theme::get(ui.ctx());
    let (id, pass) = (
        ui.scope_id().with(("confirm_row", question, deed)),
        ui.ctx().cumulative_pass_nr(),
    );
    // Not painted on the pass before: the row has just opened.
    let opened = ui.data_mut(|data| {
        let last = data.get_temp::<u64>(id);
        data.insert_temp(id, pass);
        last.is_none_or(|last| pass > last + 1)
    });
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(question).small());
        let keep = ui.small_button("Keep");
        if opened {
            keep.request_focus();
        }
        let mut delete = ui.small_button(egui::RichText::new(deed).color(palette.warn()));
        if !deed_hover.is_empty() {
            delete = delete.on_hover_text(deed_hover);
        }
        hold_escape(ui, &keep, false);
        hold_escape(ui, &delete, false);
        let escaped = escape_pressed(ui, &keep) || escape_pressed(ui, &delete);
        if keep.clicked() || escaped {
            Some(false)
        } else {
            delete.clicked().then_some(true)
        }
    })
    .inner
}

/// Keep the keyboard on `held` through Esc. egui drops the focus on Esc
/// before any panel draws, and the chart's Esc would then act on the same
/// press; held, the inline row answers it alone. `arrows` keeps the arrow
/// keys a text field's.
pub(crate) fn hold_escape(ui: &egui::Ui, held: &egui::Response, arrows: bool) {
    let filter = egui::EventFilter {
        escape: true,
        horizontal_arrows: arrows,
        vertical_arrows: arrows,
        tab: false,
    };
    ui.memory_mut(|memory| memory.set_focus_lock_filter(held.id, filter));
}

/// Esc, taken only while `held` has the keyboard; the focus goes with it.
pub(crate) fn escape_pressed(ui: &egui::Ui, held: &egui::Response) -> bool {
    let escape = held.has_focus()
        && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    if escape {
        held.surrender_focus();
    }
    escape
}

/// A button in the accent: Enter's answer, or the Save held edits wait for.
pub fn accent_button(palette: &theme::Palette, label: &str) -> egui::Button<'static> {
    let accent = palette.accent();
    egui::Button::new(egui::RichText::new(label).color(accent))
        .fill(theme::active_tint(accent))
        .stroke((1.0, accent.gamma_multiply(0.5)))
}

#[cfg(test)]
mod tests;

/// [`quantick_ui_model::wheel::travel`] over this frame's wheel events.
pub(crate) fn raw_scroll_delta(input: &egui::InputState) -> egui::Vec2 {
    use quantick_ui_model::wheel::{WheelStep, WheelUnit};
    let steps = input.events.iter().filter_map(|event| match event {
        egui::Event::MouseWheel {
            unit,
            delta,
            modifiers,
            ..
        } => Some(WheelStep {
            unit: match unit {
                egui::MouseWheelUnit::Point => WheelUnit::Point,
                egui::MouseWheelUnit::Line => WheelUnit::Line,
                egui::MouseWheelUnit::Page => WheelUnit::Page,
            },
            delta: [delta.x, delta.y],
            shift: modifiers.shift,
        }),
        _ => None,
    });
    let [x, y] = quantick_ui_model::wheel::travel(steps, input.content_rect().height());
    egui::vec2(x, y)
}

/// A modifier or lock key: egui-winit sends its own press, repeated while it
/// is held, but alone it is never a chord.
pub(crate) fn bare_modifier(key: egui::Key) -> bool {
    use egui::Key::{CapsLock, NumLock, ScrollLock, ShiftLeft, SuperRight};
    (ShiftLeft..=SuperRight).contains(&key)
        || matches!(key, CapsLock | NumLock | ScrollLock | egui::Key::Fn)
}

/// Keyboard input a modal holds away from the chrome while it owns the keys.
pub(crate) fn keyboard_event(event: &egui::Event) -> bool {
    matches!(
        event,
        egui::Event::Key { .. }
            | egui::Event::Text(_)
            | egui::Event::Paste(_)
            | egui::Event::Copy
            | egui::Event::Cut
            | egui::Event::Ime(_)
    )
}

/// egui 0.29's focus loss, reported on one pass: 0.38's `lost_focus` also
/// fires the pass after (`id_two_frames_ago`), which would commit twice.
pub(crate) fn lost_focus(response: &egui::Response) -> bool {
    response.lost_focus() && response.ctx.memory(|m| m.had_focus_last_frame(response.id))
}
