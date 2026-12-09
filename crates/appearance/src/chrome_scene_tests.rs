//! Golden paint lists of the window chrome's marks, one line per prim as its
//! `Debug` reads, every number pinned as written. Text is measured by a fake
//! that sets each character half an em wide and a line one em tall.
use super::*;
use crate::{FontOverride, ThemeDocument};

struct FixedMeasure;

impl TextMeasure for FixedMeasure {
    fn measure(&self, text: &str, _font: FontRole, size: f32) -> [f32; 2] {
        [text.chars().count() as f32 * size / 2.0, size]
    }
}

#[track_caller]
fn golden(prims: &[ScenePrim], expected: &[&str]) {
    let actual: Vec<String> = prims.iter().map(|prim| format!("{prim:?}")).collect();
    assert_eq!(
        actual,
        expected,
        "golden drifted; the scene is now:\n{}",
        actual.join("\n")
    );
}

fn dark() -> ResolvedTheme {
    ResolvedTheme::bundled_dark().clone()
}

fn light() -> ResolvedTheme {
    ResolvedTheme::parse(crate::LIGHT).expect("the bundled light theme parses")
}

/// Dark's typography with the body face at twice its reference size.
fn doubled_body() -> Typography {
    let mut document = ThemeDocument::parse(crate::DARK).expect("the bundled dark theme parses");
    let size = FontRole::Body.reference_size() * 2.0;
    document.typography.insert(
        FontRole::Body.key().to_owned(),
        FontOverride {
            family: None,
            size: Some(size),
        },
    );
    document
        .resolve()
        .expect("a doubled body resolves")
        .typography
}

const BUTTON: [f32; 4] = [100.0, 0.0, 146.0, 36.0];

#[test]
fn window_buttons_draw_their_glyphs_muted_at_rest() {
    let dark = dark();
    let at_rest = |button| window_button(button, BUTTON, false, &dark);
    golden(
        &at_rest(WindowButton::Minimize),
        &[
            "Segment([[118.0, 18.0], [128.0, 18.0]], Stroke { width: 1.0, ink: Token(TextMuted, 1.0) })",
        ],
    );
    golden(
        &at_rest(WindowButton::Maximize),
        &[
            "RectStroke([118.0, 13.0, 128.0, 23.0], 0.0, Stroke { width: 1.0, ink: Token(TextMuted, 1.0) })",
        ],
    );
    golden(
        &at_rest(WindowButton::Restore),
        &[
            "Segment([[122.0, 13.0], [128.0, 13.0]], Stroke { width: 1.0, ink: Token(TextMuted, 1.0) })",
            "Segment([[128.0, 13.0], [128.0, 19.0]], Stroke { width: 1.0, ink: Token(TextMuted, 1.0) })",
            "RectStroke([118.0, 17.0, 124.0, 23.0], 0.0, Stroke { width: 1.0, ink: Token(TextMuted, 1.0) })",
        ],
    );
    golden(
        &at_rest(WindowButton::Close),
        &[
            "Segment([[118.0, 13.0], [128.0, 23.0]], Stroke { width: 1.0, ink: Token(TextMuted, 1.0) })",
            "Segment([[128.0, 13.0], [118.0, 23.0]], Stroke { width: 1.0, ink: Token(TextMuted, 1.0) })",
        ],
    );
}

#[test]
fn a_hot_window_button_fills_and_close_reads_on_the_warning_in_each_theme() {
    golden(
        &window_button(WindowButton::Minimize, BUTTON, true, &dark()),
        &[
            "Rect([100.0, 0.0, 146.0, 36.0], 0.0, Token(BareHover, 1.0))",
            "Segment([[118.0, 18.0], [128.0, 18.0]], Stroke { width: 1.0, ink: Token(TextPrimary, 1.0) })",
        ],
    );
    for (name, theme, ink) in [
        ("dark", dark(), "PremultipliedRgba([14, 18, 26, 255])"),
        ("light", light(), "PremultipliedRgba([255, 255, 255, 255])"),
    ] {
        let close = window_button(WindowButton::Close, BUTTON, true, &theme);
        let line = format!("Stroke {{ width: 1.0, ink: Rgba({ink}) }}");
        let expected = [
            "Rect([100.0, 0.0, 146.0, 36.0], 0.0, Token(Warn, 1.0))".to_owned(),
            format!("Segment([[118.0, 13.0], [128.0, 23.0]], {line})"),
            format!("Segment([[128.0, 13.0], [118.0, 23.0]], {line})"),
        ];
        let expected: Vec<&str> = expected.iter().map(String::as_str).collect();
        golden(&close, &expected);
        assert_eq!(
            format!("{:?}", theme.ink_on(theme.color(Token::Warn))),
            ink,
            "{name}"
        );
    }
}

