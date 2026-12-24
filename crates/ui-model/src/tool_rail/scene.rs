//! Headless scene builders for the drawing tool rail, its family flyout,
//! pinned favorites star badge, scroll chevrons, and drop-dock preview.
//!
//! Coordinates are window points `[left, top, right, bottom]`; the painter
//! blits at the origin.

use quantick_appearance::color::with_opacity;
use quantick_appearance::contrast::ACTIVE_TINT_ALPHA;
use quantick_appearance::scene::{
    Align, FixedFont, FixedRun, Ink, ScenePrim, Stroke, TextMeasure, TextRun,
};
use quantick_appearance::{FontFamily, FontRole, ResolvedTheme, Token};
use quantick_chart_interaction::scripted_hand::Area;
use quantick_chart_interaction::tool_rail::{TOOLBOX_MARGIN_PX, ToolboxDock};
use quantick_drawings::DrawingTool;
use quantick_drawings::arming::Tool;

/// Phosphor icon codepoints painted directly by the rail scene; pinned to
/// `egui_phosphor::regular` by the app's pin tests.
pub const DOTS_SIX: &str = "\u{E794}";
pub const DOTS_SIX_VERTICAL: &str = "\u{EAE2}";
pub const STAR: &str = "\u{E46A}";
pub const CARET_UP: &str = "\u{E13C}";
pub const CARET_DOWN: &str = "\u{E136}";
pub const CARET_LEFT: &str = "\u{E138}";
pub const CARET_RIGHT: &str = "\u{E13A}";

/// Inset of a separator hairline from each rail edge, so the rule floats.
pub const TOOLBOX_SEPARATOR_INSET_PX: f32 = 8.0;
/// Grip glyph font size.
pub const TOOLBOX_GRIP_GLYPH_PX: f32 = 14.0;
/// Flyout row corner radius, columns, and font sizes.
pub const FLYOUT_ROW_RADIUS_PX: f32 = 4.0;
pub const FLYOUT_GLYPH_CENTER_X_PX: f32 = 12.0;
pub const FLYOUT_NAME_X_PX: f32 = 26.0;
pub const FLYOUT_SHORTCUT_INSET_PX: f32 = 6.0;
pub const FLYOUT_GLYPH_PX: f32 = 18.0;
/// Side of the icon box in a flyout row — the smallest box a vector icon is
/// ever painted into, and therefore the size the icon guards measure against.
pub const FLYOUT_ICON_BOX_PX: f32 = FLYOUT_GLYPH_PX - 4.0;
pub const FLYOUT_NAME_TEXT_PX: f32 = 12.0;
pub const FLYOUT_SHORTCUT_TEXT_PX: f32 = 11.0;
pub const FLYOUT_STAR_PX: f32 = 9.0;
pub const FLYOUT_STAR_RIGHT_INSET_PX: f32 = 10.0;
/// Width the star column reserves at the row's right end; the shortcut label
/// right-aligns just left of it.
pub const FLYOUT_STAR_SLOT_PX: f32 = 20.0;
/// The corner star badge marking a pinned button in the rail's favorites section.
pub const FAVORITE_BADGE_PX: f32 = 8.0;
pub const FAVORITE_BADGE_INSET_PX: f32 = 3.0;
/// Side and inset of the caret triangle on a family slot.
pub const CARET_SIDE_PX: f32 = 5.0;
pub const CARET_INSET_PX: f32 = 3.0;
/// Badge pill geometry (§2.5 of the spec).
pub const BADGE_HEIGHT_PX: f32 = 12.0;
pub const BADGE_RADIUS_PX: f32 = 3.0;
pub const BADGE_TEXT_PX: f32 = 9.0;
pub const BADGE_PAD_X_PX: f32 = 3.0;
pub const BADGE_CORNER_INSET_PX: f32 = 2.0;
/// Chevron glyph size on the scrolling band.
pub const BAND_ARROW_GLYPH_PX: f32 = 12.0;
/// Stroke width and anchor-dot radius ratio for vector tool icons.
pub const ICON_STROKE_WIDTH_PX: f32 = 1.4;
pub const ICON_DOT_RADIUS_RATIO: f32 = 1.9 / 18.0;

fn centre([left, top, right, bottom]: [f32; 4]) -> [f32; 2] {
    [(left + right) * 0.5, (top + bottom) * 0.5]
}

fn active_tint(theme: &ResolvedTheme) -> Ink {
    Ink::Rgba(with_opacity(theme.color(Token::Accent), ACTIVE_TINT_ALPHA))
}

/// Chart-facing hairline of the rail: the only stroke the rail paints.
#[must_use]
pub fn rail_edge(dock: ToolboxDock, [left, top, right, bottom]: [f32; 4]) -> ScenePrim {
    let segment = match dock {
        ToolboxDock::Left => [[right, top], [right, bottom]],
        ToolboxDock::Top => [[left, bottom], [right, bottom]],
        ToolboxDock::Bottom => [[left, top], [right, top]],
    };
    ScenePrim::Segment(
        segment,
        Stroke {
            width: 1.0,
            ink: Token::Border.into(),
        },
    )
}

