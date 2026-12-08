//! The look of every drawing tool, frozen where the tools live.
//!
//! For every registered tool, painted plain and selected, plus a fixed range
//! profile and an anchored VWAP with real cached rows and a projecting fib
//! extension, this records the [`MarkScene`] the tool hands a renderer, one
//! file per tool under `tests/scene_golden/<tool-id>.txt`. Labels are sized
//! by [`FixedAdvance`], so geometry that follows text (plates, tags) is
//! recorded too. Floats are written to three decimals: a last-bit difference
//! between platforms' maths libraries never fails the golden.
//!
//! A look change re-records only its own tool's file. Setting
//! `QUANTICK_BLESS_DRAWINGS_GOLDEN` rewrites the files; review the diff it
//! leaves as the look change it is. How a scene becomes egui shapes is the
//! app renderer's contract (`drawings_scene_golden` in `quantick-ui-egui`).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use quantick_engine::{BarSpec, Side, Trade, bar_registry::BarConfiguration};
use rust_decimal::Decimal;

use crate::anchored::{
    AnchoredAverage, AverageInputs, AverageRequest, ProfileInputs, ProfileRequest, RangeProfile,
};
use crate::chart::PriceScale;
use crate::{
    AvwapPayload, ChartPoint, DRAWING_TOOLS, DrawContext, DrawingPayload, DrawingStyle,
    DrawingTool, FibExtend, FibPayload, FontSpec, FrvpPayload, MarkScene, Px, PxRect, TextMetrics,
    ValueUnit,
};

const GOLDEN_DIR: &str = "tests/scene_golden";

const CHART: PxRect = PxRect::from_min_max(Px { x: 0.0, y: 0.0 }, Px { x: 500.0, y: 300.0 });

/// Anchors a fixture takes from, in order; a tool takes as many as it needs.
const ANCHORS: [Px; 3] = [
    Px { x: 140.0, y: 90.0 },
    Px { x: 340.0, y: 210.0 },
    Px { x: 260.0, y: 250.0 },
];

/// The path a freehand tool is given: a stroke, not a declared count.
const PATH: [Px; 5] = [
    Px { x: 100.0, y: 100.0 },
    Px { x: 130.0, y: 120.0 },
    Px { x: 170.0, y: 110.0 },
    Px { x: 200.0, y: 150.0 },
    Px { x: 240.0, y: 140.0 },
];

/// A deterministic stand-in for the window's fonts: every character advances
/// 0.6 em and every line is 1.25 em tall.
struct FixedAdvance;

impl TextMetrics for FixedAdvance {
    fn size(&self, text: &str, font: FontSpec) -> Px {
        let widest = text.lines().map(|line| line.chars().count()).max();
        let lines = text.lines().count().max(1);
        Px::new(
            widest.unwrap_or(0) as f32 * font.size_px * 0.6,
            lines as f32 * font.size_px * 1.25,
        )
    }
}

struct Fixture {
    /// The section heading inside the tool's file.
    label: &'static str,
    tool: DrawingTool,
    points: Vec<Px>,
    payload: Box<dyn DrawingPayload>,
    scale: PriceScale,
}

fn tool(id: &str) -> DrawingTool {
    DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == id)
        .expect("registered fixture tool")
}

fn trade(id: u64, ms: i64, price: i64, quantity: i64) -> Trade {
    Trade {
        agg_id: id,
        timestamp_ms: ms,
        price: Decimal::from(price),
        quantity: Decimal::from(quantity),
        side: Side::Buy,
    }
}

/// A profile at a real B3 price, grouped by 10, four rows deep.
fn profile_payload() -> FrvpPayload {
    let group = Decimal::from(10);
    let mut builder = BarConfiguration::from(BarSpec::Tick(1)).build();
    let mut footprint = quantick_engine::FootprintBuilder::new(group, 4096);
    let mut closed = Vec::new();
    for (index, &(price, quantity)) in [(95_010, 10), (95_020, 8), (95_000, 7), (94_990, 2)]
        .iter()
        .enumerate()
    {
        let trade = trade(index as u64 + 1, 0, price, quantity);
        builder.push_into(&trade, &mut closed);
        footprint.push(&trade);
    }
    let bars = vec![closed.pop().expect("the fixture closes a bar"); 20];
    let ladder = footprint.close().expect("the fixture traded");
    let mut cache = None;
    RangeProfile::refresh(
        &mut cache,
        ProfileRequest {
            min_bar: 0.0,
            max_bar: f32::MAX,
            extend_right: true,
            approximate_history: false,
            value_area_pct: 70,
        },
        &ProfileInputs {
            closed: &bars,
            ladders: &[ladder],
            prefix: &[],
            partial_ladder: None,
            group,
            series_revision: 0,
            partial_version: 0,
            blocked: false,
            side_inferred: false,
            partial_bucket_slot: None,
            budget: 1500,
        },
    );
    FrvpPayload {
        cache,
        ..FrvpPayload::default()
    }
}