/// An odd-sized button centres its glyph on the renderer's own centre.
#[test]
fn a_glyph_centres_on_an_odd_button() {
    let odd = [10.5, 3.25, 57.0, 40.0];
    golden(
        &window_button(WindowButton::Minimize, odd, false, &dark()),
        &[
            "Segment([[28.75, 21.625], [38.75, 21.625]], Stroke { width: 1.0, ink: Token(TextMuted, 1.0) })",
        ],
    );
}

#[test]
fn the_agent_pill_and_the_menu_press() {
    golden(
        &[agent_pill([200.0, 4.0, 272.0, 32.0])],
        &[
            "RectStroke([203.0, 9.0, 269.0, 27.0], 28.0, Stroke { width: 1.0, ink: Token(Amber, 1.0) })",
        ],
    );
    golden(
        &[menu_press([272.0, 4.0, 308.0, 32.0])],
        &["Rect([272.0, 4.0, 308.0, 32.0], 0.0, Token(Control, 1.0))"],
    );
}

#[test]
fn a_floating_frame_wears_lights_blue_or_darks_accent_over_its_shadow() {
    let rect = [40.0, 60.0, 440.0, 360.0];
    let under = [
        "BlurredRect([40.0, 66.0, 440.0, 366.0], 4.0, Rgba(PremultipliedRgba([0, 0, 0, 90])), 18.0)",
        "Rect([40.0, 60.0, 440.0, 360.0], 0.0, Token(Chrome, 1.0))",
    ];
    let mut light = under.to_vec();
    light.push("RectStroke([40.0, 60.0, 440.0, 360.0], 0.0, Stroke { width: 1.5, ink: Rgba(PremultipliedRgba([124, 156, 214, 255])) })");
    golden(&float_frame(rect, false), &light);
    let mut dark = under.to_vec();
    dark.push("RectStroke([40.0, 60.0, 440.0, 360.0], 0.0, Stroke { width: 1.5, ink: Token(Accent, 1.0) })");
    golden(&float_frame(rect, true), &dark);
}

#[test]
fn the_status_lead_is_a_dot_and_its_word_on_a_plate_while_its_door_is_lit() {
    let mut lead = Lead {
        word: "live · 2s",
        dot: Ink::Token(Token::LoadingMeta, 0.5),
        plate: false,
    };
    assert_eq!(lead_size(&lead, &FixedMeasure), [52.5, 9.0]);
    let rect = [10.0, 5.0, 62.5, 14.0];
    let dot_and_word = [
        "Circle([14.0, 9.5], 4.0, Token(LoadingMeta, 0.5))",
        "Text(TextRun { at: [22.0, 9.5], text: \"live · 2s\", ink: Token(LoadingMeta, 1.0), align: Left, font: Small, size: 9.0 })",
    ];
    golden(&super::lead(rect, &lead), &dot_and_word);
    lead.plate = true;
    let mut lit = vec!["Rect([8.0, 3.0, 64.5, 16.0], 3.0, Token(Control, 1.0))"];
    lit.extend(dot_and_word);
    golden(&super::lead(rect, &lead), &lit);
}

fn calm<'a>(word: &'a str, figures: &'a str, fill: Option<f32>) -> Lamp<'a> {
    Lamp {
        tone: None,
        locked: false,
        word,
        figures,
        fill,
    }
}

