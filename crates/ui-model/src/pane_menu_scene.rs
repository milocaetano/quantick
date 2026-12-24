//! A chart pane's ⋯ button, its dropdown menu rows and separator, and the
//! minimized strip a folded chart collapses into, as scene prims in window
//! points; and where and when its corner button stands. Icon glyph strings come
//! from the caller's icon font.
use quantick_appearance::scene::{Align, FixedFont, FixedRun, Ink, ScenePrim, Stroke, TextMeasure};
use quantick_appearance::{FontFamily, FontRole, Token};
use quantick_chart::geometry::PixelRect;
use quantick_workspace::canvas::{CanvasState, PaneMenuItem, PaneSlot, pane_menu};

/// Hover patch corner radius shared by the ⋯ door, menu rows and strip restore.
const HOVER_ROUNDING_PX: f32 = 4.0;
/// How far below its restore square a folded chart's name starts.
pub const NAME_GAP_PX: f32 = 40.0;
/// Size of the ⋯ button glyph, in fixed points.
const DOOR_GLYPH_PX: f32 = 15.0;
/// Size of menu row icons, labels and strip restore chevron, in fixed points.
const ROW_GLYPH_PX: f32 = 13.0;
/// Size of the folded strip's chart name, in fixed points.
pub const STRIP_NAME_PX: f32 = 12.0;
/// Horizontal insets of a menu row's icon centre and label left edge.
const ROW_ICON_INSET_PX: f32 = 18.0;
const ROW_LABEL_INSET_PX: f32 = 34.0;

/// The red token worn by destructive menu rows and removal outlines.
#[must_use]
pub const fn danger_token(dark: bool) -> Token {
    if dark {
        Token::Sell
    } else {
        Token::WidgetError
    }
}

fn fixed_proportional(size: f32) -> FixedFont {
    FixedFont {
        family: FontFamily::Proportional,
        size,
        bold: false,
        italic: false,
    }
}