/// The drag grip dots on the rail: always running across the rail.
#[must_use]
pub fn grip(rect: [f32; 4], vertical: bool, hot: bool) -> ScenePrim {
    let glyph = if vertical {
        DOTS_SIX
    } else {
        DOTS_SIX_VERTICAL
    };
    let ink = if hot {
        Token::TextMuted
    } else {
        Token::TextFaint
    };
    ScenePrim::Text(TextRun {
        at: centre(rect),
        text: glyph.to_owned(),
        ink: ink.into(),
        align: Align::Centre,
        font: FontRole::Body,
        size: TOOLBOX_GRIP_GLYPH_PX,
    })
}

/// A 1 px separator hairline across the rail, floated off both edges.
#[must_use]
pub fn separator(rect @ [left, top, right, bottom]: [f32; 4], vertical: bool) -> ScenePrim {
    let inset = TOOLBOX_SEPARATOR_INSET_PX - TOOLBOX_MARGIN_PX;
    let [cx, cy] = centre(rect);
    let segment = if vertical {
        [[left + inset, cy], [right - inset, cy]]
    } else {
        [[cx, top + inset], [cx, bottom - inset]]
    };
    ScenePrim::Segment(
        segment,
        Stroke {
            width: 1.0,
            ink: Token::Border.into(),
        },
    )
}

/// The drop preview: the candidate dock band with an accent line on its
/// chart-facing side.
#[must_use]
pub fn drop_preview(
    target: ToolboxDock,
    [left, top, right, bottom]: [f32; 4],
    theme: &ResolvedTheme,
) -> Vec<ScenePrim> {
    let (band, line) = target.drop_preview(Area::new(left, top, right, bottom));
    let boxed = |area: Area| [area.left, area.top, area.right, area.bottom];
    vec![
        ScenePrim::Rect(boxed(band), 0.0, active_tint(theme)),
        ScenePrim::Rect(boxed(line), 0.0, Token::Accent.into()),
    ]
}

/// A pill badge in a button's trailing-bottom corner (§2.5).
#[must_use]
pub fn badge(
    [_, _, right, bottom]: [f32; 4],
    text: &str,
    ink: Ink,
    measure: &dyn TextMeasure,
) -> Vec<ScenePrim> {
    let [text_width, _] = measure.measure(text, FontRole::Monospace, BADGE_TEXT_PX);
    let width = text_width + 2.0 * BADGE_PAD_X_PX;
    let rect_right = right - BADGE_CORNER_INSET_PX;
    let rect_bottom = bottom - BADGE_CORNER_INSET_PX;
    let rect = [
        rect_right - width,
        rect_bottom - BADGE_HEIGHT_PX,
        rect_right,
        rect_bottom,
    ];
    let mid_y = (rect[1] + rect[3]) * 0.5;
    vec![
        ScenePrim::Rect(rect, BADGE_RADIUS_PX, Token::Inset.into()),
        ScenePrim::Text(TextRun {
            at: [rect[0] + BADGE_PAD_X_PX, mid_y],
            text: text.to_owned(),
            ink,
            align: Align::Left,
            font: FontRole::Monospace,
            size: BADGE_TEXT_PX,
        }),
    ]
}

/// The corner caret triangle on a family slot button.
#[must_use]
pub fn family_caret([_, _, right, bottom]: [f32; 4], armed: bool, hovered: bool) -> ScenePrim {
    let ink = if armed {
        Token::Accent
    } else if hovered {
        Token::TextPrimary
    } else {
        Token::TextFaint
    };
    let cx = right - CARET_INSET_PX;
    let cy = bottom - CARET_INSET_PX;
    ScenePrim::Polygon(
        vec![[cx - CARET_SIDE_PX, cy], [cx, cy], [cx, cy - CARET_SIDE_PX]],
        ink.into(),
    )
}

