//! Golden paint lists of the equity curve over fixed walks, in a fixed
//! 400 x 200 box at (10, 20) and a fake text measure (6 points a character,
//! 12 a line). Every number is pinned as written, so a move that shifts one
//! float of the window's paint fails here.
use quantick_appearance::PremultipliedRgba;
use quantick_engine::Side;
use quantick_engine::civil::TzOffset;
use quantick_sim::history;
use quantick_trading::ClosedTrade;

use super::*;
use crate::report::{HistoryRow, LoadedHistory, ReportPeriod, SourceFilter};

const BOX: [f32; 4] = [10.0, 20.0, 410.0, 220.0];

struct FixedMeasure;

impl TextMeasure for FixedMeasure {
    fn measure(&self, text: &str, _font: FontRole, _size: f32) -> [f32; 2] {
        [6.0 * text.chars().count() as f32, 12.0]
    }
}

fn light() -> ResolvedTheme {
    ResolvedTheme::parse(quantick_appearance::LIGHT).expect("the bundled light theme parses")
}

/// A view over trades that netted `pnls` points, one a minute.
fn view_of(pnls: &[i64]) -> ReportView {
    let mut refs = history::TradeRefs::default();
    let rows = pnls.iter().zip(1_i64..).map(|(&pnl, minute)| {
        let closed_ms = 1_773_666_000_000 + minute * 60_000;
        let trade = ClosedTrade::new(
            Side::Buy,
            Decimal::ONE,
            Decimal::from(100),
            Decimal::from(100 + pnl),
            closed_ms - 1_000,
            closed_ms,
        );
        HistoryRow {
            symbol: "WINZ26".to_owned(),
            source: Some(history::SessionSource::Live),
            trade_ref: refs.next(&trade),
            trade,
            session: None,
            tags: Vec::new(),
        }
    });
    let history = LoadedHistory {
        rows: rows.collect(),
        files: 1,
        unreadable_files: 0,
        problem_rows: 0,
        sessions: Default::default(),
    };
    let all = SourceFilter::All;
    ReportView::cut(
        &history,
        ReportPeriod::All,
        all,
        &Default::default(),
        TzOffset::new(0),
    )
}

fn scene(view: &ReportView, pointer: Option<[f32; 2]>, theme: &ResolvedTheme) -> Vec<String> {
    let walk = &view.equity.walks()[0];
    describe(&curve_scene(view, walk, BOX, pointer, theme, &FixedMeasure))
}

fn hex(ink: &Ink) -> String {
    let Ink::Rgba(rgba) = ink else {
        return format!("{ink:?}");
    };
    let [r, g, b, a] = PremultipliedRgba::to_array(*rgba);
    format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
}

fn points(points: &[[f32; 2]]) -> String {
    let points = points.iter().map(|[x, y]| format!("{x},{y}"));
    points.collect::<Vec<_>>().join(" ")
}

/// One line per prim, every number as written.
fn describe(prims: &[ScenePrim]) -> Vec<String> {
    let line = |s: &Stroke| format!("w{} {}", s.width, hex(&s.ink));
    prims
        .iter()
        .map(|prim| match prim {
            ScenePrim::Segment(ends, s) => format!("segment {} {}", points(ends), line(s)),
            ScenePrim::Line(ps, s) => format!("line {} {}", points(ps), line(s)),
            ScenePrim::Dashed(ps, s, dash, gap) => {
                format!("dashed {} {} {dash}/{gap}", points(ps), line(s))
            }
            ScenePrim::Polygon(ps, ink) => format!("polygon {} {}", points(ps), hex(ink)),
            ScenePrim::Rect([l, t, r, b], radius, ink) => {
                format!("rect {l},{t} {r},{b} r{radius} {}", hex(ink))
            }
            ScenePrim::Circle([x, y], radius, ink) => {
                format!("circle {x},{y} r{radius} {}", hex(ink))
            }
            ScenePrim::Text(run) => format!(
                "text {:?} {},{} {:?} {:?}{} {}",
                run.text,
                run.at[0],
                run.at[1],
                run.align,
                run.font,
                run.size,
                hex(&run.ink)
            ),
            other => format!("{other:?}"),
        })
        .collect()
}

