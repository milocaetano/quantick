use crate::{DARK, LIGHT, ResolvedTheme, Token};

#[test]
fn light_dresses_the_strip_in_slate_with_darks_inks_and_dark_keeps_its_own() {
    let dark = ResolvedTheme::parse(DARK).unwrap();
    let light = ResolvedTheme::parse(LIGHT).unwrap();
    assert!(
        std::ptr::eq(dark.title_strip(), &dark),
        "Dark has no section"
    );
    let strip = light.title_strip();
    assert_eq!(
        strip.color(Token::TabStrip).to_array(),
        [0x25, 0x2F, 0x37, 255]
    );
    // The logo and its wordmark read exactly as they do in Dark.
    for token in [Token::TextPrimary, Token::Brand] {
        assert_eq!(strip.color(token), dark.color(token), "{}", token.key());
    }
    // The active tab's face stays the theme's own: it is the toolbar sheet.
    assert_eq!(
        strip.color(Token::ToolbarSheet),
        light.color(Token::ToolbarSheet)
    );
    assert_eq!(strip.color(Token::TabBand), light.color(Token::TabBand));
    assert_ne!(
        light.color(Token::TextPrimary),
        dark.color(Token::TextPrimary)
    );
}

#[test]
fn an_authored_light_file_without_the_table_paints_its_own_strip() {
    let authored = "version=1\nname='Mine'\ndark=false\n[colors]\ntab_strip='#E0E0E0'";
    let authored = ResolvedTheme::parse(authored).unwrap();
    assert!(std::ptr::eq(authored.title_strip(), &authored));
    let strip = authored.title_strip().color(Token::TabStrip).to_array();
    assert_eq!(strip, [0xE0, 0xE0, 0xE0, 255]);
}

#[test]
fn an_invalid_strip_color_names_its_section() {
    let source = "version=1\nname='Bad strip'\n[title_strip.colors]\ntab_strip='nope'";
    let error = ResolvedTheme::parse(source).unwrap_err();
    assert!(
        error.field.starts_with("title_strip.colors."),
        "{}",
        error.field
    );
}
