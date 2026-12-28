//! Where the layout button stands, how its name is cut and how each state looks.
use super::*;
use quantick_appearance::contrast::contrast_ratio;
use quantick_appearance::scene::Ink;
use quantick_appearance::{LIGHT, ResolvedTheme};

/// Every letter half as wide as its size.
struct Half;
impl TextMeasure for Half {
    fn measure(&self, text: &str, _: FontRole, size: f32) -> [f32; 2] {
        [text.chars().count() as f32 * size * 0.5, size]
    }
}

const SCALES: [f32; 6] = [1.0, 1.25, 1.5, 1.75, 2.0, 3.0];

fn rect(left: f32, top: f32, right: f32, bottom: f32) -> PixelRect {
    PixelRect {
        left,
        top,
        right,
        bottom,
    }
}

/// A pane `wide` whose candles share the time row with nothing.
fn foot(wide: f32) -> Foot {
    Foot {
        pane: rect(10.0, 0.0, 10.0 + wide, 426.0),
        time: rect(10.0, 400.0, wide - 20.0, 426.0),
        free_to: wide - 20.0,
    }
}

fn button(foot: Foot, name: &str, scale: f32) -> LayoutButton {
    LayoutButton::at(foot, name, true, (scale, 1.0), &Half)
}

/// On the time row of its pane, not of its plot, 5 pt in, as tall as the maximize
/// button and on its rows, every edge on a whole device pixel.
#[test]
fn the_button_mirrors_the_maximize_button_across_the_time_row() {
    use crate::pane_menu_scene::CornerButton;
    use quantick_workspace::canvas::PaneMenuItem;
    let at = foot(800.0);
    for scale in SCALES {
        let button = button(at, "Layout 1", scale);
        let PixelRect {
            left,
            top,
            right,
            bottom,
        } = button.rect;
        assert!((left - 15.0).abs() <= 0.5 / scale + 1e-3, "{scale}: {left}");
        assert!(
            (right - left - 73.5).abs() <= 1.5,
            "{scale}: {}",
            right - left
        );
        let mark = button.mark.expect("marked");
        for edge in [left, top, right, bottom, mark.left, mark.right] {
            let pixel = edge * scale;
            assert!((pixel - pixel.round()).abs() < 1e-2, "{scale}: {edge}");
        }
        let corner = CornerButton {
            cell: [780.0, 400.0, 810.0, 426.0],
            item: PaneMenuItem::Maximize,
            id: String::new(),
        };
        let plate = &corner.prims(false, false, scale)[0];
        let ScenePrim::Rect([_, high, _, low], ..) = plate else {
            panic!("a plate: {plate:?}");
        };
        assert!((top - high).abs() < 1e-3 && (bottom - low).abs() < 1e-3);
        assert!((mark.left - right - 4.0).abs() <= 0.5 / scale + 1e-3);
        assert!((mark.width() - (bottom - top)).abs() < 1e-3, "square");
        assert!((button.takes(at.pane) - (mark.right + 4.0 - 10.0)).abs() < 1e-3);
    }
}

/// The name is cut at two fifths of the pane and never past 140 pt, whole in the
/// hover text; under 160 pt only the icon is left.
#[test]
fn a_long_name_is_cut_and_a_narrow_pane_shows_the_icon() {
    let long = "Abertura WIN com fluxo e volume";
    for wide in [200.0, 250.0, 340.0, 2_000.0] {
        let button = button(foot(wide), long, 1.0);
        let taken = button.rect.width();
        assert!(taken <= (wide * 0.4).min(140.0) + 1.0, "{wide}: {taken}");
        let name = button.name.as_ref().expect("a start of the name");
        assert!(name.ends_with('…') && long.starts_with(name.trim_end_matches('…')));
        assert_eq!(
            button.hover_text(long, "Layouts"),
            format!("{long}\nLayouts")
        );
    }
    let icon = button(foot(159.0), "Layout 1", 1.0);
    assert_eq!(icon.name, None);
    assert_eq!(icon.hover_text("Layout 1", "Layouts"), "Layout 1\nLayouts");
    assert_eq!(icon.rect.width(), 22.0);
    // Three letters are the least a cut name keeps.
    for free_to in 120..190 {
        let squeezed = Foot {
            free_to: free_to as f32,
            ..foot(400.0)
        };
        let name = button(squeezed, long, 1.0).name;
        assert!(name.is_none_or(|cut| cut.chars().count() > 3), "{free_to}");
    }
    let whole = button(foot(800.0), "Layout 1", 1.0);
    assert_eq!(whole.name.as_deref(), Some("Layout 1"));
    assert_eq!(whole.hover_text("Layout 1", "Layouts"), "Layouts");
}