/// The ⋯ door at a pane header's right end.
#[must_use]
pub fn menu_button(rect: [f32; 4], highlighted: bool, glyph: &str, ink: Ink) -> Vec<ScenePrim> {
    let mut prims = Vec::with_capacity(2);
    if highlighted {
        prims.push(ScenePrim::Rect(
            rect,
            HOVER_ROUNDING_PX,
            Token::HoverFill.into(),
        ));
    }
    prims.push(ScenePrim::FixedText(FixedRun {
        at: [(rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0],
        text: glyph.to_owned(),
        ink,
        align: Align::Centre,
        font: fixed_proportional(DOOR_GLYPH_PX),
        wrap: None,
    }));
    prims
}

/// The narrowest room beside the time row the corner button still stands in.
const CORNER_MIN_PX: f32 = 20.0;

/// The button at a chart's bottom-right corner, as [`corner_button`] offers it.
#[derive(Debug, Clone, PartialEq)]
pub struct CornerButton {
    /// `[left, top, right, bottom]`, never over the time row.
    pub cell: [f32; 4],
    /// The button lies on the plot, and so on a plate.
    pub on_plot: bool,
    /// The menu row it presses.
    pub item: PaneMenuItem,
    /// Its control id.
    pub id: String,
}

impl CornerButton {
    #[must_use]
    pub fn prims(&self, hovered: bool, glyph: &str, ink: Ink) -> Vec<ScenePrim> {
        let plate = Token::Chrome.into();
        let plate = ScenePrim::Rect(self.cell, HOVER_ROUNDING_PX, plate);
        let mut prims = Vec::from_iter(self.on_plot.then_some(plate));
        prims.extend(menu_button(self.cell, hovered, glyph, ink));
        prims
    }
}

/// Where the corner button of `pane` (`[left, top, right, bottom]`) stands: the
/// corner its price gutter and its `time` row leave free, or where that row runs
/// to the pane's edge, a closed price axis, the plot's own corner above the row.
/// With it, whether that is the plot.
fn corner_cell([left, top, right, bottom]: [f32; 4], time: PixelRect) -> ([f32; 4], bool) {
    if right - time.right >= CORNER_MIN_PX {
        return ([time.right, time.top, right, bottom], false);
    }
    let side = time.bottom - time.top;
    let from = [(time.right - side).max(left), (time.top - side).max(top)];
    ([from[0], from[1], time.right, time.top], true)
}

/// The corner button of the chart drawn in `pane` over its `time` row, only
/// while the pointer is over the chart. A chart whose menu offers neither
/// Maximize nor Restore has none.
#[must_use]
pub fn corner_button(
    pane: [f32; 4],
    time: PixelRect,
    pointer_over: bool,
    slot: PaneSlot,
    state: &CanvasState,
) -> Option<CornerButton> {
    if !pointer_over {
        return None;
    }
    let item = pane_menu(state, slot)
        .into_iter()
        .find(|item| matches!(item, PaneMenuItem::Maximize | PaneMenuItem::Restore))?;
    let (cell, on_plot) = corner_cell(pane, time);
    Some(CornerButton {
        cell,
        on_plot,
        item,
        id: format!("pane_corner.{slot}"),
    })
}

/// The thin horizontal rule above the destructive Remove row.
#[must_use]
pub fn separator([left, top, right, bottom]: [f32; 4]) -> ScenePrim {
    let y = (top + bottom) / 2.0;
    ScenePrim::Segment(
        [[left, y], [right, y]],
        Stroke {
            width: 0.5,
            ink: Token::Border.into(),
        },
    )
}

/// One row of the chart options menu: hover patch, icon and label.
#[must_use]
pub fn menu_row(
    rect: [f32; 4],
    hovered: bool,
    icon: &str,
    label: &str,
    danger: bool,
    dark: bool,
) -> Vec<ScenePrim> {
    let mut prims = Vec::with_capacity(3);
    if hovered {
        prims.push(ScenePrim::Rect(
            rect,
            HOVER_ROUNDING_PX,
            Token::HoverFill.into(),
        ));
    }
    let (icon_ink, text_ink) = if danger {
        let ink = Ink::from(danger_token(dark));
        (ink, ink)
    } else {
        (Token::TextMuted.into(), Token::TextPrimary.into())
    };
    let cy = (rect[1] + rect[3]) / 2.0;
    let font = fixed_proportional(ROW_GLYPH_PX);
    prims.push(ScenePrim::FixedText(FixedRun {
        at: [rect[0] + ROW_ICON_INSET_PX, cy],
        text: icon.to_owned(),
        ink: icon_ink,
        align: Align::Centre,
        font,
        wrap: None,
    }));
    prims.push(ScenePrim::FixedText(FixedRun {
        at: [rect[0] + ROW_LABEL_INSET_PX, cy],
        text: label.to_owned(),
        ink: text_ink,
        align: Align::Left,
        font,
        wrap: None,
    }));
    prims
}

/// A row of the list a handle of folded charts hangs, and the list's least
/// width.
pub const FOLD_ROW_PX: f32 = 30.0;
const FOLD_LIST_PX: f32 = 120.0;
const FOLD_LIST_GAP_PX: f32 = 8.0;
const FOLD_LABEL_INSET_PX: f32 = 8.0;

/// The list's rows for the folded charts `rows`, in their handle's order: each
/// opens its own chart, then the last opens them all in `order`, the one that
/// gives each its size back. A row is what it opens, its words and its control id.
pub fn fold_rows<'a>(
    rows: &'a [(PaneSlot, String)],
    order: &'a [PaneSlot],
) -> impl Iterator<Item = (&'a [PaneSlot], &'a str, String)> {
    let each = rows.iter().map(|(slot, name)| {
        let id = format!("pane_menu.{slot}.{}", PaneMenuItem::Restore.id());
        (std::slice::from_ref(slot), name.as_str(), id)
    });
    let all = rows.first();
    let all = all.map(|(key, _)| (order, "Open all", format!("pane_menu.{key}.open_all")));
    each.chain(all)
}

/// How wide the list stands for these `names`.
#[must_use]
pub fn fold_list_width<'a>(names: impl Iterator<Item = &'a str>, measure: &dyn TextMeasure) -> f32 {
    let width = |name| measure.measure(name, FontRole::Body, ROW_GLYPH_PX)[0];
    let widest = names.map(width).fold(0.0, f32::max);
    (widest + 2.0 * FOLD_LABEL_INSET_PX)
        .max(FOLD_LIST_PX)
        .ceil()
}

