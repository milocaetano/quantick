//! Golden paint lists of a market tab over fixed boxes and a fixed face
//! layout. Every number is pinned as written, so a move that shifts one float
//! of the strip's paint fails here.
use std::cmp::Ordering;

use quantick_session::tab_quote::{DayChange, TabIcon, TabQuote};
use quantick_stores::workspaces::WorkspaceLook;
use quantick_workspace::arrangement::strip::TabFeed;

use super::*;

fn ink(ink: Ink) -> String {
    match ink {
        Ink::Token(token, opacity) => format!("{token:?}*{opacity}"),
        Ink::Rgba(rgba) => {
            let [r, g, b, a] = rgba.to_array();
            format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
        }
    }
}

fn points(points: &[[f32; 2]]) -> String {
    let each = points.iter().map(|[x, y]| format!("{x},{y}"));
    each.collect::<Vec<_>>().join(" ")
}

/// One line per prim, every number as written.
fn describe(prims: &[ScenePrim]) -> Vec<String> {
    let line = |prim: &ScenePrim| match prim {
        ScenePrim::Plate([l, t, r, b], corners, fill, edge) => {
            let edge = edge.map_or("-".into(), |e| format!("w{} {}", e.width, ink(e.ink)));
            format!("plate {l},{t} {r},{b} r{corners:?} {} {edge}", ink(*fill))
        }
        ScenePrim::Rect([l, t, r, b], radius, fill) => {
            format!("rect {l},{t} {r},{b} r{radius} {}", ink(*fill))
        }
        ScenePrim::RectStroke([l, t, r, b], radius, edge) => {
            let (width, edge) = (edge.width, ink(edge.ink));
            format!("outline {l},{t} {r},{b} r{radius} w{width} {edge}")
        }
        ScenePrim::Polygon(at, fill) => format!("polygon {} {}", points(at), ink(*fill)),
        ScenePrim::Circle([x, y], radius, fill) => {
            format!("circle {x},{y} r{radius} {}", ink(*fill))
        }
        ScenePrim::Ring([x, y], radius, edge) => {
            format!("ring {x},{y} r{radius} w{} {}", edge.width, ink(edge.ink))
        }
        ScenePrim::Text(run) => {
            let [x, y] = run.at;
            let (text, align, font, size) = (&run.text, run.align, run.font, run.size);
            format!(
                "text {text:?} {x},{y} {align:?} {font:?}@{size} {}",
                ink(run.ink)
            )
        }
        other => format!("{other:?}"),
    };
    prims.iter().map(line).collect()
}

#[track_caller]
fn assert_golden(prims: &[ScenePrim], expected: &[&str]) {
    let actual = describe(prims);
    assert_eq!(
        actual,
        expected,
        "golden drifted; the scene is now:\n{}",
        actual.join("\n")
    );
}

/// A tab's sheet 100 points wide at (10, 0), its floor at 30.
const RECT: [f32; 4] = [10.0, 0.0, 110.0, 30.0];

fn spot(x: f32, dy: f32, pt: f32) -> Spot {
    Spot { x, dy, pt }
}

/// A face at the roomiest stage: every part has a spot.
fn layout() -> FaceLayout {
    FaceLayout {
        icon: spot(20.0, 0.0, 16.0),
        symbol: Some(spot(32.0, 0.0, 13.0)),
        tag: spot(80.0, 0.0, 9.0),
        tag_width: 22.0,
        code: spot(84.0, 0.5, 9.0),
        mark: Some(108.0),
        word: Some(spot(115.0, 0.0, 12.0)),
        price: Some(spot(150.0, 0.0, 12.0)),
        change: Some(spot(200.0, 0.0, 12.0)),
        width: 240.0,
    }
}

