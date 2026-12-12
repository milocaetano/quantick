//! Golden paint lists of the connection's overlay, chip and slot over fixed
//! inputs, measured by a font a test can work out by hand.
use super::*;
use crate::logo_shatter::CellPose;
use quantick_appearance::scene::testkit::{FixedMeasure, assert_golden};

/// The popup's own word for the overlay's control.
const RECONNECT: &str = "Reconnect";

fn dark() -> ResolvedTheme {
    ResolvedTheme::default()
}

fn light() -> ResolvedTheme {
    ResolvedTheme::parse(quantick_appearance::LIGHT).expect("the bundled light theme parses")
}

fn rect(left: f32, top: f32, right: f32, bottom: f32) -> FlowRect {
    FlowRect {
        left,
        top,
        right,
        bottom,
    }
}

fn words(meta: &str, reconnect: bool) -> OverlayWords {
    OverlayWords {
        verb: "No connection to",
        meta: meta.to_owned(),
        reconnect,
    }
}

fn lay_out(area: FlowRect, words: &OverlayWords, control: Option<&str>) -> Overlay {
    overlay(area, ("X", words), control, &dark(), &FixedMeasure)
}

fn dot(name: &'static str, look: DotLook) -> Dot {
    Dot {
        name,
        look,
        hover: "",
    }
}

/// The group at two thirds down: the verb in the title ink, the symbol four
/// points after it in the meta ink, the meta line under it, and the control
/// at the foot, resting in the action ink and lit in the title ink. No plate
/// stands behind any of it.
#[test]
fn the_overlay_centres_its_group_under_the_logo() {
    let area = rect(0.0, 0.0, 800.0, 200.0);
    let words = words("Replay · never connected", true);
    let laid = lay_out(area, &words, Some(RECONNECT));
    let control = laid.control.clone().expect("offered");
    assert_eq!(control.hit, rect(367.0, 172.0, 433.0, 190.0));
    assert!(laid.control_fits(area));
    assert_golden(
        &laid.clone().prims(false, &dark()),
        &[
            "text \"No connection to\" 338.5,132 TopLeft Body@14 #d7dde8ff",
            "text \"X\" 454.5,132 TopLeft Body@14 #7c8799ff",
            "text \"Replay · never connected\" 334,152 TopLeft Monospace@11 #7c8799ff",
            "text \"Reconnect\" 373,175 TopLeft Body@12 #7c8799ff",
        ],
    );
    let lit = laid.prims(true, &dark());
    assert_golden(
        &lit[3..],
        &["text \"Reconnect\" 373,175 TopLeft Body@12 #d7dde8ff"],
    );
    assert!(
        !lit.iter().any(|prim| matches!(prim, ScenePrim::Rect(..))),
        "no backing plate"
    );
}

/// A light surface strikes the control twice, a hair apart, so it reads bold.
#[test]
fn a_light_surface_strikes_the_control_bold() {
    let area = rect(0.0, 0.0, 800.0, 200.0);
    let words = words("Replay · never connected", true);
    let laid = overlay(
        area,
        ("X", &words),
        Some(RECONNECT),
        &light(),
        &FixedMeasure,
    );
    assert_golden(
        &laid.prims(false, &light())[3..],
        &[
            "text \"Reconnect\" 373.4,175 TopLeft Body@12 #202020ff",
            "text \"Reconnect\" 373,175 TopLeft Body@12 #202020ff",
        ],
    );
}

/// A control that would leave the rect is not offered, and the group
/// recentres without it.
#[test]
fn a_control_with_no_room_is_not_offered() {
    let words = words("Replay · never connected", true);
    let roomy = rect(0.0, 0.0, 800.0, 400.0);
    assert!(lay_out(roomy, &words, Some(RECONNECT)).control_fits(roomy));
    let short = rect(0.0, 500.0, 800.0, 540.0);
    assert!(!lay_out(short, &words, Some(RECONNECT)).control_fits(short));
    let bare = lay_out(short, &words, None);
    assert!(!bare.control_fits(short), "no control, nothing fits");
    assert_golden(
        &bare.prims(false, &dark()),
        &[
            "text \"No connection to\" 338.5,509 TopLeft Body@14 #d7dde8ff",
            "text \"X\" 454.5,509 TopLeft Body@14 #7c8799ff",
            "text \"Replay · never connected\" 334,529 TopLeft Monospace@11 #7c8799ff",
        ],
    );
}

/// The control's room is measured on its own label: a pane wide enough for
/// Reconnect may be too narrow for a roll.
#[test]
fn the_control_is_measured_on_the_label_it_offers() {
    let words = words("down", true);
    let narrow = rect(0.0, 0.0, 90.0, 400.0);
    assert!(lay_out(narrow, &words, Some(RECONNECT)).control_fits(narrow));
    assert!(!lay_out(narrow, &words, Some("Roll to WINFUT_Z26")).control_fits(narrow));
}

/// A title or meta line wider than the pane wraps rather than running out
/// of it: the symbol drops under the verb, the meta breaks at its spaces.
#[test]
fn a_narrow_pane_wraps_the_title_and_the_meta() {
    let area = rect(0.0, 0.0, 120.0, 400.0);
    let words = words("Replay · attempting.", false);
    assert_golden(
        &lay_out(area, &words, None).prims(false, &dark()),
        &[
            "text \"No connection to\" 4,264 TopLeft Body@14 #d7dde8ff",
            "text \"X\" 4,278 TopLeft Body@14 #7c8799ff",
            "text \"Replay ·\" 24.25,298 TopLeft Monospace@11 #7c8799ff",
            "text \"attempting.\" 24.25,309 TopLeft Monospace@11 #7c8799ff",
        ],
    );
}

