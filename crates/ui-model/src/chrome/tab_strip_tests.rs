use super::*;
use crate::Model as _;

/// A chip measures its face from its own symbol, code and quote.
#[test]
fn a_chip_measures_its_face_from_its_symbol_and_quote() {
    let quote = quantick_session::tab_quote::quote(None, None, 0);
    let mut chip = Chip {
        id: 1,
        label: "WINZ26 \u{b7} MetaTrader 5".into(),
        feed: TabFeed::Live,
        workspace: "Default".into(),
        venue_code: "MT5".into(),
        tag_fill: None,
        icon: TabIcon::of("WINZ26", None),
        quote,
        look: None,
    };
    chip.quote.price = Some("172455".into());
    chip.quote.change = Some(quantick_session::tab_quote::format_change(
        "0.41".parse().unwrap(),
    ));
    let source = chip.face_source(Squeeze::NoPrice, 1.5);
    assert_eq!((source.symbol, source.code), ("WINZ26", "MT5"));
    assert_eq!(
        (source.price, source.change),
        (Some("172455"), Some("+0.41%"))
    );
}
/// A BTCUSDT chip quoted at 76200.00, as the squeeze tests open it.
fn quoted_chip(id: u64) -> Chip {
    Chip {
        id,
        label: "BTCUSDT \u{b7} Binance".into(),
        feed: TabFeed::Live,
        workspace: "Default".into(),
        venue_code: "BIN".into(),
        tag_fill: None,
        icon: TabIcon::of("BTCUSDT", None),
        quote: TabQuote {
            price: Some("76200.00".into()),
            change: None,
        },
        look: None,
    }
}

fn tab_width((face, target): &(FaceLayout, CloseTarget)) -> f32 {
    face.width + target.reserve()
}

/// Long faces squeeze the strip, and each chip still names its one-line
/// width as the most room it can use.
#[test]
fn the_strip_squeezes_when_the_faces_do_not_fit() {
    let chips = [quoted_chip(1), quoted_chip(2), quoted_chip(3)];
    let width = |text: &str, pt: f32| text.len() as f32 * pt;
    let mut cache = FaceCache::default();
    let mut fit =
        |tabs_room| squeezed_faces(&chips, Some(0), (tabs_room, 4.0), 1.0, &mut cache, width);
    let (roomy, wide, one_line_widths) = fit(3_000.0);
    assert_eq!((roomy, wide.len()), (Squeeze::OneLine, 3));
    let one_line: f32 = wide.iter().map(|face| tab_width(face) + 4.0).sum();
    let (tight, faces, caps) = fit(one_line - 1.0);
    assert_ne!(tight, Squeeze::OneLine);
    assert_eq!(faces[0], wide[0], "the open tab stays on one line");
    assert!(faces[1].0.width < wide[1].0.width);
    assert_eq!(caps, one_line_widths, "one-line widths whatever the stage");
    assert_eq!(caps, wide.iter().map(tab_width).collect::<Vec<_>>());
}

/// Nine short tabs whose one-line faces fit keep one line, however many
/// they are: the stage is measured, never guessed from the count (the
/// trader's 3,839-pixel window stacked nine tabs beside 1,000 empty points).
#[test]
fn many_tabs_keep_one_line_while_their_faces_fit() {
    let chips: Vec<Chip> = (1..=9).map(quoted_chip).collect();
    let width = |text: &str, pt: f32| text.len() as f32 * pt * 0.5;
    let mut cache = FaceCache::default();
    let (_, wide, _) = squeezed_faces(&chips, Some(0), (f32::MAX, 4.0), 1.5, &mut cache, width);
    let one_line: f32 = wide.iter().map(|face| tab_width(face) + 4.0).sum();
    assert!(one_line / 9.0 < 250.0, "a count guess would stack these");
    let (worn, ..) = squeezed_faces(&chips, Some(0), (one_line, 4.0), 1.5, &mut cache, width);
    assert_eq!(worn, Squeeze::OneLine);
}

