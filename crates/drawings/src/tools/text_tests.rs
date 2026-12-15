use super::*;

#[test]
fn an_empty_note_still_shows_something_to_click() {
    let empty = TextPayload::default();
    let (text, color) = shown(
        &empty,
        DrawingStyle::default(),
        quantick_appearance::ResolvedTheme::bundled_dark(),
    );
    assert_eq!(text, PLACEHOLDER);
    assert_eq!(
        color,
        theme::TEXT_MUTED,
        "a placeholder must not read as typed content"
    );
}

#[test]
fn typed_words_are_painted_in_the_objects_own_colour() {
    let payload = TextPayload {
        text: "Daily high".to_owned(),
        ..TextPayload::default()
    };
    let style = DrawingStyle::default();
    let (text, color) = shown(
        &payload,
        style,
        quantick_appearance::ResolvedTheme::bundled_dark(),
    );
    assert_eq!(text, "Daily high");
    assert_eq!(color, style.color);
}

/// Whitespace is not content: a note holding only spaces would otherwise
/// paint as blank and become unfindable.
#[test]
fn a_whitespace_only_note_falls_back_to_the_placeholder() {
    let payload = TextPayload {
        text: "   \n ".to_owned(),
        ..TextPayload::default()
    };
    assert_eq!(
        shown(
            &payload,
            DrawingStyle::default(),
            quantick_appearance::ResolvedTheme::bundled_dark()
        )
        .0,
        PLACEHOLDER
    );
}

#[test]
fn a_preset_carries_the_size_but_never_the_words() {
    let source = TextPayload {
        text: "do not travel".to_owned(),
        size_px: 20.0,
        family: FontFamily::Monospace,
        ..TextPayload::default()
    };
    let exported = source.export_preset().expect("text exports a preset");
    let mut target = TextPayload {
        text: "mine".to_owned(),
        size_px: DEFAULT_TEXT_PX,
        family: FontFamily::Proportional,
        ..TextPayload::default()
    };
    assert!(target.import_preset(&exported));
    assert_eq!(target.size_px, 20.0);
    assert_eq!(target.family, FontFamily::Monospace);
    assert_eq!(target.text, "mine", "the preset must not paste words");
}

#[test]
fn an_out_of_range_preset_size_is_clamped_not_trusted() {
    let mut payload = TextPayload::default();
    let mut table = toml::value::Table::new();
    table.insert("size_px".to_owned(), toml::Value::Float(400.0));
    assert!(payload.import_preset(&toml::Value::Table(table)));
    assert_eq!(payload.size_px, MAX_TEXT_PX);
}

struct Metrics;
impl crate::TextMetrics for Metrics {
    fn size(&self, text: &str, font: FontSpec) -> Px {
        vec2(text.len() as f32 * font.size_px * 0.6, font.size_px)
    }
}

/// What the note puts on the canvas, with the editor open or closed.
fn painted(payload: &TextPayload, content_editing: bool) -> usize {
    let scale = crate::chart::PriceScale::from_range(0.0, 100.0, 0.0, 500.0);
    let anchors = [crate::ChartPoint::at(1.0, 20.0)];
    let theme = quantick_appearance::ResolvedTheme::bundled_dark();
    let ctxt = DrawContext {
        appearance: theme,
        payload,
        anchors: &anchors,
        scale: &scale,
        px_per_bar: 10.0,
        unit: crate::ValueUnit::Price,
        primary_band: true,
        style: DrawingStyle::default(),
        selected: false,
        halo: false,
        content_editing,
        text: &Metrics,
    };
    let mut scene = MarkScene::default();
    Text.paint(
        &mut scene,
        PxRect::from_min_max(Px::ZERO, crate::pos2(900.0, 500.0)),
        DrawingStyle::default(),
        &[crate::pos2(100.0, 400.0)],
        &ctxt,
    );
    scene.shapes.len()
}

/// One note, one placeholder: the object paints "Note" when empty and the
/// editor offers its own, so while the editor holds the words the object
/// stands down; closed again, an empty note says it is there.
#[test]
fn the_note_stops_painting_itself_while_its_editor_is_open() {
    let empty = TextPayload::default();
    assert_eq!(painted(&empty, true), 0, "nothing under the open field");
    assert!(painted(&empty, false) > 0, "findable once nothing edits it");
    let words = TextPayload {
        text: "swing low".to_owned(),
        ..TextPayload::default()
    };
    assert_eq!(painted(&words, true), 0);
}

/// Typing is one edit, not one per keystroke: the editor keeps the note as
/// it was when it opened, and recording that once at close makes undo take
/// the whole note back.
#[test]
fn undo_after_typing_takes_the_whole_note_back() {
    let tool = crate::DrawingTool::by_id("text").expect("the note tool is registered");
    let mut drawings = crate::Drawings::default();
    drawings.place(tool, crate::ChartPoint::at(3.0, 10.0));
    let before = drawings.items()[0].clone();
    for word in ["swing ", "swing low"] {
        let drawing = drawings.selected_mut().expect("the new note is selected");
        tool.set_inline_text(drawing.payload.as_mut(), word.to_owned());
    }
    drawings.record_edit_of(0, before);
    assert_eq!(tool.inline_text(drawings.items()[0].payload.as_ref()), Some("swing low"));
    assert!(drawings.undo());
    assert_eq!(
        tool.inline_text(drawings.items()[0].payload.as_ref()),
        Some(""),
        "one undo, the whole note"
    );
}
