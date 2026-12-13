use crate::{DARK, LIGHT, ResolvedTheme};

const VWAP: (&str, &str) = ("VWAP (cumulative)", "vwap");

#[test]
fn light_inks_the_paper_vwap_and_leaves_dark_and_its_derived_surfaces_alone() {
    let light = ResolvedTheme::parse(LIGHT).unwrap();
    let ink = light.plot_ink(VWAP.0, VWAP.1).map(|ink| ink.to_array());
    assert_eq!(ink, Some([0x2B, 0x36, 0x40, 255]));
    assert_eq!(light.plot_ink(VWAP.0, "other"), None);
    assert_eq!(light.plot_ink("Other", VWAP.1), None);
    // The slate flow pane keeps the script's purple: no inherited table.
    assert_eq!(light.bookmap().plot_ink(VWAP.0, VWAP.1), None);
    assert_eq!(light.title_strip().plot_ink(VWAP.0, VWAP.1), None);
    let dark = ResolvedTheme::parse(DARK).unwrap();
    assert_eq!(dark.plot_ink(VWAP.0, VWAP.1), None);
    assert_eq!(dark.bookmap().plot_ink(VWAP.0, VWAP.1), None);
    // The key names the bundled script's own titles: a rename breaks here.
    let script = include_str!("../../../ui-egui/scripts/vwap_cumulative.pine");
    assert!(script.contains(&format!("indicator(\"{}\"", VWAP.0)));
    assert!(script.contains(&format!("title=\"{}\"", VWAP.1)));
}

#[test]
fn an_authored_ink_without_surface_sections_stays_off_the_derived_surfaces() {
    let source = "version=1\nname='Mine'\ndark=false\n\
                      [plot_ink.'VWAP (cumulative)']\nvwap='#0A0B0C'";
    let theme = ResolvedTheme::parse(source).unwrap();
    let ink = theme.plot_ink(VWAP.0, VWAP.1).map(|ink| ink.to_array());
    assert_eq!(ink, Some([10, 11, 12, 255]));
    assert_eq!(theme.bookmap().plot_ink(VWAP.0, VWAP.1), None);
    assert_eq!(theme.title_strip().plot_ink(VWAP.0, VWAP.1), None);
    // Apart from the ink, the derived surfaces paint exactly as the root.
    for surface in [theme.bookmap(), theme.title_strip()] {
        for token in crate::Token::ALL {
            assert_eq!(surface.color(token), theme.color(token), "{}", token.key());
        }
        assert_eq!(surface.candle_fill_opacity, theme.candle_fill_opacity);
        assert_eq!(surface.typography, theme.typography);
        assert_eq!(surface.orderflow, theme.orderflow);
    }
}

#[test]
fn a_document_without_the_table_loads_and_a_surface_may_author_its_own() {
    let bare = ResolvedTheme::parse("version=1\nname='Bare'\ndark=false").unwrap();
    assert_eq!(bare.plot_ink(VWAP.0, VWAP.1), None);
    assert!(std::ptr::eq(bare.bookmap(), &bare));
    let source = "version=1\nname='Own'\n[plot_ink.'A.b']\n'c.d' = '#010203'\n\
                      [bookmap.plot_ink.'VWAP (cumulative)']\nvwap = '#0A0B0C'";
    let theme = ResolvedTheme::parse(source).unwrap();
    // Titles may hold dots: each is its own key, never split.
    let ink = theme.plot_ink("A.b", "c.d").map(|ink| ink.to_array());
    assert_eq!(ink, Some([1, 2, 3, 255]));
    assert_eq!(theme.plot_ink("A", "b.c.d"), None);
    assert_eq!(theme.plot_ink(VWAP.0, VWAP.1), None);
    let flow = theme.bookmap().plot_ink(VWAP.0, VWAP.1);
    assert_eq!(flow.map(|ink| ink.to_array()), Some([10, 11, 12, 255]));
}

#[test]
fn malformed_rows_and_unknown_sections_are_rejected() {
    for (table, field) in [
        ("[plot_ink]\nvwap='#123456'", "document"),
        ("[plot_ink.' ']\nvwap='#123456'", "plot_ink. "),
        ("[plot_ink.VWAP]\n' '='#123456'", "plot_ink.VWAP. "),
        ("[plot_ink.VWAP]\nvwap='nope'", "plot_ink.VWAP.vwap"),
        ("[plot_ink.VWAP]\nvwap='#12345680'", "plot_ink.VWAP.vwap"),
        (
            "[bookmap.plot_ink.VWAP]\nvwap='nope'",
            "bookmap.plot_ink.VWAP.vwap",
        ),
        ("[plot_inks.VWAP]\nvwap='#123456'", "document"),
    ] {
        let error =
            ResolvedTheme::parse(&format!("version=1\nname='Bad'\n{table}")).expect_err(table);
        assert_eq!(error.field, field, "{table}: {error}");
    }
}