/// The mock's tabs (`docs/label/tabs-final`), the fifth open, measured
/// in the strip's font, on the strip of a 1,918-point window with the
/// agent's pill shown and without: 6 on one line, 10 stacked, 14
/// without a price, 26 the icon over the venue, every tab drawn.
#[test]
fn the_mocks_stages_fit_a_1918_point_window() {
    use quantick_session::tab_quote::format_change;
    const MOCK: [(&str, &str, &str, &str); 14] = [
        ("ETHUSDT", "BIN", "3241.50", "1.12"),
        ("BTCUSDT", "BIN", "76200.00", "-0.38"),
        ("ETHUSDT", "HL", "3241.80", "1.13"),
        ("BTCUSDT", "BIN", "76200.00", "-0.38"),
        ("WINZ26", "MT5", "172455", "-0.41"),
        ("WDOZ26", "MT5", "5412.5", "0.22"),
        ("SOLUSDT", "BIN", "182.40", "2.05"),
        ("BTCUSDT", "HL", "76195.00", "-0.39"),
        ("WINZ26", "MT5", "172455", "-0.41"),
        ("ETHUSDT", "BIN", "3241.50", "1.12"),
        ("SOLUSDT", "HL", "182.45", "2.08"),
        ("WDOZ26", "MT5", "5412.5", "0.22"),
        ("BTCUSDT", "BIN", "76200.00", "-0.38"),
        ("XRPUSDT", "BIN", "0.6142", "-1.20"),
    ];
    let chip = |id: usize| {
        let (symbol, code, price, change) = MOCK[id % MOCK.len()];
        Chip {
            id: id as u64,
            label: format!("{symbol} \u{b7} {code}"),
            feed: TabFeed::Live,
            workspace: "Default".into(),
            venue_code: code.into(),
            tag_fill: None,
            icon: TabIcon::of(symbol, None),
            quote: TabQuote {
                price: Some(price.into()),
                change: Some(format_change(change.parse().unwrap())),
            },
            look: None,
        }
    };
    // The app's proportional face (egui's default), em advances.
    let advance = |c: char| match c {
        'I' => 0.25,
        'J' => 0.49,
        'L' => 0.50,
        'F' => 0.52,
        'S' => 0.52,
        'E' | 'T' => 0.55,
        'Z' | 'Y' => 0.57,
        'P' => 0.59,
        'K' => 0.60,
        'C' | 'X' => 0.61,
        'R' | 'V' => 0.62,
        'B' => 0.63,
        'A' => 0.64,
        'G' => 0.66,
        'U' => 0.68,
        'H' => 0.69,
        'D' => 0.70,
        'N' => 0.71,
        'O' | 'Q' => 0.77,
        'M' => 0.86,
        'W' => 0.92,
        '.' => 0.25,
        '-' => 0.28,
        '%' => 0.83,
        _ => 0.56,
    };
    let width = |text: &str, pt: f32| (text.chars().map(advance).sum::<f32>() * pt).ceil();
    // 1,918 less the strip's edge (10), the window buttons (3 × 46),
    // the menu (36), the drag gap (1) and stretch (32), the overflow and
    // `+` (66) with their gap (4): 1,631, or 1,559 beside the agent's
    // pill (72). The labelled Home takes 105 of it.
    for room in [1_559.0, 1_631.0] {
        let tabs_room = room - 105.0;
        for (count, stage) in [
            (6, Squeeze::OneLine),
            (10, Squeeze::Stacked),
            (14, Squeeze::NoPrice),
            (26, Squeeze::IconOverVenue),
        ] {
            let chips: Vec<Chip> = (0..count).map(chip).collect();
            let mut cache = FaceCache::default();
            let rooms = (tabs_room, 4.0);
            let (worn, faces, _) = squeezed_faces(&chips, Some(4), rooms, 1.5, &mut cache, width);
            assert_eq!(worn, stage, "{count} tabs on {room}");
            let taken: f32 = (faces.iter())
                .map(|(face, target)| face.width + target.reserve() + 4.0)
                .sum();
            assert!(
                taken <= tabs_room,
                "{count} tabs take {taken} of {tabs_room}"
            );
        }
    }
}

/// The face starts where the workspace's corner mark ends.
#[test]
fn the_face_starts_past_the_corner_mark() {
    assert_eq!(
        quantick_session::tab_chip::TEXT_LEFT_PT,
        quantick_appearance::tab_strip::WORKSPACE_CORNER_PT
    );
}