fn chip(feed: TabFeed) -> Chip {
    Chip {
        id: 1,
        label: "WINZ26 \u{b7} MetaTrader 5".into(),
        feed,
        workspace: "Default".into(),
        venue_code: "MT5".into(),
        tag_fill: None,
        icon: TabIcon {
            glyph: "W".into(),
            rgb: Some([0xF7, 0x93, 0x1A]),
        },
        quote: TabQuote {
            price: Some("172455".into()),
            change: Some(DayChange {
                text: "+0.41%".into(),
                sign: Ordering::Greater,
            }),
        },
        look: Some(WorkspaceLook {
            ink: [0xAA, 0x00, 0x11],
            symbol_ink: [0x12, 0x34, 0x56],
            capsule_fill: [0; 4],
            lit_fill: [0; 4],
        }),
    }
}

/// The body the face sits in: centred on y = 15.
const BODY: [f32; 4] = [0.0, 0.0, 240.0, 30.0];

#[test]
fn the_active_sheet_is_a_band_under_the_toolbar_sheet_with_its_corner() {
    assert_golden(
        &sheet(RECT, true, Some([0xAA, 0x00, 0x11])),
        &[
            "plate 10,0 110,6 r[6.0, 6.0, 0.0, 0.0] TabBand*1 -",
            "plate 10,2 110,32 r[4.0, 4.0, 0.0, 0.0] ToolbarSheet*1 -",
            "polygon 10,19 10,6 10.136297,4.9647236 10.535898,4 11.171573,3.171573 \
             12,2.5358982 12.964724,2.1362965 14,2 27,2 #aa0011ff",
        ],
    );
}

#[test]
fn an_idle_sheet_is_an_edged_block_and_a_tab_without_a_colour_has_no_corner() {
    assert_golden(
        &sheet(RECT, false, None),
        &["plate 10,0 110,32 r[6.0, 6.0, 0.0, 0.0] TabIdleFill*1 w1 TabIdleOutline*1"],
    );
}

#[test]
fn the_focus_ring_and_the_close_disc_wear_the_accent_and_the_hover_wash() {
    assert_golden(
        &[focus_ring(RECT), close_hover([50.0, 15.0])],
        &[
            "outline 11,1 109,29 r6 w2 Accent*1",
            "circle 50,15 r10 BareHover*1",
        ],
    );
}

/// The open tab: the asset's disc, the symbol twice in its workspace's ink,
/// the outlined tag, the live mark where the layout puts one, the price and
/// the change in the gain ink.
#[test]
fn the_open_face_wears_its_colours_and_strikes_the_symbol_twice() {
    let [lead, code, tail] = face((&chip(TabFeed::Live), &layout()), BODY, (true, true), 1.0);
    assert_golden(
        &lead.prims,
        &[
            "circle 20,15 r8 #f7931aff",
            "text \"W\" 20,15 Centre Body@9.92 #ffffffff",
            "text \"WINZ26\" 32,15 Left Body@13 #123456ff",
            "text \"WINZ26\" 32.35,15 Left Body@13 #123456ff",
            "outline 80.5,9.25 101.5,20.75 r3 w1 TextMuted*1",
        ],
    );
    assert_eq!(lead.clip, None);
    assert_eq!(
        code.clip,
        Some([80.0, 8.75, 102.0, 21.25]),
        "the code's tag"
    );
    assert_golden(
        &code.prims,
        &["text \"MT5\" 84,15.5 Left Body@9 TextMuted*1"],
    );
    assert_golden(
        &tail.prims,
        &[
            "circle 108,15 r3 BuyInk*1",
            "text \"172455\" 150,15 Left Body@12 TextPrimary*1",
            "text \"+0.41%\" 200,15 Left Body@12 TabChangeUp*1",
        ],
    );
}