/// An anchored VWAP over a twelve-print tape cut as tick(3) bars, anchored
/// on bar 1.
fn vwap_payload() -> AvwapPayload {
    let mut builder = BarConfiguration::from(BarSpec::Tick(3)).build();
    let mut bars = Vec::new();
    let prints = [
        (100, 1),
        (100, 1),
        (100, 1),
        (112, 2),
        (80, 2),
        (96, 4),
        (144, 2),
        (112, 2),
        (128, 4),
        (96, 4),
        (64, 4),
        (80, 8),
    ];
    for (index, &(price, quantity)) in prints.iter().enumerate() {
        let trade = trade(index as u64 + 1, 1_000 * index as i64, price, quantity);
        builder.push_into(&trade, &mut bars);
    }
    let mut payload = AvwapPayload::default();
    AnchoredAverage::refresh(
        &mut payload.cache,
        AverageRequest {
            anchor_bar: 1.0,
            source: payload.source,
            bands: payload.bands,
        },
        &AverageInputs {
            closed: &bars,
            partial: None,
            prefix: &[],
            timeline_revision: 0,
        },
    );
    payload
}

/// A fib extension projecting forward; a fresh one opens finite.
fn projecting_fib() -> Box<dyn DrawingPayload> {
    let mut payload = tool("fib-extension").default_payload();
    payload
        .as_any_mut()
        .downcast_mut::<FibPayload>()
        .expect("a fib extension carries a fib payload")
        .extend = FibExtend::Forward;
    payload
}

fn fixtures() -> Vec<Fixture> {
    let plain = PriceScale::from_range(0.0, 300.0, 0.0, 300.0);
    let mut fixtures: Vec<Fixture> = DRAWING_TOOLS
        .into_iter()
        .map(|tool| Fixture {
            label: "default",
            tool,
            points: if tool.freehand() {
                PATH.to_vec()
            } else {
                ANCHORS[..tool.required_points()].to_vec()
            },
            payload: tool.default_payload(),
            scale: plain,
        })
        .collect();
    fixtures.extend([
        Fixture {
            label: "with rows",
            tool: tool("fixed-range-profile"),
            points: vec![Px::new(100.0, 150.0), Px::new(400.0, 150.0)],
            payload: Box::new(profile_payload()),
            scale: PriceScale::from_range(94_950.0, 95_070.0, 0.0, 300.0),
        },
        Fixture {
            label: "with rows",
            tool: tool("anchored-vwap"),
            points: vec![Px::new(120.0, 150.0)],
            payload: Box::new(vwap_payload()),
            scale: PriceScale::from_range(40.0, 160.0, 0.0, 300.0),
        },
        Fixture {
            label: "projecting forward",
            tool: tool("fib-extension"),
            points: ANCHORS[..tool("fib-extension").required_points()].to_vec(),
            payload: projecting_fib(),
            scale: plain,
        },
    ]);
    fixtures
}

/// The scene a chart band asks of one fixture: the under-candles body, then
/// the object itself.
fn scene(fixture: &Fixture, selected: bool) -> MarkScene {
    let anchors: Vec<ChartPoint> = fixture
        .points
        .iter()
        .enumerate()
        .map(|(index, point)| {
            ChartPoint::at(index as f32 * 2.0 + 1.0, fixture.scale.price_at(point.y))
        })
        .collect();
    let style = DrawingStyle::default();
    let ctxt = DrawContext {
        appearance: quantick_appearance::ResolvedTheme::bundled_dark(),
        payload: fixture.payload.as_ref(),
        anchors: &anchors,
        scale: &fixture.scale,
        px_per_bar: 20.0,
        unit: ValueUnit::Price,
        primary_band: true,
        style,
        selected,
        halo: false,
        content_editing: false,
        text: &FixedAdvance,
    };
    let mut scene = MarkScene::default();
    fixture
        .tool
        .paint_under(&mut scene, CHART, style, &fixture.points, &ctxt);
    fixture
        .tool
        .paint(&mut scene, CHART, style, &fixture.points, &ctxt, selected);
    scene
}