/// The corner's words name the colour as the workspace menu writes it.
#[test]
fn the_corner_description_names_the_colour_in_hex() {
    assert_eq!(
        corner_description([0x3A, 0x7B, 0xD5]),
        "Workspace corner #3A7BD5"
    );
    let words = tab_words(Some([0x3A, 0x7B, 0xD5]), "price 1".into());
    assert_eq!(words, "Workspace corner #3A7BD5; price 1");
    assert_eq!(tab_words(None, "price 1".into()), "price 1");
}
#[test]
fn tab_actions_reject_stale_indices_and_last_tab_close() {
    let mut state = State::default();
    let snapshot = Snapshot {
        chips: vec![Chip {
            id: 7,
            label: "BTC".into(),
            feed: TabFeed::Live,
            workspace: "Default".into(),
            venue_code: "BIN".into(),
            tag_fill: None,
            icon: TabIcon::of("BTC", None),
            quote: TabQuote::default(),
            look: None,
        }],
        active: 0,
        surface: StripSurface::default(),
        allow_close_last: false,
    };
    Model::update(&mut state, Intent::Refresh(snapshot.clone()));
    for action in [Action::Activate(1), Action::Close(1), Action::Close(0)] {
        assert_eq!(
            Model::update(&mut state, Intent::Action(action)),
            Effects(None)
        );
    }
    for action in [Action::Activate(0), Action::Home, Action::New] {
        assert_eq!(
            Model::update(&mut state, Intent::Action(action)),
            Effects(Some(action))
        );
    }
    Model::update(
        &mut state,
        Intent::Refresh(Snapshot {
            allow_close_last: true,
            ..snapshot
        }),
    );
    assert_eq!(
        Model::update(&mut state, Intent::Action(Action::Close(0))),
        Effects(Some(Action::Close(0)))
    );
}

fn market() -> MarketShown<'static> {
    MarketShown {
        tab_id: 7,
        label: "BTCUSDT",
        replaying: false,
    }
}

/// Home up, or the market on screen.
const HOME: bool = true;
const MARKET: bool = false;

fn surface(home: bool) -> StripSurface {
    let mut surface = StripSurface::default();
    if home {
        surface.show_home(market());
    }
    surface
}

fn close(index: usize, back_home: bool) -> Step {
    Step::Close { index, back_home }
}

/// Each strip action over two tabs, from the market and from Home: what
/// the window still does, and which surface is up after.
#[test]
fn a_strip_action_moves_the_surface_and_names_what_is_left() {
    use {Step as S, TabAction as A};
    let rows = [
        ("activate", A::Activate(1), MARKET, S::Select(1), MARKET),
        (
            "activate from Home",
            A::Activate(0),
            HOME,
            S::Select(0),
            MARKET,
        ),
        (
            "activate past the end",
            A::Activate(2),
            MARKET,
            S::Stay,
            MARKET,
        ),
        (
            "activate past the end on Home",
            A::Activate(2),
            HOME,
            S::Stay,
            HOME,
        ),
        ("close", A::Close(1), MARKET, close(1, false), MARKET),
        ("close from Home", A::Close(0), HOME, close(0, true), HOME),
        ("new", A::New, MARKET, S::OpenPalette, MARKET),
        ("new on Home", A::New, HOME, S::OpenPalette, HOME),
        ("home", A::Home, MARKET, S::Stay, HOME),
        ("home on Home", A::Home, HOME, S::Stay, HOME),
    ];
    for (row, action, home, expected, home_after) in rows {
        let mut surface = surface(home);
        assert_eq!(step(action, 2, market, &mut surface), expected, "{row}");
        assert_eq!(surface.is_home(), home_after, "{row}: Home after");
    }
}

/// The shortcuts named in a spec, e.g. `"home next"`.
fn keys(pressed: &str) -> TabKeys {
    TabKeys {
        home: pressed.contains("home"),
        new_tab: pressed.contains("new"),
        close_tab: false,
        next: pressed.contains("next"),
        previous: pressed.contains("previous"),
    }
}

/// The tab shortcuts `pressed`, from the market and from Home: the ones
/// left to the window, and the surface after.
#[test]
fn the_tab_shortcuts_move_the_surface_and_name_what_is_left() {
    let rows = [
        ("", MARKET, "", MARKET),
        ("next", MARKET, "next", MARKET),
        ("previous", MARKET, "previous", MARKET),
        ("next previous", MARKET, "next previous", MARKET),
        ("new", MARKET, "new", MARKET),
        ("home", MARKET, "", HOME),
        ("home new", MARKET, "new", HOME),
        ("home next", MARKET, "", MARKET),
        ("next", HOME, "", MARKET),
        ("new", HOME, "new", HOME),
    ];
    for (pressed, home, left, home_after) in rows {
        let mut surface = surface(home);
        let settled = key_step(keys(pressed), market, &mut surface);
        let row = format!("{pressed:?} from Home {home}");
        assert_eq!(settled, keys(left), "{row}");
        assert_eq!(surface.is_home(), home_after, "{row}: Home after");
    }
}