#[test]
fn a_calm_lamp_fills_its_bar_with_the_days_loss() {
    let typography = Typography::default();
    let lamp_ = calm("DAY", "-340 / -1200", Some(0.25));
    assert_eq!(
        lamp_width(&lamp_, &typography, &FixedMeasure),
        LAMP_WIDTH_PX
    );
    golden(
        &lamp([0.0, 0.0, 190.0, 26.0], &lamp_, &typography, &FixedMeasure),
        &[
            "OutlinedRect([0.0, 0.0, 190.0, 26.0], 4.0, Token(Control, 1.0), Stroke { width: 1.0, ink: Token(Border, 1.0) })",
            "Rect([48.0, 10.5, 96.0, 15.5], 2.5, Token(Border, 1.0))",
            "Rect([48.0, 10.5, 60.0, 15.5], 2.5, Token(TextMuted, 1.0))",
            "Text(TextRun { at: [8.0, 13.0], text: \"\\u{e306}\", ink: Token(TextMuted, 1.0), align: Left, font: Body, size: 13.0 })",
            "Text(TextRun { at: [20.5, 13.0], text: \"DAY\", ink: Token(TextMuted, 1.0), align: Left, font: Body, size: 13.0 })",
            "Text(TextRun { at: [104.0, 13.0], text: \"-340 / -1200\", ink: Token(TextMuted, 1.0), align: Left, font: Body, size: 13.0 })",
        ],
    );
}

#[test]
fn a_locked_lamp_is_a_solid_fill_under_white_ink_and_shows_no_bar() {
    let typography = Typography::default();
    let locked = Lamp {
        tone: Some([0xC6, 0x28, 0x28]),
        locked: true,
        word: "LOCKED",
        figures: "-1200 / -1200",
        fill: None,
    };
    let red = "Rgba(PremultipliedRgba([198, 40, 40, 255]))";
    let white = "Rgba(PremultipliedRgba([255, 255, 255, 255]))";
    let text = |x: &str, text: &str| {
        format!(
            "Text(TextRun {{ at: [{x}, 13.0], text: {text:?}, ink: {white}, align: Left, font: Body, size: 13.0 }})"
        )
    };
    let expected = [
        format!(
            "OutlinedRect([0.0, 0.0, 190.0, 26.0], 4.0, {red}, Stroke {{ width: 1.0, ink: {red} }})"
        ),
        text("8.0", LOCK),
        text("20.5", "LOCKED"),
        text("97.5", "-1200 / -1200"),
    ];
    let expected: Vec<&str> = expected.iter().map(String::as_str).collect();
    golden(
        &lamp([0.0, 0.0, 190.0, 26.0], &locked, &typography, &FixedMeasure),
        &expected,
    );
}

/// The bar narrows to the room the figures leave and hides under 16 points;
/// words past the reserved width widen the lamp instead of overlapping.
#[test]
fn the_lamp_bar_narrows_then_hides_and_long_words_widen_the_lamp() {
    let typography = Typography::default();
    let bars = |word| {
        let lamp_ = calm(word, "-1140 / -1200", Some(0.5));
        let prims = lamp([0.0, 0.0, 190.0, 26.0], &lamp_, &typography, &FixedMeasure);
        let bars = prims
            .into_iter()
            .filter(|prim| matches!(prim, ScenePrim::Rect(..)));
        bars.map(|prim| format!("{prim:?}")).collect::<Vec<_>>()
    };
    // The word ends at 53 and the figures start at 97.5: 28.5 points of bar.
    assert_eq!(
        bars("PAUSE"),
        [
            "Rect([61.0, 10.5, 89.5, 15.5], 2.5, Token(Border, 1.0))",
            "Rect([61.0, 10.5, 75.25, 15.5], 2.5, Token(TextMuted, 1.0))",
        ]
    );
    assert!(
        bars("PAUSE 2:41").is_empty(),
        "under 16 points the bar hides"
    );
    let long = calm("A WARNING THAT RUNS LONG", "-1140 / -1200", Some(0.9));
    // 6.5 + 6 + 156 + 8 + 84.5 of words, and the air at both ends.
    assert_eq!(lamp_width(&long, &typography, &FixedMeasure), 277.0);
}

/// A theme that doubles the body face leaves the lamp's words at the size
/// they were drawn at: the builder divides by the scale the painter applies.
#[test]
fn lamp_words_keep_their_size_under_a_scaled_body_face() {
    let typography = doubled_body();
    assert_eq!(typography.scale(FontRole::Body), 2.0);
    let prims = lamp(
        [0.0, 0.0, 190.0, 26.0],
        &calm("DAY", "0", None),
        &typography,
        &FixedMeasure,
    );
    let sizes: Vec<f32> = prims
        .iter()
        .filter_map(|prim| match prim {
            ScenePrim::Text(run) => Some(run.size),
            _ => None,
        })
        .collect();
    assert_eq!(sizes, [6.5, 6.5, 6.5]);
}

