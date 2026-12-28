//! Throwaway: where the strip lands for every pane, card and legend, and what is
//! left of long words.

use quantick_appearance::scene::testkit::FixedMeasure;
use quantick_appearance::scene::texts;

use super::*;

fn rect(left: f32, top: f32, width: f32, height: f32) -> PixelRect {
    PixelRect {
        left,
        right: left + width,
        top,
        bottom: top + height,
    }
}

fn scene(text: &str, around: &Around, dark: bool) -> Vec<ScenePrim> {
    let strip = LockStrip {
        from: "LOCK SCRIPT  14:03:22  ×12".to_owned(),
        text: text.to_owned(),
        level: Level::Block,
    };
    strip.scene(around, ResolvedTheme::bundled(dark), &FixedMeasure)
}

fn plate(prims: &[ScenePrim]) -> [f32; 4] {
    match prims.first() {
        Some(ScenePrim::Plate(at, ..)) => *at,
        other => panic!("{other:?}"),
    }
}

fn touches([left, top, right, bottom]: [f32; 4], other: PixelRect) -> bool {
    left < other.right && right > other.left && top < other.bottom && bottom > other.top
}

#[test]
fn for_every_width_it_is_in_the_pane_and_clear_of_card_legend_banner_and_popup() {
    let mut wrong = Vec::new();
    for width in (200..=2_000).step_by(10) {
        for card in [None, Some(190.0), Some(300.0), Some(420.0)] {
            for legend in [None, Some(150.0), Some(500.0)] {
                for hangs in [vec![], vec![rect(400.0, 40.0, 360.0, 200.0)]] {
                    let width = width as f32;
                    let pane = rect(100.0, 80.0, width, 700.0);
                    let card = card.map(|wide| rect(108.0, 88.0, wide, 60.0));
                    // The legend goes under the card.
                    let under = card.map_or(88.0, |card| card.bottom + 8.0);
                    let mut above = hangs;
                    above.extend(legend.map(|wide| rect(108.0, under, wide, 90.0)));
                    let around = Around {
                        pane: Some(pane),
                        card,
                        above: above.clone(),
                    };
                    let at = plate(&scene("a word and a word", &around, true));
                    let inside = at[0] >= pane.left && at[2] <= pane.right && at[1] >= pane.top;
                    let mut kept = above.iter().chain(card.iter());
                    if !inside || kept.any(|other| touches(at, *other)) {
                        wrong.push(format!("{width} {card:?} {legend:?}: {at:?}"));
                    }
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong: {:#?}",
        wrong.len(),
        wrong.iter().take(3).collect::<Vec<_>>()
    );
}

/// Every height a chart can have, with a position card and a legend up or not.
#[test]
fn in_a_low_chart_it_ends_inside_unless_only_one_line_is_left() {
    let mut wrong = Vec::new();
    for height in 90..500 {
        for (card, legend) in [(false, false), (true, false), (false, true), (true, true)] {
            for width in [200.0, 380.0, 700.0, 1_300.0] {
                let pane = rect(0.0, 34.0, width, height as f32);
                let card = card.then(|| rect(8.0, 42.0, 190.0, 60.0));
                let under = card.map_or(42.0, |card| card.bottom + 8.0);
                let above: Vec<_> = legend
                    .then(|| rect(8.0, under, 160.0, 28.0))
                    .into_iter()
                    .collect();
                let around = Around {
                    pane: Some(pane),
                    card,
                    above: above.clone(),
                };
                let prims = scene(&"a word and ".repeat(18), &around, true);
                let (at, lines) = (plate(&prims), texts(&prims).count() - 1);
                let covers = above.iter().chain(&card).any(|other| touches(at, *other));
                if covers || lines == 0 || (lines > 1 && at[3] > pane.bottom) {
                    wrong.push(format!("{width}x{height} {card:?} {lines}: {at:?}"));
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong: {:#?}",
        wrong.len(),
        wrong.iter().take(3).collect::<Vec<_>>()
    );
}

#[test]
fn two_hundred_accented_letters_and_one_unbroken_word_keep_their_words() {
    let sentence = "Não é possível operar agora, a situação está fora do padrão. ".repeat(4);
    let sentence: String = sentence.chars().take(200).collect();
    for (name, text) in [("sentence", sentence), ("word", "ã".repeat(200))] {
        for width in [200.0, 400.0, 1_200.0] {
            let around = Around {
                pane: Some(rect(0.0, 0.0, width, 700.0)),
                ..Around::default()
            };
            let prims = scene(&text, &around, true);
            let lines: Vec<_> = texts(&prims).skip(1).collect();
            let letters = |text: &str| text.chars().filter(|c| !c.is_whitespace()).count();
            let kept: usize = lines.iter().map(|line| letters(line)).sum();
            assert_eq!(kept, letters(&text), "{name} {width}");
            let size = prims.iter().find_map(|prim| match prim {
                ScenePrim::FittedText(run, room) => Some((run.size, *room)),
                _ => None,
            });
            let (_, room) = size.expect("text");
            // What the painter cuts, by the measure's half em a letter.
            let cut = (lines.iter()).any(|line| line.chars().count() as f32 * 6.5 > room);
            println!("{name} in {width}: {} lines, cut: {cut}", lines.len());
        }
    }
}

/// Its colours in both themes, and two pictures.
#[test]
fn its_words_read_on_its_plate_in_both_themes() {
    for dark in [true, false] {
        let theme = ResolvedTheme::bundled(dark);
        let light = |token| {
            let [r, g, b, _] = theme.color(token).to_array();
            let line = |c: u8| (f32::from(c) / 255.0).powf(2.2);
            0.2126 * line(r) + 0.7152 * line(g) + 0.0722 * line(b)
        };
        let contrast = |one: Token, two: Token| {
            let (one, two) = (light(one), light(two));
            (one.max(two) + 0.05) / (one.min(two) + 0.05)
        };
        let (text, from) = (
            contrast(Token::TextPrimary, Token::TagBg),
            contrast(Token::TextSupport, Token::TagBg),
        );
        println!("dark {dark}: sentence {text}, who and when {from}");
        assert!(text >= 4.5 && from >= 3.0, "dark {dark}: {text} {from}");
    }
}