/// A run of spaces stays inside its row, so the padding dots of a wrapped
/// walking step stay clear.
#[test]
fn a_wrapped_meta_line_keeps_its_padding_clear() {
    let area = rect(0.0, 0.0, 25.0, 400.0);
    let words = OverlayWords {
        verb: "",
        meta: "aaaa  bb.".to_owned(),
        reconnect: false,
    };
    let painted: Vec<_> =
        quantick_appearance::scene::texts(&lay_out(area, &words, None).prims(false, &dark()))
            .map(str::to_owned)
            .collect();
    assert_eq!(painted, ["", "X", "aaaa", "bb."]);
}

/// The walking dots never move the words: each step measures as wide as
/// `...`, and words without dots get no padding; only the words are painted.
#[test]
fn walking_dots_keep_the_words_still() {
    let width = |text| {
        let slot = Slot {
            job: false,
            text,
            glyph: "@",
        };
        slot_width(&slot, &FixedMeasure)
    };
    assert_eq!(width("attempting."), width("attempting..."));
    assert_eq!(width("attempting.."), width("attempting..."));
    assert_eq!(width("loading history"), 15.0 * 5.5);
    assert_eq!(steady("waiting."), ("waiting...".to_owned(), 8));
}

/// The slot: the job's glyph, a gap, then its words, all ending at `right`
/// in the ink it is given; the padding dots stay clear.
#[test]
fn the_slot_ends_at_its_right_edge_in_its_ink() {
    let slot_of = |job| Slot {
        job,
        text: "loading.",
        glyph: "@",
    };
    let strip = rect(0.0, 0.0, 400.0, 24.0);
    let ink = PremultipliedRgba::from_rgb(242, 244, 247);
    assert_golden(
        &slot(400.0, strip, &slot_of(true), ink, &FixedMeasure),
        &[
            "text \"@\" 335.5,6.5 TopLeft Body@11 #f2f4f7ff",
            "text \"loading.\" 345,6.5 TopLeft Body@11 #f2f4f7ff",
        ],
    );
    assert_golden(
        &slot(400.0, strip, &slot_of(false), ink, &FixedMeasure),
        &["text \"loading.\" 345,6.5 TopLeft Body@11 #f2f4f7ff"],
    );
}

/// The chip paints in grades of the ink it is given: the border and the
/// words in their shares, an ok dot whole, a waiting one faint, and an
/// attempt at its pulse. Each dot answers a hover over itself and its word.
#[test]
fn the_chip_grades_the_ink_it_is_given() {
    let dots = [
        dot("feed", DotLook::Solid),
        dot("book", DotLook::Faint),
        dot("tape", DotLook::Pulsing),
    ];
    let look = ChipLook {
        ink: PremultipliedRgba::from_rgb(200, 200, 200),
        words: true,
        pulse: 0.5,
    };
    let strip = rect(0.0, 0.0, 400.0, 24.0);
    let (prims, areas) = chip(400.0, strip, &dots, look, &FixedMeasure);
    assert_golden(
        &prims,
        &[
            "outline 280,3 400,21 r9 w1 #46464659",
            "circle 290,12 r3 #c8c8c8ff",
            "text \"feed\" 297,7 TopLeft Monospace@10 #969696bf",
            "circle 328,12 r3 #50505066",
            "text \"book\" 335,7 TopLeft Monospace@10 #969696bf",
            "circle 366,12 r3 #4b4b4b60",
            "text \"tape\" 373,7 TopLeft Monospace@10 #969696bf",
        ],
    );
    assert_eq!(
        areas,
        [
            rect(285.0, 3.0, 319.0, 21.0),
            rect(323.0, 3.0, 357.0, 21.0),
            rect(361.0, 3.0, 395.0, 21.0),
        ]
    );
    let alone = ChipLook {
        words: false,
        ..look
    };
    let (prims, _) = chip(400.0, strip, &dots, alone, &FixedMeasure);
    assert_golden(
        &prims,
        &[
            "outline 356,3 400,21 r9 w1 #46464659",
            "circle 366,12 r3 #c8c8c8ff",
            "circle 378,12 r3 #50505066",
            "circle 390,12 r3 #4b4b4b60",
        ],
    );
}

/// The logo's cells land at the overlay's corner, in their grey faded by
/// their alpha, two triangles each.
#[test]
fn the_logo_mesh_sits_at_the_overlay_corner() {
    let pose = CellPose {
        center: [10.0, 20.0],
        side: 4.0,
        rotation: 0.0,
        grey: 3,
        alpha: 0.5,
    };
    let mut palette = [PremultipliedRgba::from_rgb(0, 0, 0); 256];
    palette[3] = PremultipliedRgba::from_rgb(200, 100, 50);
    let mesh = crate::logo_shatter::mesh(&[pose], [100.0, 50.0], &palette);
    let faded = PremultipliedRgba::from_rgb(200, 100, 50).gamma_multiply(0.5);
    assert_eq!(
        mesh.vertices,
        [
            ([108.0, 68.0], faded),
            ([112.0, 68.0], faded),
            ([112.0, 72.0], faded),
            ([108.0, 72.0], faded),
        ]
    );
    assert_eq!(mesh.indices, [0, 1, 2, 0, 2, 3]);
}
