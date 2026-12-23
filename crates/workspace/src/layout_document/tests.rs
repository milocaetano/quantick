use super::*;
use crate::indicator_document::{SavedInput, SavedKind};
fn ema() -> SavedIndicator {
    SavedIndicator {
        kind: SavedKind::native("native.ema"),
        hidden: false,
        mouse_vertical_line: false,
        inputs: vec![SavedInput::Int(20), SavedInput::Source("close".to_owned())],
        plot_styles: Vec::new(),
    }
}

#[test]
fn starter_document_bytes_are_stable() {
    let book = LayoutBook::starter(vec![ema()]);
    assert_eq!(
        toml::to_string_pretty(&book).unwrap(),
        concat!(
            "version = 1\nactive = 1\nnext_id = 2\n\n",
            "[[layouts]]\nid = 1\nname = \"Layout 1\"\n\n",
            "[[layouts.indicators]]\nhidden = false\n\n",
            "[layouts.indicators.kind.native]\nid = \"native.ema\"\n\n",
            "[[layouts.indicators.inputs]]\ntype = \"int\"\nvalue = 20\n\n",
            "[[layouts.indicators.inputs]]\ntype = \"source\"\nvalue = \"close\"\n",
        )
    );
}
#[test]
fn a_starter_book_has_one_active_layout_named_for_its_number() {
    let book = LayoutBook::starter(vec![ema()]);
    assert_eq!(book.layouts().len(), 1);
    assert_eq!(book.active().name, "Layout 1");
    assert_eq!(book.active().indicators, vec![ema()]);
}
#[test]
fn the_strip_is_bounded_and_the_last_layout_stays() {
    let mut book = LayoutBook::default();
    for _ in 1..MAX_LAYOUTS {
        book.create(None).unwrap();
    }
    assert_eq!(book.create(None), Err(LayoutError::TooMany));
    assert_eq!(book.delete(LayoutId(999)), Err(LayoutError::Unknown));
    let only = LayoutBook::default();
    let mut only = only;
    assert_eq!(only.delete(only.active_id()), Err(LayoutError::Last));
}
#[test]
fn deleting_the_active_layout_hands_over_to_its_left_neighbour() {
    let mut book = LayoutBook::default();
    let second = book.create(None).unwrap();
    let third = book.create(None).unwrap();
    book.switch(third).unwrap();
    book.delete(third).unwrap();
    assert_eq!(book.active_id(), second);
    book.delete(LayoutId(1)).unwrap();
    assert_eq!(
        book.active_id(),
        second,
        "deleting another layout moves nothing"
    );
    assert_eq!(
        book.switch(second),
        Ok(false),
        "switching to the active one is not a change"
    );
}

#[test]
fn creating_takes_the_first_free_default_name() {
    let mut book = LayoutBook::default();
    let second = book.create(None).unwrap();
    assert_eq!(book.get(second).unwrap().name, "Layout 2");
    book.delete(second).unwrap();
    let again = book.create(None).unwrap();
    assert_ne!(again, second, "an id is never reborn");
    assert_eq!(
        book.get(again).unwrap().name,
        "Layout 2",
        "but the name is free again"
    );
}
#[test]
fn names_are_cleaned_unique_and_bounded() {
    let mut book = LayoutBook::default();
    let id = book.create(Some("  open   session ")).unwrap();
    assert_eq!(book.get(id).unwrap().name, "open session");
    assert_eq!(
        book.create(Some("open  session")),
        Err(LayoutError::Duplicate)
    );
    assert_eq!(book.create(Some("   ")), Err(LayoutError::Empty));
    assert_eq!(book.rename(id, "Layout 1"), Err(LayoutError::Duplicate));
    assert_eq!(
        book.rename(id, "open session"),
        Ok(false),
        "the same name is not a change"
    );
    let long = "x".repeat(MAX_LAYOUT_NAME + 10);
    assert_eq!(book.rename(id, &long), Ok(true));
    assert_eq!(book.get(id).unwrap().name.chars().count(), MAX_LAYOUT_NAME);
}

#[test]
fn parse_names_why_a_layouts_file_is_refused() {
    let good = toml::to_string_pretty(&LayoutBook::starter(vec![ema()])).unwrap();
    assert!(parse(&good).is_ok());
    let refusal = |text: String| parse(&text).unwrap_err();
    assert_eq!(
        refusal(good.replace("version = 1", "version = 9")),
        ParseError::Version(9)
    );
    assert_eq!(
        refusal(good.replace("active = 1", "active = 5")),
        ParseError::MissingActive
    );
    assert_eq!(
        refusal(good.replace("next_id = 2", "next_id = 1")),
        ParseError::IdPastCounter
    );
    assert!(matches!(
        refusal("not toml [".to_owned()),
        ParseError::Malformed(_)
    ));
    assert_eq!(
        ParseError::Version(9).to_string(),
        "layouts format version 9 (this build reads 1)"
    );
}

