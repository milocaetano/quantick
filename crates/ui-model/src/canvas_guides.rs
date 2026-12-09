//! Presentation of the workspace's docking destinations; no alternate hit rule.
use quantick_appearance::chrome_scene::FLOAT_OUTLINE_PX;
use quantick_appearance::scene::{Align, Ink, ScenePrim, Stroke, TextMeasure, TextRun};
use quantick_appearance::{FontRole, PremultipliedRgba, Token, Typography};
use quantick_workspace::canvas::{
    self, CanvasPoint, CanvasRect, CanvasState, DOCK_HINT, DockTarget, DropTarget, Edge, PaneSlot,
};

/// How strongly the slot a drop would fill is tinted with the accent, Light
/// then Dark.
const SLOT_TINT: (f32, f32) = (0.30, 0.45);
/// How strongly a destination's zone is tinted, at rest and selected.
const ZONE_TINT: (f32, f32) = (0.06, 0.22);
const ZONE_RADIUS_PX: f32 = 4.0;
const BADGE_RADIUS_PX: f32 = 5.0;
/// A badge's arrow, and its word where it names no edge.
const ARROW_PX: f32 = 22.0;
const WORD_PX: f32 = 11.0;
/// The hint: its words, the plate's padding around them, and how far over
/// the canvas's foot it sits.
const HINT_PX: f32 = 12.0;
const HINT_PAD_PX: [f32; 2] = [20.0, 10.0];
const HINT_LIFT_PX: f32 = 80.0;

pub enum GuideMark {
    Split(Edge),
    Swap,
    Park,
}

pub struct Guide {
    pub zone: CanvasRect,
    pub badge: CanvasRect,
    pub mark: GuideMark,
    pub selected: bool,
}

pub fn guides(
    state: &CanvasState,
    area: CanvasRect,
    held: PaneSlot,
    at: CanvasPoint,
) -> Vec<Guide> {
    let panes = canvas::open_panes(state, area, Some(held));
    let visible = canvas::drop_guides(area, &panes, Some(at));
    visible
        .zones
        .into_iter()
        .map(|(target, zone)| {
            let mark = match target {
                DropTarget::Dock(
                    DockTarget::Canvas(edge) | DockTarget::Beside { side: edge, .. },
                ) => GuideMark::Split(edge),
                DropTarget::Dock(DockTarget::Swap(_)) => GuideMark::Swap,
                DropTarget::Park(_) => GuideMark::Park,
                DropTarget::Float => unreachable!("floating has no drop zone"),
            };
            let badge = CanvasRect::new(
                0.0,
                0.0,
                canvas::DOCK_GUIDE_PX.min(zone.w),
                canvas::DOCK_GUIDE_PX.min(zone.h),
            )
            .centred_in(zone);
            Guide {
                zone,
                badge,
                mark,
                selected: Some(target) == visible.selected,
            }
        })
        .collect()
}

/// The instruction plate stays entirely on the canvas and clear of every destination badge.
pub fn hint_fits(area: CanvasRect, plate: CanvasRect, guides: &[Guide]) -> bool {
    area.x <= plate.x
        && area.y <= plate.y
        && area.right() >= plate.right()
        && area.bottom() >= plate.bottom()
        && guides.iter().all(|guide| {
            let badge = guide.badge;
            plate.right() <= badge.x
                || badge.right() <= plate.x
                || plate.bottom() <= badge.y
                || badge.bottom() <= plate.y
        })
}

impl GuideMark {
    /// The badge's mark, as the window's icon font numbers the arrows, and
    /// its size in points.
    #[must_use]
    pub const fn glyph(&self) -> (&'static str, f32) {
        match self {
            Self::Split(Edge::Left) => ("\u{e058}", ARROW_PX),
            Self::Split(Edge::Right) => ("\u{e06c}", ARROW_PX),
            Self::Split(Edge::Top) => ("\u{e08e}", ARROW_PX),
            Self::Split(Edge::Bottom) => ("\u{e03e}", ARROW_PX),
            Self::Swap => ("Swap", WORD_PX),
            Self::Park => ("Park", WORD_PX),
        }
    }
}

fn bounds(rect: CanvasRect) -> [f32; 4] {
    [rect.x, rect.y, rect.x + rect.w, rect.y + rect.h]
}

fn centre([left, top, right, bottom]: [f32; 4]) -> [f32; 2] {
    [(left + right) / 2.0, (top + bottom) / 2.0]
}

