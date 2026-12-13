use super::*;
use crate::chart::PriceScale;
use crate::{NoPayload, ValueUnit};

fn with_fill<R>(fill_alpha: u8, body: impl FnOnce(&DrawContext<'_>) -> R) -> R {
    let payload = NoPayload;
    let scale = PriceScale::from_range(0.0, 300.0, 0.0, 300.0);
    let style = DrawingStyle {
        fill_alpha,
        ..DrawingStyle::default()
    };
    let ctxt = DrawContext {
        appearance: quantick_appearance::ResolvedTheme::bundled_dark(),
        payload: &payload,
        anchors: &[],
        scale: &scale,
        px_per_bar: 20.0,
        unit: ValueUnit::Price,
        primary_band: true,
        style,
        selected: false,
        halo: false,
        content_editing: false,
        text: &crate::UNMEASURED,
    };
    body(&ctxt)
}

#[test]
fn an_ellipse_outline_is_inscribed_in_its_box() {
    let corners = [pos2(100.0, 100.0), pos2(300.0, 200.0)];
    let outline = ellipse_outline(corners);
    let box_rect = PxRect::from_two_pos(corners[0], corners[1]).expand(0.01);
    assert_eq!(outline.len(), ELLIPSE_SEGMENTS);
    assert!(outline.iter().all(|point| box_rect.contains(*point)));
    // It touches all four sides: an inscribed ellipse, not a smaller one.
    let widest = outline
        .iter()
        .fold(f32::MIN, |widest, point| widest.max(point.x));
    assert!((widest - 300.0).abs() < 0.01);
}

#[test]
fn an_unfilled_shape_lets_clicks_through_its_middle() {
    let outline = ellipse_outline([pos2(100.0, 100.0), pos2(300.0, 200.0)]);
    let middle = pos2(200.0, 150.0);
    assert!(!with_fill(0, |ctxt| hit_outline(
        &outline, middle, 4.0, ctxt
    )));
    assert!(with_fill(20, |ctxt| hit_outline(
        &outline, middle, 4.0, ctxt
    )));
}

#[test]
fn the_border_is_always_selectable() {
    let outline = ellipse_outline([pos2(100.0, 100.0), pos2(300.0, 200.0)]);
    let on_border = pos2(300.0, 150.0);
    assert!(with_fill(0, |ctxt| hit_outline(
        &outline, on_border, 4.0, ctxt
    )));
}
