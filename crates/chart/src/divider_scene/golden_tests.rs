//! Golden paint lists of the provenance marks over fixed inputs: a pane 500
//! wide and 20 tall holding 50 slots at the default zoom, so slot `s` stands
//! at `x = 492 - (49 - s) * 8` and a dashed mark is three dashes, the last cut
//! by the pane's bottom. Each list is pinned prim by prim.
use super::*;
use quantick_appearance::Token;
use quantick_appearance::scene::{Align, Ink, TextRun};
use rust_decimal::Decimal;

const PANE: FlowRect = FlowRect {
    left: 0.0,
    top: 0.0,
    right: 500.0,
    bottom: 20.0,
};

fn dark() -> ResolvedTheme {
    ResolvedTheme::default()
}

fn light() -> ResolvedTheme {
    ResolvedTheme::parse(quantick_appearance::LIGHT).expect("the bundled light theme parses")
}

fn frame(viewport: &Viewport, total: usize, seam: usize) -> DividerFrame<'_> {
    DividerFrame {
        pane: PANE,
        total,
        candle_width: viewport.candle_width(),
        viewport,
        seam,
    }
}

/// Trade-derived bars opening one second apart from zero.
fn bars(count: i64) -> Vec<quantick_engine::Bar> {
    (0..count)
        .map(|i| quantick_engine::Bar {
            open_time: i * 1_000,
            close_time: i * 1_000 + 999,
            open: Decimal::ONE,
            high: Decimal::ONE,
            low: Decimal::ONE,
            close: Decimal::ONE,
            buy_volume: Decimal::ZERO,
            sell_volume: Decimal::ZERO,
            trade_count: 1,
        })
        .collect()
}

fn ink(ink: Ink) -> String {
    match ink {
        Ink::Token(token, opacity) => format!("{token:?}*{opacity}"),
        Ink::Rgba(rgba) => {
            let [r, g, b, a] = rgba.to_array();
            format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
        }
    }
}

/// The bytes `token` resolves to in `theme`, as [`describe`] writes them.
fn hex(theme: &ResolvedTheme, token: Token) -> String {
    ink(Ink::Rgba(theme.color(token)))
}

/// One line per prim, every number as written.
fn describe(prims: &[ScenePrim]) -> Vec<String> {
    prims
        .iter()
        .map(|prim| match prim {
            ScenePrim::Segment([[x0, y0], [x1, y1]], line) => {
                format!(
                    "segment {x0},{y0} {x1},{y1} w{} {}",
                    line.width,
                    ink(line.ink)
                )
            }
            ScenePrim::Text(TextRun {
                at: [x, y],
                text,
                ink: fill,
                align,
                font,
                size,
            }) => format!(
                "text {text:?} {x},{y} {align:?} {font:?}@{size} {}",
                ink(*fill)
            ),
            other => format!("{other:?}"),
        })
        .collect()
}

#[track_caller]
fn assert_golden(prims: &[ScenePrim], expected: &[String]) {
    let actual = describe(prims);
    assert_eq!(
        actual,
        expected,
        "golden drifted; the scene is now:\n{}",
        actual.join("\n")
    );
}

/// The three dashes of a mark at `x`, the last cut by the pane's bottom.
fn dashes(x: f32, colour: &str) -> Vec<String> {
    [(0, 5), (9, 14), (18, 20)]
        .iter()
        .map(|(top, bottom)| format!("segment {x},{top} {x},{bottom} w1 {colour}"))
        .collect()
}

#[test]
fn the_seam_dashes_down_the_left_edge_of_the_first_print_bar() {
    let theme = dark();
    let viewport = Viewport::new();
    let mut expected = dashes(420.0, &hex(&theme, Token::SeamLine));
    expected.push(format!(
        "text \"venue\" 416,4 TopRight ChartLabel@11 {}",
        hex(&theme, Token::SeamLabel)
    ));
    assert_golden(&seam(&frame(&viewport, 50, 40), &theme), &expected);
}

#[test]
fn no_seam_without_a_venue_prefix_prints_after_it_or_a_place_on_screen() {
    let theme = dark();
    let viewport = Viewport::new();
    for (row, total, at) in [
        ("no venue bars", 50, 0),
        ("no print bars", 50, 50),
        ("scrolled off the left", 200, 10),
    ] {
        assert!(
            seam(&frame(&viewport, total, at), &theme).is_empty(),
            "{row}"
        );
    }
}

#[test]
fn the_backfill_rule_stands_at_the_first_live_bar_past_the_venue_prefix() {
    let theme = dark();
    let viewport = Viewport::new();
    let (amber, muted) = (hex(&theme, Token::Amber), hex(&theme, Token::TextMuted));
    let expected = [
        format!("segment 460,0 460,20 w1 {amber}"),
        format!("text \"backfill\" 456,16 BottomRight ChartLabel@11 {muted}"),
        format!("text \"live\" 464,16 BottomLeft ChartLabel@11 {amber}"),
    ];
    assert_golden(
        &backfill(&frame(&viewport, 50, 40), Some(5), &theme),
        &expected,
    );
}