/// A word in the proportional body face at `points`, whatever the theme
/// scales that role to.
fn body(points: f32, typography: &Typography) -> (FontRole, f32) {
    (FontRole::Body, points / typography.scale(FontRole::Body))
}

/// What a chart held over the canvas shows: the slot a drop would fill,
/// tinted more in the `dark` theme, every destination's zone and badge, and
/// the hint, kept inside `area` and off the badges.
#[must_use]
pub fn drop_scene(
    guides: &[Guide],
    area: CanvasRect,
    slot: Option<CanvasRect>,
    dark: bool,
    typography: &Typography,
    measure: &dyn TextMeasure,
) -> Vec<ScenePrim> {
    let accent = |opacity| Ink::Token(Token::Accent, opacity);
    let outline = |ink| Stroke {
        width: FLOAT_OUTLINE_PX,
        ink,
    };
    let mut prims = Vec::new();
    if let Some(slot) = slot {
        let tint = if dark { SLOT_TINT.1 } else { SLOT_TINT.0 };
        prims.push(ScenePrim::Rect(bounds(slot), 0.0, accent(tint)));
        let edge = outline(Token::Accent.into());
        prims.push(ScenePrim::RectStroke(bounds(slot), 0.0, edge));
    }
    let white = Ink::Rgba(PremultipliedRgba::from_rgb(255, 255, 255));
    for guide in guides {
        let hot = guide.selected;
        let (fill, ink) = if hot {
            (Token::Accent.into(), white)
        } else {
            (Token::Chrome.into(), Token::TextPrimary.into())
        };
        let tint = if hot { ZONE_TINT.1 } else { ZONE_TINT.0 };
        let badge = bounds(guide.badge);
        prims.push(ScenePrim::Rect(
            bounds(guide.zone),
            ZONE_RADIUS_PX,
            accent(tint),
        ));
        prims.push(ScenePrim::Rect(badge, BADGE_RADIUS_PX, fill));
        let edge = outline(if hot { ink } else { Token::Border.into() });
        prims.push(ScenePrim::RectStroke(badge, BADGE_RADIUS_PX, edge));
        let (text, points) = guide.mark.glyph();
        let (font, size) = body(points, typography);
        prims.push(ScenePrim::Text(TextRun {
            at: centre(badge),
            text: text.to_owned(),
            ink,
            align: Align::Centre,
            font,
            size,
        }));
    }
    let (font, size) = body(HINT_PX, typography);
    let [width, height] = measure.measure(DOCK_HINT, font, size);
    let at = [area.x + area.w / 2.0, area.bottom() - HINT_LIFT_PX];
    let half = [
        (width + HINT_PAD_PX[0]) * 0.5,
        (height + HINT_PAD_PX[1]) * 0.5,
    ];
    let plate = [
        at[0] - half[0],
        at[1] - half[1],
        at[0] + half[0],
        at[1] + half[1],
    ];
    let [left, top, right, bottom] = plate;
    let placed = CanvasRect::new(left, top, right - left, bottom - top);
    if hint_fits(area, placed, guides) {
        let ground = Token::Chrome.into();
        prims.push(ScenePrim::Rect(plate, (bottom - top) / 2.0, ground));
        prims.push(ScenePrim::Text(TextRun {
            at: centre(plate),
            text: DOCK_HINT.to_owned(),
            ink: Token::TextPrimary.into(),
            align: Align::Centre,
            font,
            size,
        }));
    }
    prims
}

#[cfg(test)]
#[path = "canvas_guides/scene_tests.rs"]
mod scene_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hint_cannot_cover_the_swap_badge_of_a_short_lower_pane() {
        let area = CanvasRect::new(0.0, 0.0, 1000.0, 340.0);
        let mut state = CanvasState::from_preset(canvas::preset("time").unwrap());
        let slot = state.add(canvas::PaneKind::Time, area).unwrap();
        state
            .dock(
                slot,
                DockTarget::Beside {
                    slot: 0,
                    side: Edge::Bottom,
                },
            )
            .unwrap();
        let added = state.add(canvas::PaneKind::Time, area).unwrap();
        let visible = guides(&state, area, added, CanvasPoint::new(500.0, 255.0));
        assert!(
            visible
                .iter()
                .any(|guide| matches!(guide.mark, GuideMark::Swap) && guide.selected)
        );
        assert!(!hint_fits(
            area,
            CanvasRect::new(350.0, 248.0, 300.0, 24.0),
            &visible
        ));
        assert!(hint_fits(
            area,
            CanvasRect::new(350.0, 111.0, 300.0, 24.0),
            &visible
        ));
    }
}