/// The walk the curve goldens plot: E = 0, 6, 10, -4, -7, 2, so it gains,
/// crosses under water, draws down 10 → -7 and comes back over zero.
fn under_water_and_back() -> ReportView {
    view_of(&[6, 4, -14, -3, 9])
}

/// That walk's paint list with each colour role named, filled per theme.
const UNDER_WATER: [&str; 22] = [
    "segment 62,206 406,206 w1 {grid}",
    "text \"-7\" 56,206 Right Monospace10 {faint}",
    "segment 62,131.05882 406,131.05882 w1 {grid}",
    "text \"0\" 56,131.05882 Right Monospace10 {faint}",
    "segment 62,24 406,24 w1 {grid}",
    "text \"10\" 56,24 Right Monospace10 {faint}",
    "polygon 62,131.05882 130.8,66.82353 130.8,131.05882 62,131.05882 {gain}",
    "polygon 130.8,66.82353 199.6,24 199.6,131.05882 130.8,131.05882 {gain}",
    "polygon 199.6,24 248.74287,131.05882 199.6,131.05882 {gain}",
    "polygon 248.74287,131.05882 268.4,173.88235 268.4,131.05882 {loss}",
    "polygon 268.4,173.88235 337.2,206 337.2,131.05882 268.4,131.05882 {loss}",
    "polygon 337.2,206 390.71112,131.05882 337.2,131.05882 {loss}",
    "polygon 390.71112,131.05882 406,109.64706 406,131.05882 {gain}",
    "segment 62,131.05882 406,131.05882 w1 {border}",
    "line 62,131.05882 130.8,66.82353 199.6,24 268.4,173.88235 337.2,206 406,109.64706 w1.5 {line}",
    "dashed 199.6,24 337.2,24 w1 {sell} 2/3",
    "segment 337.2,24 337.2,206 w1 {sell}",
    "rect 243.40002,107 293.40002,123 r2 {chip}",
    "text \"-17 pts\" 247.40002,109 TopLeft Monospace10 {chip_ink}",
    "text \"1\" 62,220 BottomLeft Monospace10 {faint}",
    "text \"5\" 406,220 BottomRight Monospace10 {faint}",
    "text \"trades\" 234,220 BottomCentre Monospace10 {faint}",
];

fn under_water(inks: &[(&str, &str)]) -> Vec<String> {
    let fill = |line: &&str| {
        inks.iter().fold((*line).to_owned(), |line, (role, hex)| {
            line.replace(&format!("{{{role}}}"), hex)
        })
    };
    UNDER_WATER.iter().map(fill).collect()
}

#[test]
fn the_curve_lays_out_its_gains_its_drawdown_and_its_axis_in_each_theme() {
    let view = under_water_and_back();
    for (name, theme, inks) in [
        (
            "dark",
            ResolvedTheme::default(),
            [
                ("grid", "#171b2580"),
                ("faint", "#6e7887ff"),
                ("gain", "#083d381f"),
                ("loss", "#5b1a191f"),
                ("border", "#2e3648ff"),
                ("line", "#d2dae2ff"),
                ("sell", "#ef5350ff"),
                ("chip", "#ef5350ff"),
                ("chip_ink", "#0e121aff"),
            ],
        ),
        (
            "light",
            light(),
            [
                ("grid", "#bcbcbc80"),
                ("faint", "#707070ff"),
                ("gain", "#04260b1f"),
                ("loss", "#420f071f"),
                ("border", "#7c7c7cff"),
                ("line", "#202020ff"),
                ("sell", "#000000ff"),
                ("chip", "#15191eff"),
                ("chip_ink", "#ffffffff"),
            ],
        ),
    ] {
        assert_eq!(scene(&view, None, &theme), under_water(&inks), "{name}");
    }
}