/// `debug` with every float rewritten to three decimals; string literals,
/// integers and identifiers are kept as written.
fn fixed_precision(debug: &str) -> String {
    let chars: Vec<char> = debug.chars().collect();
    let mut out = String::with_capacity(debug.len());
    let mut in_string = false;
    let mut index = 0;
    while index < chars.len() {
        let current = chars[index];
        if in_string {
            out.push(current);
            if current == '\\' {
                if let Some(&escaped) = chars.get(index + 1) {
                    out.push(escaped);
                    index += 1;
                }
            } else if current == '"' {
                in_string = false;
            }
            index += 1;
            continue;
        }
        let after_word =
            index > 0 && (chars[index - 1].is_alphanumeric() || chars[index - 1] == '_');
        let number = current.is_ascii_digit()
            || (current == '-' && chars.get(index + 1).is_some_and(char::is_ascii_digit));
        if !number || after_word {
            in_string = current == '"';
            out.push(current);
            index += 1;
            continue;
        }
        let start = index;
        index += 1;
        while index < chars.len()
            && (chars[index].is_ascii_alphanumeric()
                || chars[index] == '.'
                || (chars[index] == '-' && chars[index - 1] == 'e'))
        {
            index += 1;
        }
        let token: String = chars[start..index].iter().collect();
        match token.parse::<f64>() {
            Ok(value) if token.contains(['.', 'e']) => {
                let rounded = format!("{value:.3}");
                out.push_str(if rounded == "-0.000" {
                    "0.000"
                } else {
                    &rounded
                });
            }
            _ => out.push_str(&token),
        }
    }
    out
}

/// Every tool's file, keyed by tool id, in the text the golden holds.
fn record() -> BTreeMap<&'static str, String> {
    let mut files: BTreeMap<&'static str, String> = BTreeMap::new();
    for fixture in fixtures() {
        let out = files.entry(fixture.tool.id()).or_default();
        for selected in [false, true] {
            let state = if selected { "selected" } else { "plain" };
            let _ = writeln!(out, "## {} {state}", fixture.label);
            for shape in scene(&fixture, selected).shapes {
                let _ = writeln!(out, "{}", fixed_precision(&format!("{shape:?}")));
            }
        }
    }
    files
}

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(GOLDEN_DIR)
}

/// Every registered tool paints exactly the scene its golden file holds, and
/// no file outlives its tool.
#[test]
fn every_tool_scene_matches_its_golden() {
    let dir = golden_dir();
    let recorded = record();
    if std::env::var_os("QUANTICK_BLESS_DRAWINGS_GOLDEN").is_some() {
        std::fs::create_dir_all(&dir).expect("create the scene golden directory");
        for (id, text) in &recorded {
            std::fs::write(dir.join(format!("{id}.txt")), text).expect("write a scene golden");
        }
    }
    let mut failures = Vec::new();
    for (id, painted) in &recorded {
        let Ok(golden) = std::fs::read_to_string(dir.join(format!("{id}.txt"))) else {
            failures.push(format!("{id}: no golden recorded"));
            continue;
        };
        let golden = golden.replace("\r\n", "\n");
        if let Some((line, (expected, actual))) = golden
            .lines()
            .zip(painted.lines())
            .enumerate()
            .find(|(_, (left, right))| left != right)
        {
            failures.push(format!(
                "{id}.txt line {}:\n golden:  {expected}\n painted: {actual}",
                line + 1
            ));
        } else if golden.lines().count() != painted.lines().count() {
            failures.push(format!(
                "{id}.txt: golden has {} lines, painted {}",
                golden.lines().count(),
                painted.lines().count()
            ));
        }
    }
    for entry in std::fs::read_dir(&dir).expect("the scene golden directory exists") {
        let path = entry.expect("a scene golden entry").path();
        let stem = path.file_stem().and_then(|stem| stem.to_str());
        if !stem.is_some_and(|stem| recorded.contains_key(stem)) {
            failures.push(format!("{}: no registered tool", path.display()));
        }
    }
    assert!(
        failures.is_empty(),
        "drawing scenes differ from their goldens (bless with \
         QUANTICK_BLESS_DRAWINGS_GOLDEN=1 for an intended look change):\n{}",
        failures.join("\n")
    );
}

/// The dump keeps strings and integers verbatim and fixes only floats.
#[test]
fn scene_golden_fixes_only_floats() {
    for (debug, fixed) in [
        ("x: 1.0, y: -0.00001", "x: 1.000, y: 0.000"),
        ("width: 1e-7, size: 2.5e3", "width: 0.000, size: 2500.000"),
        (
            "text: \"Target 110.50 \\\"1.5\\\"\"",
            "text: \"Target 110.50 \\\"1.5\\\"\"",
        ),
        (
            "PremultipliedRgba([1, 2, 3, 255]), Align2",
            "PremultipliedRgba([1, 2, 3, 255]), Align2",
        ),
        (
            "radius_px: inf, other: -inf, nan: NaN",
            "radius_px: inf, other: -inf, nan: NaN",
        ),
    ] {
        assert_eq!(fixed_precision(debug), fixed, "row {debug}");
    }
}
