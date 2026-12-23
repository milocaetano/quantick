//! The three aggression-bubble looks the app keeps, pinned as they draw.
//!
//! "Crypto default", "mini index regions" with its bubbles merged by region,
//! and the blue and amber regional FLOW a tick chart draws when its look
//! names no tick bubbles. Each is drawn over an unchanged recording of the
//! venue it is used on, at a few zooms, on the bars it is used on: the
//! candles' executions on tick bars, and the tape, the dots left on the
//! candles when no tape stands beside them and the quiet candle dots on
//! tick, time and renko bars.
//!
//! The golden holds every disc and label by place, size, quantity and colour.
//! A mesh is held by its size, its bounds and its colours, never by each
//! vertex: a vertex comes out of `sin`, whose last bit is the platform's.
//! The approved WIN tape has its own, stricter golden (`approved_win_tape`).
//!
//! When this fails a kept look changed. Fix the change; replace the golden
//! with the file the failing run wrote only when the trader wants the change.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fmt::Write as _;

use quantick_appearance::scene::{Ink, ScenePrim};
use quantick_chart::geometry::PriceScale;
use quantick_chart::state::ChartState;
use quantick_chart::viewport::Viewport;
use quantick_engine::test_support::dec;
use quantick_engine::{Side, Trade};
use quantick_orderflow::HeatmapConfig;
use quantick_stores::bubble_presets::{self, BubblePreset};
use rust_decimal::prelude::ToPrimitive as _;

#[path = "kept_looks/candles.rs"]
mod candles;
#[path = "kept_looks/tape.rs"]
mod tape;

const GOLDEN: &str = include_str!("fixtures/kept_looks.golden.txt");
const HEIGHT: f32 = 500.0;

/// A recording and the bars its venue's look is used on.
struct Market {
    name: &'static str,
    csv: &'static str,
    /// Tick bars, then time bars, then renko bars.
    bars: [&'static str; 3],
}

const WIN: Market = Market {
    name: "WINV26",
    csv: include_str!("fixtures/win_2026_09_22_approved_tape.csv"),
    bars: ["tick:200", "time:10s", "renko:5"],
};
const SPOT: Market = Market {
    name: "BTCUSDT",
    csv: include_str!("fixtures/btc/spot-busy.csv"),
    bars: ["tick:50", "time:5s", "renko:200"],
};
const PERPETUAL: Market = Market {
    name: "BTCUSDT.p",
    csv: include_str!("fixtures/btc/perpetual-busy.csv"),
    bars: ["tick:200", "time:5s", "renko:20"],
};

impl Market {
    fn trades(&self) -> Vec<Trade> {
        let rows = self
            .csv
            .lines()
            .filter(|line| line.starts_with(|first: char| first.is_ascii_digit()));
        rows.map(|line| {
            let fields: Vec<_> = line.split(',').collect();
            Trade {
                agg_id: fields[0].parse().unwrap(),
                timestamp_ms: fields[1].parse().unwrap(),
                price: dec(fields[2]),
                quantity: dec(fields[3]),
                side: match fields[4] {
                    "buy" => Side::Buy,
                    "sell" => Side::Sell,
                    other => panic!("aggressor side {other}"),
                },
            }
        })
        .collect()
    }