/// Where that list hangs, `width` wide, from the `handle` it names, into the
/// `canvas`: beside an upright handle, after it where there is room, and under
/// or over a flat one. A point and what of the list stands there.
#[must_use]
pub fn fold_list_at(handle: [f32; 4], canvas: [f32; 4], width: f32) -> ([f32; 2], Align) {
    let [left, top, right, bottom] = handle;
    let middle = [(left + right) / 2.0, (top + bottom) / 2.0];
    let gap = FOLD_LIST_GAP_PX;
    if right - left > bottom - top {
        if middle[1] < (canvas[1] + canvas[3]) / 2.0 {
            ([middle[0], bottom + gap], Align::TopCentre)
        } else {
            ([middle[0], top - gap], Align::BottomCentre)
        }
    } else if right + width + 2.0 * gap < canvas[2] {
        ([right + gap, middle[1]], Align::Left)
    } else {
        ([left - gap, middle[1]], Align::Right)
    }
}

/// One row of that list: hover patch and label, under a rule where it opens
/// them `all`.
#[must_use]
pub fn fold_row(rect: [f32; 4], hovered: bool, label: &str, all: bool) -> Vec<ScenePrim> {
    let rule = ScenePrim::Rect(
        [rect[0], rect[1], rect[2], rect[1] + 1.0],
        0.0,
        Token::Border.into(),
    );
    let hover = ScenePrim::Rect(rect, HOVER_ROUNDING_PX, Token::HoverFill.into());
    let words = ScenePrim::FixedText(FixedRun {
        at: [rect[0] + FOLD_LABEL_INSET_PX, (rect[1] + rect[3]) / 2.0],
        text: label.to_owned(),
        ink: Token::TextPrimary.into(),
        align: Align::Left,
        font: fixed_proportional(ROW_GLYPH_PX),
        wrap: None,
    });
    (hovered.then_some(hover).into_iter())
        .chain(all.then_some(rule))
        .chain([words])
        .collect()
}

/// A minimized chart's strip: backdrop, edge rule, restore chevron (with hover
/// patch) and the chart name written upwards in a tall strip or across in a
/// flat one. `font_scale` is the theme's scale of [`FontRole::Body`].
#[must_use]
pub fn minimized_strip(
    rect: [f32; 4],
    hovered: bool,
    restore_glyph: &str,
    name: &str,
    font_scale: f32,
    measure: &dyn TextMeasure,
) -> Vec<ScenePrim> {
    let [left, top, right, bottom] = rect;
    let width = right - left;
    let height = bottom - top;
    let tall = height >= width;
    let mut prims = Vec::with_capacity(5);
    prims.push(ScenePrim::Rect(rect, 0.0, Token::Chrome.into()));
    let edge = Stroke {
        width: 1.0,
        ink: Token::Border.into(),
    };
    let seam = if tall {
        [[right - 0.5, top], [right - 0.5, bottom]]
    } else {
        [[left, bottom - 0.5], [right, bottom - 0.5]]
    };
    prims.push(ScenePrim::Segment(seam, edge));
    let side = width.min(height);
    if hovered {
        prims.push(ScenePrim::Rect(
            [left + 2.0, top + 2.0, left + side - 2.0, top + side - 2.0],
            HOVER_ROUNDING_PX,
            Token::HoverFill.into(),
        ));
    }
    prims.push(ScenePrim::FixedText(FixedRun {
        at: [left + side / 2.0, top + side / 2.0],
        text: restore_glyph.to_owned(),
        ink: Token::TextPrimary.into(),
        align: Align::Centre,
        font: fixed_proportional(ROW_GLYPH_PX),
        wrap: None,
    }));
    let [w, h] = measure.measure(name, FontRole::Body, STRIP_NAME_PX / font_scale);
    let name_font = fixed_proportional(STRIP_NAME_PX);
    if tall {
        let at = [(left + right) / 2.0 - h / 2.0, top + NAME_GAP_PX + w];
        prims.push(ScenePrim::RotatedText(
            FixedRun {
                at,
                text: name.to_owned(),
                ink: Token::TextMuted.into(),
                align: Align::TopLeft,
                font: name_font,
                wrap: None,
            },
            -std::f32::consts::FRAC_PI_2,
        ));
    } else {
        let at = [left + NAME_GAP_PX, (top + bottom) / 2.0 - h / 2.0];
        prims.push(ScenePrim::FixedText(FixedRun {
            at,
            text: name.to_owned(),
            ink: Token::TextMuted.into(),
            align: Align::TopLeft,
            font: name_font,
            wrap: None,
        }));
    }
    prims
}

#[cfg(test)]
#[path = "pane_menu_scene_tests.rs"]
mod tests;