#[test]
fn no_backfill_rule_without_a_backfill_or_a_place_on_screen() {
    let theme = dark();
    let viewport = Viewport::new();
    for (row, boundary) in [
        ("never backfilled", None),
        ("nothing backfilled", Some(0)),
        ("past the right edge", Some(20)),
    ] {
        assert!(
            backfill(&frame(&viewport, 50, 40), boundary, &theme).is_empty(),
            "{row}"
        );
    }
}

#[test]
fn a_gap_marks_the_first_bar_after_it_and_captions_its_length() {
    let theme = dark();
    let viewport = Viewport::new();
    let gaps = [
        (2_500, "100 ms".to_owned()),
        // After the last bar: nothing resumed on the chart yet.
        (9_500, "3 s".to_owned()),
        (-5, "0 ms".to_owned()),
    ];
    let label = hex(&theme, Token::GapLabel);
    let line = hex(&theme, Token::GapLine);
    // Close to the pane's edge, where the live strip would cover its start or
    // its end, the caption stands left of the mark.
    for (seam, marks) in [
        (40, [(444, 440, "BottomRight"), (420, 416, "BottomRight")]),
        (10, [(204, 208, "BottomLeft"), (180, 184, "BottomLeft")]),
    ] {
        let words = ["100 ms gap", "0 ms gap"];
        let expected: Vec<_> = (marks.iter().zip(words))
            .flat_map(|((x, at, align), words)| {
                [
                    format!("segment {x},0 {x},10 w1 {line}"),
                    format!("text \"{words}\" {at},10 {align} ChartLabel@11 {label}"),
                ]
            })
            .collect();
        assert_golden(
            &feed_gaps(&frame(&viewport, 50, seam), &bars(10), gaps.clone(), &theme),
            &expected,
        );
    }
}

#[test]
fn a_gap_on_the_first_slot_or_past_the_last_draws_nothing() {
    let viewport = Viewport::new();
    for (row, total, at, to_ms) in [
        ("the first slot", 50, 0, -5),
        ("past the last slot", 45, 40, 6_500),
    ] {
        let gaps = [(to_ms, "1 s".to_owned())];
        let prims = feed_gaps(&frame(&viewport, total, at), &bars(10), gaps, &dark());
        assert!(prims.is_empty(), "{row}: {:?}", describe(&prims));
    }
}

#[test]
fn a_gap_caption_stands_clear_of_the_footer_in_a_tall_pane() {
    let viewport = Viewport::new();
    let tall = DividerFrame {
        pane: FlowRect {
            bottom: 300.0,
            ..PANE
        },
        ..frame(&viewport, 50, 40)
    };
    let prims = feed_gaps(&tall, &bars(10), [(2_500, "100 ms".to_owned())], &dark());
    let caption = prims.iter().find_map(|prim| match prim {
        ScenePrim::Text(run) => Some((run.at, run.align)),
        _ => None,
    });
    assert_eq!(
        caption,
        Some(([440.0, 267.0], Align::BottomRight)),
        "three caption heights above the bottom, not halfway up"
    );
}

/// The builder never picks a palette: every mark takes its colour from the
/// theme the caller hands in, and Light and Dark disagree on each of them.
#[test]
fn every_mark_takes_its_colour_from_the_theme_handed_in() {
    let viewport = Viewport::new();
    let frame = frame(&viewport, 50, 40);
    for theme in [dark(), light()] {
        let mut prims = seam(&frame, &theme);
        prims.extend(backfill(&frame, Some(5), &theme));
        prims.extend(feed_gaps(
            &frame,
            &bars(10),
            [(2_500, "1 s".to_owned())],
            &theme,
        ));
        let inks: std::collections::BTreeSet<String> = prims
            .iter()
            .map(|prim| match prim {
                ScenePrim::Segment(_, line) => ink(line.ink),
                ScenePrim::Text(run) => ink(run.ink),
                other => panic!("unexpected prim {other:?}"),
            })
            .collect();
        let tokens = [
            Token::SeamLine,
            Token::SeamLabel,
            Token::Amber,
            Token::TextMuted,
            Token::GapLine,
            Token::GapLabel,
        ];
        let resolved: std::collections::BTreeSet<String> =
            tokens.iter().map(|token| hex(&theme, *token)).collect();
        assert_eq!(inks, resolved, "dark: {}", theme.dark);
    }
    let differs = |token| hex(&dark(), token) != hex(&light(), token);
    assert!(
        differs(Token::SeamLine) && differs(Token::GapLine),
        "the themes must disagree for this test to tell them apart"
    );
}