/// A closed, unlit tab: a grey disc under the dark glyph, the symbol in the muted ink, the change
/// in the tab's ink; a broker route fills the tag and whitens its edge and
/// code. A font scale of 2 halves every size so the face paints the same.
#[test]
fn a_closed_face_is_grey_and_a_routed_tag_is_filled() {
    let mut routed = chip(TabFeed::Live);
    routed.tag_fill = Some([0x20, 0x40, 0x80]);
    let [lead, code, tail] = face((&routed, &layout()), BODY, (false, false), 2.0);
    assert_golden(
        &lead.prims,
        &[
            "circle 20,15 r8 #a0a0a0ff",
            "text \"W\" 20,15 Centre Body@4.96 #1e2329ff",
            "text \"WINZ26\" 32,15 Left Body@6.5 TextMuted*1",
            "text \"WINZ26\" 32.35,15 Left Body@6.5 TextMuted*1",
            "rect 80,8.75 102,21.25 r3 #204080ff",
            "outline 80.5,9.25 101.5,20.75 r3 w1 #ffffffff",
        ],
    );
    assert_golden(
        &code.prims,
        &["text \"MT5\" 84,15.5 Left Body@4.5 #ffffffff"],
    );
    assert_golden(
        &tail.prims,
        &[
            "circle 108,15 r3 BuyInk*1",
            "text \"172455\" 150,15 Left Body@6 TextMuted*1",
            "text \"+0.41%\" 200,15 Left Body@6 TextMuted*1",
        ],
    );
}

/// Every feed state's mark at the same spot, and "Replay" after its triangle.
#[test]
fn each_feed_state_marks_the_face_in_its_own_shape() {
    let mark = |feed| {
        let [_, _, tail] = face((&chip(feed), &layout()), BODY, (true, true), 1.0);
        describe(&tail.prims[..1])
    };
    assert_eq!(
        [
            TabFeed::Attention,
            TabFeed::Replay,
            TabFeed::Disconnected,
            TabFeed::Stopped,
        ]
        .map(mark),
        [
            ["polygon 108,11.25 111.75,15 108,18.75 104.25,15 Warn*1"],
            ["polygon 105,12 111,15 105,18 ReplayInk*1"],
            ["ring 108,15 r2.5 w1 Warn*1"],
            ["ring 108,15 r2.5 w1 TextFaint*1"],
        ]
        .map(|line| line.map(String::from).to_vec())
    );
    let [_, _, tail] = face((&chip(TabFeed::Replay), &layout()), BODY, (true, true), 1.0);
    assert_eq!(
        describe(&tail.prims[1..2]),
        ["text \"Replay\" 115,15 Left Body@12 ReplayInk*1"]
    );
}

/// The last squeeze drops the symbol, the word, the price and the change, and
/// keeps the icon, the tag and the code.
#[test]
fn a_squeezed_face_keeps_the_icon_and_the_tag() {
    let bare = FaceLayout {
        symbol: None,
        mark: None,
        word: None,
        price: None,
        change: None,
        ..layout()
    };
    let [lead, code, tail] = face((&chip(TabFeed::Replay), &bare), BODY, (true, true), 1.0);
    assert_eq!(lead.prims.len(), 3, "disc, glyph and tag");
    assert_eq!(code.prims.len(), 1);
    assert!(tail.prims.is_empty());
}

/// Home's glow is the shared mesh moved under the Q's centre, each vertex the
/// theme's glow scaled by its shade and the glow's strength.
#[test]
fn the_home_glow_is_the_mesh_under_the_q_at_its_strength() {
    let glow = PremultipliedRgba::from_premultiplied([200, 100, 50, 200]);
    let ScenePrim::Mesh(mesh) = home_glow([40.0, 15.0], glow, 0.5) else {
        panic!("the glow is a mesh");
    };
    let shared = glow_mesh();
    assert_eq!(mesh.indices, shared.indices);
    assert_eq!(mesh.vertices.len(), shared.vertices.len());
    assert_eq!(
        mesh.vertices[0],
        (
            [51.0, 16.0],
            PremultipliedRgba::from_premultiplied([100, 50, 25, 100])
        )
    );
    let rim = mesh.vertices.last().unwrap().1.to_array();
    assert_eq!(rim, [0, 0, 0, 0], "the rim fades out");
}