    /// The recording cut into `bars`, with the ladders the candle dots read.
    fn chart(&self, bars: &str) -> ChartState {
        let trades = self.trades();
        let mut state = ChartState::new(parse_bars(bars));
        for trade in &trades {
            state.ingest_live(trade);
        }
        let step = state
            .tape_price_step()
            .expect("the recording shows its step");
        state.set_footprint_group(step);
        state.set_footprint_enabled(true);
        state
    }
}

fn parse_bars(text: &str) -> quantick_chart::state::BarConfiguration {
    quantick_engine::bar_registry::BUILTIN_BARS
        .parse(text)
        .expect("the bars parse")
}

/// The shipped look `name`. The merged regions of "mini index regions" are
/// drawn whole here, never divided at each region's peaks.
fn look(name: &str) -> BubblePreset {
    let shipped = include_str!("../../ui-egui/config/bubbles.toml");
    let whole: Vec<&str> = (shipped.lines())
        .filter(|line| !line.trim_start().starts_with("peak_spheres"))
        .collect();
    let file = bubble_presets::parse(&whole.join("\n")).expect("the shipped looks parse");
    file.get(name).expect("a shipped look").clone()
}

/// A pane's settings in `look`, its executions drawn and its book off.
fn config(look: &BubblePreset) -> HeatmapConfig {
    let mut config = HeatmapConfig {
        enabled: false,
        show_aggressions: true,
        projection_demand: true,
        ..HeatmapConfig::default()
    };
    look.apply_to(&mut config);
    config.live_lane.enabled = true;
    config.live_lane.show_aggressions = true;
    config.sanitize();
    config
}

/// The price axis fitted to the bars in `slots`.
fn fit(state: &ChartState, slots: std::ops::Range<usize>) -> (f64, f64) {
    let bars = state.bars().iter().chain(state.partial());
    let (low, high) =
        bars.skip(slots.start)
            .take(slots.len())
            .fold((f64::MAX, f64::MIN), |(low, high), bar| {
                let (bar_low, bar_high) = (bar.low.to_f64().unwrap(), bar.high.to_f64().unwrap());
                (low.min(bar_low), high.max(bar_high))
            });
    let pad = (high - low).max(1.0) * 0.05;
    (low - pad, high + pad)
}

fn total(state: &ChartState) -> usize {
    state.bars().len() + usize::from(state.partial().is_some())
}

fn fnv(bytes: impl IntoIterator<Item = u8>) -> u64 {
    bytes.into_iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn hex(ink: Ink) -> String {
    match ink {
        Ink::Token(token, opacity) => format!("{token:?}*{opacity:.3}"),
        Ink::Rgba(rgba) => {
            let [r, g, b, a] = rgba.to_array();
            format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
        }
    }
}

/// One line per prim.
fn write_prims(out: &mut String, prims: &[ScenePrim]) {
    for prim in prims {
        let _ = match prim {
            ScenePrim::Circle([x, y], r, ink) => {
                writeln!(out, "circle {x:.2},{y:.2} r={r:.2} {}", hex(*ink))
            }
            ScenePrim::Text(run) => writeln!(
                out,
                "text {:?} {:.2},{:.2} {:?}@{:.1} {}",
                run.text,
                run.at[0],
                run.at[1],
                run.align,
                run.size,
                hex(run.ink)
            ),
            ScenePrim::Mesh(mesh) => {
                let bounds = mesh.vertices.iter().fold(
                    [f32::MAX, f32::MAX, f32::MIN, f32::MIN],
                    |[l, t, r, b], ([x, y], _)| [l.min(*x), t.min(*y), r.max(*x), b.max(*y)],
                );
                let colours = fnv(mesh.vertices.iter().flat_map(|(_, ink)| ink.to_array()));
                writeln!(
                    out,
                    "mesh vertices={} indices={} bounds={bounds:.1?} colours={colours:016x}",
                    mesh.vertices.len(),
                    mesh.indices.len(),
                )
            }
            ScenePrim::Quads(quads) => {
                writeln!(out, "quads {}", quads.0.len()).unwrap();
                for quad in &quads.0 {
                    let (left, right) = (Ink::Rgba(quad.left), Ink::Rgba(quad.right));
                    writeln!(out, "  {:.2?} {} {}", quad.rect, hex(left), hex(right)).unwrap();
                }
                Ok(())
            }
            other => writeln!(
                out,
                "{}",
                quantick_appearance::scene::testkit::describe(std::slice::from_ref(other),)[0]
            ),
        };
    }
}

/// Name `case` in the log with the hash of every bit it drew, so two builds
/// on one machine compare exactly, past what the golden rounds.
fn log_exact(case: &str, drawn: &impl std::fmt::Debug) {
    println!("exact {:016x} {case}", fnv(format!("{drawn:?}").bytes()));
}

fn draw_all() -> String {
    let mut out = String::from(
        "# The kept bubble looks as drawn. Read crates/stores/tests/kept_looks.rs first.\n",
    );
    let (crypto, mini) = (look("Crypto default"), look("mini index regions"));
    let regional = |mut look: BubblePreset| {
        look.tick_bubbles = None;
        look
    };
    assert!(crypto.tick_bubbles.is_some() && mini.tick_bubbles.is_some());
    for (name, look, market) in [
        ("Crypto default", crypto.clone(), &SPOT),
        ("Crypto default", crypto.clone(), &PERPETUAL),
        ("mini index regions", mini.clone(), &WIN),
        ("regional FLOW", regional(crypto.clone()), &SPOT),
        ("regional FLOW", regional(mini.clone()), &WIN),
    ] {
        candles::draw(&mut out, name, &config(&look), market);
    }
    for (name, look, market) in [
        ("Crypto default", &crypto, &SPOT),
        ("Crypto default", &crypto, &PERPETUAL),
        ("mini index regions", &mini, &WIN),
    ] {
        tape::draw(&mut out, name, &config(look), market);
    }
    for market in [&SPOT, &WIN] {
        tape::draw_candle_dots(&mut out, market);
    }
    out
}

#[test]
fn the_kept_looks_draw_as_pinned() {
    let drawn = draw_all();
    if drawn == GOLDEN {
        return;
    }
    let written = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("kept_looks.golden.txt");
    std::fs::write(&written, &drawn).expect("the drawn looks are written");
    let line = (GOLDEN.lines().zip(drawn.lines()))
        .position(|(pinned, now)| pinned != now)
        .unwrap_or_else(|| GOLDEN.lines().count().min(drawn.lines().count()));
    let at = |text: &str| text.lines().nth(line).unwrap_or("<end of file>").to_owned();
    panic!(
        "a kept bubble look changed at line {} of the golden:\n  pinned: {}\n  now:    {}\n\
         everything drawn now is in {}",
        line + 1,
        at(GOLDEN),
        at(&drawn),
        written.display()
    );
}

/// The scale of a price axis over the whole height.
fn scale(range: (f64, f64)) -> PriceScale {
    PriceScale::from_range(range.0, range.1, 0.0, HEIGHT)
}

fn camera(px_per_bar: f32) -> Viewport {
    let mut viewport = Viewport::new();
    viewport.set_px_per_bar(px_per_bar);
    viewport
}