/// A pane's own copy takes an id from the same counter, so a file whose copy
/// sits past it would hand that id out twice; and it is never the active one.
#[test]
fn parse_checks_private_copies_against_the_counter_and_the_strip() {
    let mut book = LayoutBook::starter(vec![ema()]);
    let copy = book.make_private_copy(LayoutId(1)).unwrap();
    assert_eq!(copy, LayoutId(2));
    let good = toml::to_string_pretty(&book).unwrap();
    assert!(parse(&good).is_ok());
    assert_eq!(
        parse(&good.replace("next_id = 3", "next_id = 2")).unwrap_err(),
        ParseError::IdPastCounter
    );
    assert_eq!(
        parse(&good.replace("active = 1", "active = 2")).unwrap_err(),
        ParseError::MissingActive
    );
}

/// A script edit reaches its saved entry on the strip and in every tab's own
/// copy, and no other indicator's.
#[test]
fn a_scripts_entries_are_reached_on_the_strip_and_in_every_own_copy() {
    let mut script = ema();
    script.kind = SavedKind::Script {
        name: "line.js".into(),
    };
    let mut book = LayoutBook::starter(vec![ema(), script]);
    let copy = book.make_private_copy(LayoutId(1)).unwrap();
    for entry in book.script_entries_mut("line.js") {
        entry.inputs = Vec::new();
    }
    for id in [LayoutId(1), copy] {
        let entries = &book.get(id).unwrap().indicators;
        assert_eq!(entries[0], ema(), "another indicator keeps its values");
        assert!(entries[1].inputs.is_empty());
    }
}

/// An object's own OHLC magnet travels with it, and a document written
/// before the flag existed loads with it off and saves back unchanged.
#[test]
fn a_drawings_own_magnet_round_trips_and_old_documents_default_off() {
    let old = concat!(
        "tool = \"horizontal-line\"\n",
        "color = [1, 2, 3, 255]\nwidth_px = 1.0\nfill_alpha = 0\n",
        "band = { axis = \"price\" }\n",
        "points = [{ price = 100.0, bar = 3.0 }]\n",
    );
    let saved: SavedDrawing = toml::from_str(old).expect("an old drawing parses");
    assert!(
        !saved.magnet,
        "an old document's drawing opens with no magnet"
    );
    let resaved = toml::to_string(&saved).unwrap();
    assert!(
        !resaved.contains("magnet"),
        "an off magnet writes nothing, so old documents save back unchanged: {resaved}"
    );
    let on = SavedDrawing {
        magnet: true,
        ..saved
    };
    let text = toml::to_string(&on).unwrap();
    assert!(text.contains("magnet = true"), "{text}");
    let back: SavedDrawing = toml::from_str(&text).unwrap();
    assert!(back.magnet);
    assert_eq!(back, on);
}

/// A shared mark written before layouts were recorded loads with no layout
/// and "All windows" off, and saves back byte for byte; a recorded layout and
/// an "All windows" on travel with the mark.
#[test]
fn a_shared_marks_layout_round_trips_and_a_legacy_entry_saves_back_unchanged() {
    let legacy = concat!(
        "tool = \"horizontal-line\"\n",
        "color = [1, 2, 3, 255]\nwidth_px = 1.0\nfill_alpha = 0\n",
        "locked = false\nhidden = false\nshared = true\n",
        "\n[[points]]\ntime_ms = 1000\nprice = 100.0\nbar = 3.0\n",
        "\n[band]\naxis = \"price\"\n",
    );
    let saved: SavedDrawing = toml::from_str(legacy).expect("a legacy drawing parses");
    assert_eq!(saved.layout, None);
    assert!(!saved.all_windows);
    assert_eq!(toml::to_string(&saved).unwrap(), legacy, "byte for byte");

    let owned = SavedDrawing {
        layout: Some(LayoutId(3)),
        all_windows: true,
        ..saved
    };
    let text = toml::to_string(&owned).unwrap();
    assert!(text.contains("layout = 3"), "{text}");
    assert!(text.contains("all_windows = true"), "{text}");
    let back: SavedDrawing = toml::from_str(&text).unwrap();
    assert_eq!(back, owned);
}
