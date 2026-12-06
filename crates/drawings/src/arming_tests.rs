use super::*;
use crate::DRAWING_TOOLS;

fn tool(id: &str) -> DrawingTool {
    DrawingTool::by_id(id).expect("registered")
}

/// A hand pick toggles only the pencil, the tool a stroke never disarms;
/// every other re-pick, and every fresh pick, arms the tool picked.
#[test]
fn picking_the_armed_pencil_again_puts_it_down() {
    let (brush, rectangle) = (
        Tool::Drawing(tool("brush")),
        Tool::Drawing(tool("rectangle")),
    );
    for (row, armed, picked, expected) in [
        ("pencil re-picked", brush, brush, Tool::Pointer),
        ("other tool re-picked", rectangle, rectangle, rectangle),
        ("pencil picked fresh", rectangle, brush, brush),
        (
            "crosshair re-picked",
            Tool::Crosshair,
            Tool::Crosshair,
            Tool::Crosshair,
        ),
    ] {
        assert_eq!(armed.picked(picked), expected, "{row}");
    }
}

/// Esc leaves the pointer in hand and says whether it put anything down.
#[test]
fn esc_puts_any_tool_but_the_pointer_down() {
    for (row, armed, put_down) in [
        ("nothing armed", Tool::Pointer, false),
        ("crosshair", Tool::Crosshair, true),
        ("pencil", Tool::Drawing(tool("brush")), true),
    ] {
        assert_eq!(armed.put_down(), (Tool::Pointer, put_down), "{row}");
    }
}

/// A tooltip's trailing `(<label>)` names exactly the key the menus print.
/// The Fib extension advertised Shift+F long after giving it up, and Shift+F
/// is *flatten*: the words went stale and nothing failed.
#[test]
fn every_tool_names_itself_and_the_key_it_really_answers_to() {
    for drawing in DRAWING_TOOLS {
        let tool = Tool::Drawing(drawing);
        assert_eq!(tool.drawing_tool(), Some(drawing));
        let advertised = (tool.hover_text().rsplit_once('('))
            .and_then(|(_, tail)| tail.strip_suffix(')'))
            .map(str::to_owned);
        assert_eq!(advertised, tool.shortcut_label(), "{}", tool.name());
    }
}

/// An armed tool clears the context bar so it cannot eat the click that
/// places the next object, except the pencil over a stroke: strokes are
/// restyled between strokes from the bar, which sits clear of the stroke.
#[test]
fn only_the_pencil_keeps_a_strokes_context_bar_while_armed() {
    let (brush, rectangle) = (tool("brush"), tool("rectangle"));
    for (armed, selected, clears, why) in [
        (Tool::Pointer, rectangle, false, "nothing armed"),
        (Tool::Crosshair, brush, false, "nothing armed"),
        (Tool::Drawing(brush), brush, false, "the pencil keeps it"),
        (Tool::Drawing(brush), rectangle, true, "not a shape's"),
        (Tool::Drawing(rectangle), brush, true, "a shape clears it"),
        (Tool::Drawing(rectangle), rectangle, true, "a shape too"),
    ] {
        assert_eq!(armed.clears_context_bar(selected), clears, "{why}");
    }
}

/// A stroke's bar always offers its pencil, lit while that pencil is armed,
/// so the trader can put it down right there.
#[test]
fn a_strokes_bar_offers_its_pencil_lit_while_armed() {
    let (brush, rectangle, text) = (tool("brush"), tool("rectangle"), tool("text"));
    for (armed, selected, offered, why) in [
        (Tool::Pointer, brush, Some(false), "a stroke offers it"),
        (Tool::Drawing(brush), brush, Some(true), "lit in hand"),
        (Tool::Drawing(rectangle), brush, Some(false), "another tool"),
        (Tool::Drawing(text), text, Some(false), "a note's never lit"),
        (Tool::Pointer, rectangle, None, "a shape offers none"),
    ] {
        let face = armed.draw_again(selected);
        assert_eq!(face.map(|face| face.active), offered, "{why}");
        if let Some(face) = face {
            assert_eq!(face.glyph, selected.icon(), "{why}");
            let hover = if face.active {
                PUT_DOWN
            } else {
                selected.hover_text()
            };
            assert_eq!(face.hover, hover, "{why}");
        }
    }
}

/// The armed pencil, and only it, owns a settings bar of its own preset with
/// nothing selected, and tracks the pointer's price on the axis whatever the
/// layer says: a stroke is aimed at a price.
#[test]
fn only_the_armed_pencil_owns_a_bar_and_tracks_the_pointer_price() {
    let (brush, rectangle) = (tool("brush"), tool("rectangle"));
    for (row, armed, bar, price) in [
        ("pointer", Tool::Pointer, None, false),
        ("crosshair", Tool::Crosshair, None, false),
        ("pencil", Tool::Drawing(brush), Some(brush), true),
        (
            "another drawing tool",
            Tool::Drawing(rectangle),
            None,
            false,
        ),
    ] {
        assert_eq!(armed.pencil_bar(), bar, "{row}");
        assert_eq!(armed.shows_pointer_price(), price, "{row}");
    }
}