/// Candles squeezed beside a tape or the last price's chip keep the room of their
/// jump-to-live chip, clear of the button and its mark; a pane whose candles are closed
/// has none to keep.
#[test]
fn the_name_leaves_the_live_chip_its_room() {
    let squeezed = |right: f32| Foot {
        time: rect(10.0, 400.0, right, 426.0),
        free_to: right,
        ..foot(800.0)
    };
    for free_to in [140.0, 150.0, 170.0, 190.0] {
        let priced = Foot {
            time: rect(10.0, 400.0, 210.0, 426.0),
            ..squeezed(free_to)
        };
        for foot in [squeezed(free_to), priced] {
            let button = button(foot, "Layout 1", 1.0);
            let end = button.bounds().right;
            // What the button takes and the live chip end where the price began, so a
            // price that fitted keeps fitting.
            let taken = foot.pane.left + button.takes(foot.pane);
            let live = LIVE_CHIP_WIDTH_PX + 2.0 * LIVE_CHIP_MARGIN_PX;
            assert!(taken + live <= free_to + 1e-3, "{free_to}: {button:?}");
            assert!(end < taken);
        }
    }
    // With no room for both, the warning mark goes and the live chip stays whole.
    let tight = button(squeezed(100.0), "Layout 1", 1.0);
    assert_eq!((tight.name, tight.mark), (None, None));
    let closed = button(squeezed(10.0), "Layout 1", 1.0);
    assert_eq!(closed.name.as_deref(), Some("Layout 1"));
}

/// On a narrow pane that is all tape, its price axis closed, a stale tape's warning reads
/// whole after the button: the last price's chip, which would fit, leaves it the room.
#[test]
fn a_stale_tapes_warning_comes_before_the_last_price() {
    use quantick_chart::axis_scene::{LaneAxis, LastPrice, lane_axis, past_lag_warning};
    use quantick_chart::{flow_geometry::FlowRect, price_tag::RowChip};
    let strip = FlowRect {
        left: 10.0,
        top: 400.0,
        right: 250.0,
        bottom: 426.0,
    };
    let at = Foot {
        time: rect(10.0, 400.0, 10.0, 426.0),
        ..foot(240.0)
    };
    let lag = (60_000, Some(quantick_orderflow::TapeAge::Behind(90_000)));
    for name in ["Layout 1", "Abertura WIN com fluxo"] {
        let mut frame = crate::pane_frame::PaneFrame {
            area: Some(at.pane),
            button_px: LayoutButton::at(at, name, false, (1.0, 1.0), &Half).takes(at.pane),
            ..Default::default()
        };
        let free = frame.past_button(strip);
        let ink = quantick_appearance::PremultipliedRgba::from_rgb(1, 2, 3);
        let chip = |row| RowChip::in_row(row, ("187250".into(), None), [ink; 2], 1.0, &Half);
        assert!(chip(free).is_some(), "{name}: it fits with no warning up");
        frame.last_price = Some(LastPrice {
            claims: Vec::new(),
            chip: chip(past_lag_warning(free, Some(free), lag, &Half)),
            prims: Vec::new(),
            repaint_after_ms: None,
        });
        let lane = LaneAxis {
            strip: FlowRect {
                left: strip.left,
                ..frame.time_text(strip)
            },
            window_ms: lag.0,
            tape_age: lag.1,
            clock: None,
            free_from: free.left,
        };
        let layer = lane_axis(&lane, &ResolvedTheme::default(), &Half);
        let [ScenePrim::Text(warning)] = &layer.prims[..] else {
            panic!("the warning alone: {:?}", layer.prims);
        };
        assert_eq!(warning.text, "no print for 1 min 30 s");
        let end = warning.at[0] + Half.measure(&warning.text, warning.font, warning.size)[0];
        assert!(warning.at[0] >= free.left, "{name}: under the button");
        assert!(end <= lane.strip.right, "{name}: cut at {end}");
    }
}

/// It looks pressable with no pointer near: the plate has an edge that stands out of
/// the row, the hand changes it, and open it is filled. Every state reads.
#[test]
fn every_state_reads_and_looks_its_own_in_both_themes() {
    let button = button(foot(800.0), "Layout 1", 1.0);
    let token = |prim: &ScenePrim| match prim {
        ScenePrim::Rect(_, _, Ink::Token(token, _)) => *token,
        ScenePrim::FixedText(run) => match run.ink {
            Ink::Token(token, _) => token,
            other => panic!("a themed ink: {other:?}"),
        },
        other => panic!("a box or words: {other:?}"),
    };
    let tokens = |prims: Vec<ScenePrim>| prims.iter().map(token).collect::<Vec<_>>();
    let rest = tokens(button.prims(false, false, "i"));
    let hover = tokens(button.prims(true, false, "i"));
    let open = tokens(button.prims(true, true, "i"));
    let ink = Token::CrosshairInk;
    assert_eq!(rest, [Token::TextMuted, Token::TagBg, ink, ink]);
    assert_eq!(hover, [Token::Accent, Token::TagBg, ink, ink]);
    assert_eq!(open, [Token::Accent, Token::ChipInk, Token::ChipInk]);
    assert_eq!(tokens(button.mark_prims("!")), [Token::TagBg, Token::Amber]);
    let light = ResolvedTheme::parse(LIGHT).expect("the bundled light theme");
    for theme in [ResolvedTheme::default(), light] {
        for (ground, ink, least) in [
            (Token::TagBg, Token::CrosshairInk, 4.5),
            (Token::Accent, Token::ChipInk, 4.5),
            (Token::TagBg, Token::Amber, 3.0),
            (Token::Canvas, Token::TextMuted, 3.0),
        ] {
            let ratio = contrast_ratio(theme.color(ground), theme.color(ink));
            assert!(ratio >= least, "{ink:?} on {ground:?}: {ratio}");
        }
    }
}