/// One row of a family flyout: backdrop, icon (glyph or vector), optional
/// favorite star, tool name, and optional right-aligned shortcut.
#[must_use]
pub fn flyout_row(
    rect @ [left, _, right, _]: [f32; 4],
    member: DrawingTool,
    armed: bool,
    hovered: bool,
    favorite: bool,
    theme: &ResolvedTheme,
) -> Vec<ScenePrim> {
    let mut prims = Vec::new();
    if armed {
        prims.push(ScenePrim::Rect(
            rect,
            FLYOUT_ROW_RADIUS_PX,
            active_tint(theme),
        ));
    } else if hovered {
        prims.push(ScenePrim::Rect(
            rect,
            FLYOUT_ROW_RADIUS_PX,
            Token::HoverFill.into(),
        ));
    }
    let glyph_ink: Ink = if armed {
        Token::Accent.into()
    } else {
        Token::TextMuted.into()
    };
    let mid_y = centre(rect)[1];
    let glyph_center = [left + FLYOUT_GLYPH_CENTER_X_PX, mid_y];
    if member.icon_strokes().is_empty() {
        prims.push(ScenePrim::Text(TextRun {
            at: glyph_center,
            text: member.icon().to_owned(),
            ink: glyph_ink,
            align: Align::Centre,
            font: FontRole::Body,
            size: FLYOUT_GLYPH_PX,
        }));
    } else {
        push_vector_icon(
            &mut prims,
            glyph_center,
            FLYOUT_ICON_BOX_PX,
            member,
            glyph_ink,
        );
    }
    if favorite || hovered {
        let star_ink = if favorite {
            Token::Accent
        } else {
            Token::TextFaint
        };
        prims.push(ScenePrim::Text(TextRun {
            at: [right - FLYOUT_STAR_RIGHT_INSET_PX, mid_y],
            text: STAR.to_owned(),
            ink: star_ink.into(),
            align: Align::Centre,
            font: FontRole::Body,
            size: FLYOUT_STAR_PX,
        }));
    }
    prims.push(ScenePrim::Text(TextRun {
        at: [left + FLYOUT_NAME_X_PX, mid_y],
        text: member.name().to_owned(),
        ink: Token::TextPrimary.into(),
        align: Align::Left,
        font: FontRole::Body,
        size: FLYOUT_NAME_TEXT_PX,
    }));
    if let Some(shortcut) = Tool::Drawing(member).shortcut_label() {
        prims.push(ScenePrim::Text(TextRun {
            at: [
                right - FLYOUT_STAR_SLOT_PX - FLYOUT_SHORTCUT_INSET_PX,
                mid_y,
            ],
            text: shortcut,
            ink: Token::TextFaint.into(),
            align: Align::Right,
            font: FontRole::Body,
            size: FLYOUT_SHORTCUT_TEXT_PX,
        }));
    }
    prims
}

fn push_vector_icon(
    prims: &mut Vec<ScenePrim>,
    [cx, cy]: [f32; 2],
    side: f32,
    member: DrawingTool,
    ink: Ink,
) {
    let left = cx - side * 0.5;
    let top = cy - side * 0.5;
    let at = |(x, y): (f32, f32)| [left + x * side, top + y * side];
    let stroke = Stroke {
        width: ICON_STROKE_WIDTH_PX,
        ink,
    };
    for polyline in member.icon_strokes() {
        prims.push(ScenePrim::Line(
            polyline.iter().copied().map(at).collect(),
            stroke,
        ));
    }
    for &dot in member.icon_dots() {
        prims.push(ScenePrim::Circle(
            at(dot),
            side * ICON_DOT_RADIUS_RATIO,
            ink,
        ));
    }
    if let Some(letter) = member.icon_letter() {
        prims.push(ScenePrim::FixedText(FixedRun {
            at: at(letter.at),
            text: letter.text.to_owned(),
            ink,
            align: Align::Centre,
            font: FixedFont {
                family: FontFamily::Proportional,
                size: side * letter.height,
                bold: false,
                italic: false,
            },
            wrap: None,
        }));
    }
}

/// The corner star badge marking a pinned favorite button on the rail.
#[must_use]
pub fn favorite_star([_, top, right, _]: [f32; 4]) -> ScenePrim {
    ScenePrim::Text(TextRun {
        at: [
            right - FAVORITE_BADGE_INSET_PX,
            top + FAVORITE_BADGE_INSET_PX,
        ],
        text: STAR.to_owned(),
        ink: Token::Accent.into(),
        align: Align::TopRight,
        font: FontRole::Body,
        size: FAVORITE_BADGE_PX,
    })
}

/// One navigation chevron at either end of the scrolling tool band.
#[must_use]
pub fn band_chevron(
    rect: [f32; 4],
    vertical: bool,
    leading: bool,
    live: bool,
    hovered: bool,
) -> ScenePrim {
    let glyph = match (vertical, leading) {
        (true, true) => CARET_UP,
        (true, false) => CARET_DOWN,
        (false, true) => CARET_LEFT,
        (false, false) => CARET_RIGHT,
    };
    let ink = if !live {
        Token::TextFaint
    } else if hovered {
        Token::TextPrimary
    } else {
        Token::TextMuted
    };
    ScenePrim::Text(TextRun {
        at: centre(rect),
        text: glyph.to_owned(),
        ink: ink.into(),
        align: Align::Centre,
        font: FontRole::Body,
        size: BAND_ARROW_GLYPH_PX,
    })
}

#[cfg(test)]
#[path = "scene_tests.rs"]
mod tests;