#[test]
fn chrome_scrim_switch_seek_and_misc_scenes_emit_expected_prims() {
    let scrim = modal_scrim([0.0, 0.0, 800.0, 600.0]);
    assert_eq!(
        scrim,
        vec![ScenePrim::Rect(
            [0.0, 0.0, 800.0, 600.0],
            0.0,
            Token::ModalScrim.into(),
        )]
    );

    let remove = remove_chart_scrim(
        [0.0, 0.0, 800.0, 600.0],
        [10.0, 20.0, 310.0, 220.0],
        Token::Sell.into(),
    );
    assert_eq!(remove.len(), 2);
    assert!(matches!(
        remove[1],
        ScenePrim::RectStroke([11.0, 21.0, 309.0, 219.0], 0.0, _)
    ));

    let sw = toggle_switch([0.0, 0.0, 34.0, 18.0], true, false);
    assert!(
        matches!(sw[0], ScenePrim::Rect(_, 9.0, Ink::Token(Token::Accent, op)) if (op - 0.4).abs() < f32::EPSILON)
    );
    assert!(
        matches!(sw[1], ScenePrim::Circle([25.0, 9.0], 7.0, Ink::Token(Token::Inset, op)) if (op - 0.4).abs() < f32::EPSILON)
    );

    let track = seek_track([10.0, 20.0, 110.0, 26.0], 0.5, true);
    assert_eq!(track.len(), 3);
    assert!(matches!(
        track[1],
        ScenePrim::Rect([10.0, 20.0, 60.0, 26.0], 3.0, _)
    ));
    assert!(matches!(track[2], ScenePrim::Circle([60.0, 23.0], 6.0, _)));

    let cursor = pencil_cursor(
        [100.0, 200.0],
        "P",
        PremultipliedRgba::from_rgb(255, 0, 0),
        PremultipliedRgba::from_rgb(255, 255, 255),
        &Typography::default(),
    );
    assert_eq!(cursor.len(), 6);
    assert!(matches!(
        cursor[5],
        ScenePrim::OutlinedCircle([100.0, 200.0], 2.5, _, _)
    ));

    let tl = signal_timeline([0.0, 0.0, 100.0, 28.0], &[0.25, 0.75]);
    assert_eq!(tl.len(), 3);
    assert!(matches!(
        tl[1],
        ScenePrim::Segment([[25.0, 4.0], [25.0, 24.0]], _)
    ));

    let badge = dock_badge([0.0, 10.0, 32.0, 42.0], 3.5, true);
    assert!(matches!(
        badge.as_slice(),
        [ScenePrim::Circle(
            [27.5, 14.5],
            3.5,
            Ink::Token(Token::Buy, 1.0)
        )]
    ));

    let wm = preview_watermark([0.0, 0.0, 200.0, 100.0], 12.0, "PREVIEW", 11.0);
    assert!(
        matches!(wm.as_slice(), [ScenePrim::Text(r)] if r.at == [100.0, 12.0] && r.text == "PREVIEW")
    );

    let dot = color_dot(
        [0.0, 0.0, 10.0, 10.0],
        5.0,
        PremultipliedRgba::from_rgb(1, 2, 3),
    );
    assert!(matches!(
        dot.as_slice(),
        [ScenePrim::Circle([5.0, 5.0], 5.0, _)]
    ));

    let swatch = line_swatch(
        [0.0, 0.0, 20.0, 10.0],
        2.0,
        PremultipliedRgba::from_rgb(1, 2, 3),
    );
    assert!(matches!(
        swatch.as_slice(),
        [ScenePrim::Segment([[0.0, 5.0], [20.0, 5.0]], _)]
    ));

    let ins = tab_insertion_line(
        [0.0, 4.0, 200.0, 30.0],
        42.0,
        PremultipliedRgba::from_rgb(0, 128, 255),
    );
    assert!(matches!(
        ins.as_slice(),
        [ScenePrim::Segment([[42.0, 4.0], [42.0, 30.0]], _)]
    ));
}