/// The hover reads the trade nearest the pointer on a card clamped into the
/// box, and nothing outside the plot answers it.
#[test]
fn the_hover_card_reads_the_nearest_trade_inside_the_box() {
    let view = under_water_and_back();
    let dark = ResolvedTheme::default();
    let base = scene(&view, None, &dark);
    for (pointer, card) in [
        (
            // Nearest the last trade, under the box's top-right corner: the
            // card is pushed left and down into the box.
            [400.0, 30.0],
            &[
                "segment 406,24 406,206 w1 #6e7887ff",
                "rect 260,20 410,66 r4 #373f50ff",
                "text \"#5 · WINZ26 · LONG 1 · \" 266,25 TopLeft Monospace10 #d2dae2ff",
                "text \"equity +2 pts\" 266,37 TopLeft Monospace10 #d2dae2ff",
                "text \"2026-03-16 13:05\" 266,49 TopLeft Monospace10 #d2dae2ff",
            ][..],
        ),
        (
            // On the plot's left edge: the start, which has no stamp.
            [62.0, 100.0],
            &[
                "segment 62,24 62,206 w1 #6e7887ff",
                "rect 72,60 156,94 r4 #373f50ff",
                "text \"start\" 78,65 TopLeft Monospace10 #d2dae2ff",
                "text \"equity 0 pts\" 78,77 TopLeft Monospace10 #d2dae2ff",
            ][..],
        ),
        // In the tick gutter and under the plot: no hover.
        ([61.0, 100.0], &[][..]),
        ([200.0, 207.0], &[][..]),
    ] {
        let mut expected = base.clone();
        expected.extend(card.iter().map(|line| (*line).to_owned()));
        assert_eq!(scene(&view, Some(pointer), &dark), expected, "{pointer:?}");
    }
}

#[test]
fn one_trade_is_a_dot_and_says_there_is_no_curve_yet() {
    let view = view_of(&[5]);
    let expected = [
        "segment 62,206 406,206 w1 #171b2580",
        "text \"0\" 56,206 Right Monospace10 #6e7887ff",
        "segment 62,24 406,24 w1 #171b2580",
        "text \"5\" 56,24 Right Monospace10 #6e7887ff",
        "polygon 62,206 406,24 406,206 62,206 #083d381f",
        "segment 62,206 406,206 w1 #2e3648ff",
        "line 62,206 406,24 w1.5 #d2dae2ff",
        "circle 406,24 r2 #d2dae2ff",
        "text \"one trade — no curve yet\" 234,115 Centre Monospace10 #6e7887ff",
        "text \"1\" 62,220 BottomLeft Monospace10 #6e7887ff",
        "text \"1\" 406,220 BottomRight Monospace10 #6e7887ff",
        "text \"trades\" 234,220 BottomCentre Monospace10 #6e7887ff",
    ];
    assert_eq!(scene(&view, None, &ResolvedTheme::default()), expected);
}

/// Past `CURVE_MAX_POINTS` trades the line skips some and says so; at it,
/// every trade is drawn and the note stays away.
#[test]
fn the_curve_says_when_its_line_is_downsampled() {
    let note = "text \"curve downsampled to ~1000 points; every metric uses every trade\" \
                66,26 TopLeft Body10 #8692a4ff";
    for (trades, drawn, noted) in [
        (CURVE_MAX_POINTS, 1001, false),
        // The start, then the lowest and the highest of each three trades.
        (CURVE_MAX_POINTS + 1, 669, true),
    ] {
        let view = view_of(&vec![1; trades]);
        let lines = scene(&view, None, &ResolvedTheme::default());
        let line = lines
            .iter()
            .find(|line| line.starts_with("line "))
            .expect("a line");
        assert_eq!(line.split(' ').count() - 3, drawn, "{trades} trades");
        assert_eq!(
            lines.last().map(String::as_str) == Some(note),
            noted,
            "{trades} trades"
        );
    }
}
