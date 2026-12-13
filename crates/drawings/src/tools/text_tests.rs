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
