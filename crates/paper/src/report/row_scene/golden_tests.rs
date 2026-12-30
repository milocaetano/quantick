//! Golden paint lists of the ledger's rows, the headline tiles and the trade
//! list over fixed trades in both bundled themes, with a fake text measure
//! (half the size a character, the size plus 4 a line). Every number is
//! pinned as written, so a move that shifts one float of the window's paint
//! fails here.
use quantick_appearance::PremultipliedRgba;
use quantick_appearance::paper::{DAY_PAD, SESSION_HEAD_PAD, ledger_frame};
use quantick_engine::civil::TzOffset;
use quantick_sim::history;
use quantick_trading::{ClosedTrade, TradeMode};

use super::*;
use crate::pnl::PnlReader;
use crate::report::fit::{fit_pieces, fit_session_head};
use crate::report::ledger_rows::{Exit, Item, TradeMeta};
use crate::report::{HistoryRow, LoadedHistory, ReportPeriod, SourceFilter};

const ROW: [f32; 4] = [10.0, 20.0, 330.0, 44.0];

struct HalfMeasure;

impl TextMeasure for HalfMeasure {
    fn measure(&self, text: &str, _font: FontRole, size: f32) -> [f32; 2] {
        [text.chars().count() as f32 * size / 2.0, size + 4.0]
    }
}

fn themes() -> [(&'static str, ResolvedTheme); 2] {
    let parse = |toml| ResolvedTheme::parse(toml).expect("a bundled theme parses");
    [
        ("light", parse(quantick_appearance::LIGHT)),
        ("dark", parse(quantick_appearance::DARK)),
    ]
}

fn hex(ink: &Ink) -> String {
    let Ink::Rgba(rgba) = ink else {
        return format!("{ink:?}");
    };
    let [r, g, b, a] = PremultipliedRgba::to_array(*rgba);
    format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
}

fn rect([l, t, r, b]: &[f32; 4]) -> String {
    format!("{l},{t} {r},{b}")
}

/// One line per prim, every number as written.
fn describe(prims: &[ScenePrim]) -> Vec<String> {
    prims
        .iter()
        .map(|prim| match prim {
            ScenePrim::Rect(bounds, radius, ink) => {
                format!("rect {} r{radius} {}", rect(bounds), hex(ink))
            }
            ScenePrim::Plate(bounds, [top, ne, bottom, se], ink, None)
                if top == ne && bottom == se =>
            {
                format!("ends {} r{top}/{bottom} {}", rect(bounds), hex(ink))
            }
            ScenePrim::RectStroke(bounds, radius, s) => {
                let ink = hex(&s.ink);
                format!("outline {} r{radius} w{} {ink}", rect(bounds), s.width)
            }
            ScenePrim::Segment([[x0, y0], [x1, y1]], s) => {
                format!("segment {x0},{y0} {x1},{y1} w{} {}", s.width, hex(&s.ink))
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
            ScenePrim::Spans(spans) => {
                let runs = spans.runs.iter().map(|run| {
                    let ink = hex(&run.ink);
                    format!("{:?} {:?}{} {ink}", run.text, run.font, run.size)
                });
                let runs = runs.collect::<Vec<_>>().join(" | ");
                let [x, y] = spans.at;
                let centred = if spans.centred { "centred" } else { "bottom" };
                format!("spans {x},{y} {centred} {runs}")
            }
            other => format!("{other:?}"),
        })
        .collect()
}

fn check(name: &str, got: &[String], want: &[&str]) {
    assert_eq!(got, want, "{name}: the paint list moved");
}

/// A trade closed at minute `minute` of 2026-11-09 UTC that netted `pnl`
/// points on one contract.
fn trade(side: Side, pnl: i64, minute: i64) -> ClosedTrade {
    let closed_ms = 1_794_182_400_000 + minute * 60_000;
    let exit = if side == Side::Buy {
        100 + pnl
    } else {
        100 - pnl
    };
    ClosedTrade::new(
        side,
        Decimal::ONE,
        Decimal::from(100),
        Decimal::from(exit),
        closed_ms - 95_000,
        closed_ms,
    )
}

fn meta(source: Option<SessionSource>, tags: &[String]) -> TradeMeta<'_> {
    TradeMeta {
        session: None,
        trade_ref: Default::default(),
        source,
        tags,
        pnl: PnlReader::plain().of("WINZ26"),
    }
}

#[test]
fn a_row_frame_paints_its_card_and_box_slices() {
    let mut got = Vec::new();
    for (name, theme) in themes() {
        for (day, session) in [
            (Some([true, false]), Some([true, true])),
            (Some([false, true]), None),
        ] {
            let frame = ledger_frame(theme.dark, day, session);
            got.push(format!("{name} {day:?} {session:?}"));
            got.extend(describe(&frame_scene(&frame, ROW, &theme)));
        }
    }
    check(
        "frame",
        &got,
        &[
            "light Some([true, false]) Some([true, true])",
            "ends 10,28 330,44 r4/0 #ffffffff",
            "outline 10.5,28.5 329.5,48.5 r4 w1 #9aa1abff",
            "ends 18,28 322,36 r5/5 #ffffffff",
            "outline 18.5,28.5 321.5,35.5 r5 w1 #c9ced6ff",
            "light Some([false, true]) None",
            "ends 10,20 330,44 r0/4 #ffffffff",
            "outline 10.5,15.5 329.5,43.5 r4 w1 #9aa1abff",
            "dark Some([true, false]) Some([true, true])",
            "ends 10,28 330,44 r4/0 #1e2330ff",
            "outline 10.5,28.5 329.5,48.5 r4 w1 #2e3648ff",
            "ends 18,28 322,36 r5/5 #262e40ff",
            "outline 18.5,28.5 321.5,35.5 r5 w1 #34405aff",
            "dark Some([false, true]) None",
            "ends 10,20 330,44 r0/4 #1e2330ff",
            "outline 10.5,15.5 329.5,43.5 r4 w1 #2e3648ff",
        ],
    );
}

#[test]
fn a_group_caption_and_the_show_older_row() {
    let mut got = Vec::new();
    for (name, theme) in themes() {
        got.push(name.to_owned());
        got.extend(describe(&group_header_scene(
            ROW,
            "THIS SESSION",
            3,
            &theme,
        )));
        for hovered in [false, true] {
            got.extend(describe(&more_row_scene(ROW, "v", 40, hovered, &theme)));
        }
    }
    check(
        "caption and more",
        &got,
        &[
            "light",
            "text \"THIS SESSION · 3\" 12,40 BottomLeft Monospace10 #2b3037ff",
            "text \"THIS SESSION · 3\" 12.4,40 BottomLeft Monospace10 #2b3037ff",
            "rect 16,24 324,40 r4 #ffffffff",
            "text \"v  show older · 40 more saved\" 170,32 Centre Monospace10 #505050ff",
            "rect 16,24 324,40 r4 #e2e2e2ff",
            "text \"v  show older · 40 more saved\" 170,32 Centre Monospace10 #505050ff",
            "dark",
            "text \"THIS SESSION · 3\" 12,40 BottomLeft Monospace10 #d2dae2ff",
            "text \"THIS SESSION · 3\" 12.4,40 BottomLeft Monospace10 #d2dae2ff",
            "rect 16,24 324,40 r4 #232936ff",
            "text \"v  show older · 40 more saved\" 170,32 Centre Monospace10 #96a0afff",
            "rect 16,24 324,40 r4 #2e3648ff",
            "text \"v  show older · 40 more saved\" 170,32 Centre Monospace10 #96a0afff",
        ],
    );
}

fn day_head(theme: &ResolvedTheme, available: f32, folded: bool) -> Head {
    let figures = "4 · +12.5 pts";
    let words = HeadWords {
        caret: "v",
        glyph: None,
        title: &["Mon 9 Nov 2026"],
        behind: "+25.00 BRL",
    };
    let style = HeadStyle {
        look: ledger_row(theme.dark, RowKind::Day),
        pad: DAY_PAD,
        bold: Bold::Left,
        folded,
        lit: false,
    };
    let fit: &HeadFit<'_> =
        &|width, texts, measure| fit_pieces(width, SIDE_GAP_PX, texts, figures, true, measure);
    Head::lay(&words, style, fit, available, theme, &HalfMeasure)
}

#[test]
fn a_day_header_sets_its_bold_date_and_signed_net() {
    let mut got = Vec::new();
    for (name, theme) in themes() {
        for (available, folded, hovered) in [(320.0, false, false), (120.0, true, true)] {
            let head = day_head(&theme, available, folded);
            let [left, top, ..] = ROW;
            let rect = [left, top, left + available, top + head.height()];
            got.push(format!("{name} {available} h{}", head.height()));
            got.extend(describe(&head.scene(rect, hovered, &theme)));
        }
    }
    check(
        "day header",
        &got,
        &[
            "light 320 h52",
            "ends 11,21 329,71 r3/0 #4a5059ff",
            "spans 20.4,29 centred \"v \" Body14 #f2f4f7ff | \"Mon 9 Nov 2026\" Monospace11 #f2f4f7ff",
            "spans 20,29 centred \"v \" Body14 #f2f4f7ff | \"Mon 9 Nov 2026\" Monospace11 #f2f4f7ff",
            "spans 248.5,30.5 bottom \"4 \" Monospace11 #d5dae1ff | \"· \" Monospace11 #d5dae1ff | \"+12.5 \" Monospace11 #d5dae1ff | \"pts\" Monospace11 #d5dae1ff",
            "spans 270,49 bottom \"+25.00 \" Monospace10 #d5dae1ff | \"BRL\" Monospace10 #d5dae1ff",
            "light 120 h67",
            "ends 11,21 129,86 r3/3 #2b3037ff",
            "spans 20.4,29 centred \"v \" Body14 #f2f4f7ff | \"Mon 9 Nov 2026\" Monospace11 #f2f4f7ff",
            "spans 20,29 centred \"v \" Body14 #f2f4f7ff | \"Mon 9 Nov 2026\" Monospace11 #f2f4f7ff",
            "spans 48.5,47 bottom \"4 \" Monospace11 #d5dae1ff | \"· \" Monospace11 #d5dae1ff | \"+12.5 \" Monospace11 #d5dae1ff | \"pts\" Monospace11 #d5dae1ff",
            "spans 70,64 bottom \"+25.00 \" Monospace10 #d5dae1ff | \"BRL\" Monospace10 #d5dae1ff",
            "dark 320 h52",
            "ends 11,21 329,71 r3/0 #2e3648ff",
            "spans 20.4,29 centred \"v \" Body14 #d2dae2ff | \"Mon 9 Nov 2026\" Monospace11 #d2dae2ff",
            "spans 20,29 centred \"v \" Body14 #d2dae2ff | \"Mon 9 Nov 2026\" Monospace11 #d2dae2ff",
            "spans 248.5,30.5 bottom \"4 \" Monospace11 #96a0afff | \"· \" Monospace11 #96a0afff | \"+12.5 \" Monospace11 #88cec7ff | \"pts\" Monospace11 #96a0afff",
            "spans 270,49 bottom \"+25.00 \" Monospace10 #96a0afff | \"BRL\" Monospace10 #96a0afff",
            "dark 120 h67",
            "ends 11,21 129,86 r3/3 #10141dff",
            "spans 20.4,29 centred \"v \" Body14 #d2dae2ff | \"Mon 9 Nov 2026\" Monospace11 #d2dae2ff",
            "spans 20,29 centred \"v \" Body14 #d2dae2ff | \"Mon 9 Nov 2026\" Monospace11 #d2dae2ff",
            "spans 48.5,47 bottom \"4 \" Monospace11 #96a0afff | \"· \" Monospace11 #96a0afff | \"+12.5 \" Monospace11 #88cec7ff | \"pts\" Monospace11 #96a0afff",
            "spans 70,64 bottom \"+25.00 \" Monospace10 #96a0afff | \"BRL\" Monospace10 #96a0afff",
        ],
    );
}

#[test]
fn a_session_header_wears_its_origin_glyph_and_lights_when_focused() {
    let mut got = Vec::new();
    for (name, theme) in themes() {
        for (broker, lit) in [(false, false), (true, true)] {
            let look = ledger_row(theme.dark, RowKind::Session);
            let origin = if broker {
                ("Broker", Token::Warn)
            } else {
                ("Simulator", look.detail)
            };
            let words = HeadWords {
                caret: ">",
                glyph: Some(origin),
                title: &["Live", " · 12:16–13:56"],
                behind: "-6.00 BRL",
            };
            let style = HeadStyle {
                look,
                pad: SESSION_HEAD_PAD,
                bold: Bold::Neither,
                folded: true,
                lit,
            };
            let fit: &HeadFit<'_> = &|width, texts, measure| {
                fit_session_head(width, SIDE_GAP_PX, texts, (5, "-3 pts"), measure)
            };
            let head = Head::lay(&words, style, fit, 300.0, &theme, &HalfMeasure);
            let rect = [10.0, 20.0, 310.0, 20.0 + head.height()];
            got.push(format!(
                "{name} broker={broker} lit={lit} h{}",
                head.height()
            ));
            got.extend(describe(&head.scene(rect, false, &theme)));
        }
    }
    check(
        "session header",
        &got,
        &[
            "light broker=false lit=false h46",
            "ends 11,21 309,65 r4/4 #e9ecefff",
            "spans 19,27 centred \"> \" Body14 #202020ff | \"Simulator \" Body10 #505050ff | \"Live\" Monospace11 #202020ff | \" · 12:16–13:56\" Monospace11 #202020ff",
            "spans 246,28.5 bottom \"5 \" Monospace11 #505050ff | \"· \" Monospace11 #505050ff | \"-3 \" Monospace11 #88181eff | \"pts\" Monospace11 #505050ff",
            "spans 256,47 bottom \"-6.00 \" Monospace10 #505050ff | \"BRL\" Monospace10 #505050ff",
            "light broker=true lit=true h46",
            "ends 11,21 309,65 r4/4 #c9ced6ff",
            "spans 19,27 centred \"> \" Body14 #202020ff | \"Broker \" Body10 #b23824ff | \"Live\" Monospace11 #202020ff | \" · 12:16–13:56\" Monospace11 #202020ff",
            "spans 246,28.5 bottom \"5 \" Monospace11 #505050ff | \"· \" Monospace11 #505050ff | \"-3 \" Monospace11 #88181eff | \"pts\" Monospace11 #505050ff",
            "spans 256,47 bottom \"-6.00 \" Monospace10 #505050ff | \"BRL\" Monospace10 #505050ff",
            "dark broker=false lit=false h46",
            "ends 11,21 309,65 r4/4 #262e40ff",
            "spans 19,27 centred \"> \" Body14 #d2dae2ff | \"Simulator \" Body10 #96a0afff | \"Live\" Monospace11 #d2dae2ff | \" · 12:16–13:56\" Monospace11 #d2dae2ff",
            "spans 246,28.5 bottom \"5 \" Monospace11 #96a0afff | \"· \" Monospace11 #96a0afff | \"-3 \" Monospace11 #f6a09fff | \"pts\" Monospace11 #96a0afff",
            "spans 256,47 bottom \"-6.00 \" Monospace10 #96a0afff | \"BRL\" Monospace10 #96a0afff",
            "dark broker=true lit=true h46",
            "ends 11,21 309,65 r4/4 #2e3648ff",
            "spans 19,27 centred \"> \" Body14 #d2dae2ff | \"Broker \" Body10 #ff6347ff | \"Live\" Monospace11 #d2dae2ff | \" · 12:16–13:56\" Monospace11 #d2dae2ff",
            "spans 246,28.5 bottom \"5 \" Monospace11 #96a0afff | \"· \" Monospace11 #96a0afff | \"-3 \" Monospace11 #f6a09fff | \"pts\" Monospace11 #96a0afff",
            "spans 256,47 bottom \"-6.00 \" Monospace10 #96a0afff | \"BRL\" Monospace10 #96a0afff",
        ],
    );
}

fn trade_scene(
    theme: &ResolvedTheme,
    words: &TradeWords<'_>,
    (selected, hovered): (bool, bool),
    available: f32,
) -> Vec<String> {
    let row = TradeRow::lay(
        words,
        selected,
        ">",
        [">", "v"],
        available,
        theme,
        &HalfMeasure,
    );
    let plate = [10.0, 20.0, 10.0 + available, 20.0 + row.height()];
    let scene = row.scene(plate, hovered, theme);
    let mut got = vec![format!("h{}", row.height())];
    got.extend(describe(&scene.plate));
    if let Some((clip, edge)) = &scene.edge {
        got.push(format!("edge clip {}", rect(clip)));
        got.extend(describe(std::slice::from_ref(edge)));
    }
    got.extend(describe(&scene.words));
    got
}

#[test]
fn trade_rows_set_gains_losses_and_sources_on_their_plates() {
    let tz = TzOffset::new(0);
    let tags = ["fade".to_owned()];
    let gain = trade(Side::Buy, 12, 600);
    let loss = trade(Side::Sell, -7, 640);
    let scratch = trade(Side::Buy, 0, 700);
    let (live, replay) = (Some(SessionSource::Live), Some(SessionSource::Replay));
    let broker = Some(SessionSource::Broker(TradeMode::Demo));
    let cases = [
        ("live gain", &gain, meta(live, &[]), (false, false), 320.0),
        (
            "broker loss selected",
            &loss,
            meta(broker, &tags),
            (true, false),
            320.0,
        ),
        (
            "replay scratch hovered",
            &scratch,
            meta(replay, &[]),
            (false, true),
            320.0,
        ),
        (
            "narrow loss",
            &loss,
            meta(None, &tags),
            (false, false),
            150.0,
        ),
    ];
    let mut got = Vec::new();
    for (name, theme) in themes() {
        for (case, trade, meta, state, available) in &cases {
            let exit = Exit {
                trade,
                live: None,
                meta: *meta,
            };
            let row = Item::new("WINZ26", vec![exit]).unwrap();
            let words = TradeWords::closed(&row, "WINZ26", tz, false);
            got.push(format!("{name} {case}"));
            got.extend(trade_scene(&theme, &words, *state, *available));
        }
    }
    check(
        "trade rows",
        &got,
        &[
            "light live gain",
            "h43",
            "rect 10,20 330,63 r3 #ffffffff",
            "edge clip 10,20 13,63",
            "rect 10,20 330,63 r3 #1b6e2eff",
            "spans 22,26 centred \"LONG 1\" Monospace11 #202020ff | \"  100 → 112\" Monospace11 #505050ff",
            "spans 281.9,26 bottom \"+12 \" Monospace11 #1b6e2eff | \"pts\" Monospace11 #202020ff",
            "spans 281.5,26 bottom \"+12 \" Monospace11 #1b6e2eff | \"pts\" Monospace11 #202020ff",
            "spans 22,43 centred \"Sim \" Monospace10 #505050ff | \"10:00:00\" Monospace10 #505050ff | \" · 01:35\" Monospace10 #505050ff",
            "spans 250,43 bottom \"— \" Monospace10 #505050ff | \"set \" Monospace10 #505050ff | \"pt \" Monospace10 #505050ff | \"value\" Monospace10 #505050ff",
            "light broker loss selected",
            "h43",
            "rect 10,20 330,63 r3 #d6e6fbff",
            "edge clip 10,20 13,63",
            "rect 10,20 330,63 r3 #b3261eff",
            "spans 22,26 centred \"SHORT 1\" Monospace11 #202020ff | \"  100 → 107\" Monospace11 #202020ff",
            "spans 287.4,26 bottom \"-7 \" Monospace11 #88181eff | \"pts\" Monospace11 #202020ff",
            "spans 287,26 bottom \"-7 \" Monospace11 #88181eff | \"pts\" Monospace11 #202020ff",
            "spans 22,43 centred \"10:40:00\" Monospace10 #202020ff | \" · 01:35\" Monospace10 #202020ff | \" · #fade\" Monospace10 #202020ff",
            "spans 250,43 bottom \"— \" Monospace10 #202020ff | \"set \" Monospace10 #202020ff | \"pt \" Monospace10 #202020ff | \"value\" Monospace10 #202020ff",
            "light replay scratch hovered",
            "h43",
            "rect 10,20 330,63 r3 #e2e2e2ff",
            "edge clip 10,20 13,63",
            "rect 10,20 330,63 r3 #9aa1abff",
            "spans 22,26 centred \"LONG 1\" Monospace11 #202020ff | \"  100 → 100\" Monospace11 #505050ff",
            "spans 292.9,26 bottom \"0 \" Monospace11 #202020ff | \"pts\" Monospace11 #202020ff",
            "spans 292.5,26 bottom \"0 \" Monospace11 #202020ff | \"pts\" Monospace11 #202020ff",
            "spans 22,43 centred \"> \" Monospace10 #7832aaff | \"11:40:00\" Monospace10 #505050ff | \" · 01:35\" Monospace10 #505050ff",
            "spans 250,43 bottom \"— \" Monospace10 #505050ff | \"set \" Monospace10 #505050ff | \"pt \" Monospace10 #505050ff | \"value\" Monospace10 #505050ff",
            "light narrow loss",
            "h44",
            "rect 10,20 160,64 r3 #ffffffff",
            "edge clip 10,20 13,64",
            "rect 10,20 160,64 r3 #b3261eff",
            "spans 22,26 centred \"SHORT 1\" Monospace11 #202020ff | \"  100 → 107\" Monospace11 #505050ff",
            "spans 22,43.5 centred \"? \" Monospace10 #505050ff | \"10:40:00\" Monospace10 #505050ff",
            "spans 117.4,43 bottom \"-7 \" Monospace11 #88181eff | \"pts\" Monospace11 #202020ff",
            "spans 117,43 bottom \"-7 \" Monospace11 #88181eff | \"pts\" Monospace11 #202020ff",
            "dark live gain",
            "h43",
            "rect 10,20 330,63 r3 #1e2330ff",
            "edge clip 10,20 13,63",
            "rect 10,20 330,63 r3 #26a69aff",
            "spans 22,26 centred \"LONG 1\" Monospace11 #d2dae2ff | \"  100 → 112\" Monospace11 #96a0afff",
            "spans 281.9,26 bottom \"+12 \" Monospace11 #88cec7ff | \"pts\" Monospace11 #d2dae2ff",
            "spans 281.5,26 bottom \"+12 \" Monospace11 #88cec7ff | \"pts\" Monospace11 #d2dae2ff",
            "spans 22,43 centred \"Sim \" Monospace10 #96a0afff | \"10:00:00\" Monospace10 #96a0afff | \" · 01:35\" Monospace10 #96a0afff",
            "spans 250,43 bottom \"— \" Monospace10 #96a0afff | \"set \" Monospace10 #96a0afff | \"pt \" Monospace10 #96a0afff | \"value\" Monospace10 #96a0afff",
            "dark broker loss selected",
            "h43",
            "rect 10,20 330,63 r3 #2b3f63ff",
            "edge clip 10,20 13,63",
            "rect 10,20 330,63 r3 #ef5350ff",
            "spans 22,26 centred \"SHORT 1\" Monospace11 #d2dae2ff | \"  100 → 107\" Monospace11 #d2dae2ff",
            "spans 287.4,26 bottom \"-7 \" Monospace11 #f6a09fff | \"pts\" Monospace11 #d2dae2ff",
            "spans 287,26 bottom \"-7 \" Monospace11 #f6a09fff | \"pts\" Monospace11 #d2dae2ff",
            "spans 22,43 centred \"10:40:00\" Monospace10 #d2dae2ff | \" · 01:35\" Monospace10 #d2dae2ff | \" · #fade\" Monospace10 #d2dae2ff",
            "spans 250,43 bottom \"— \" Monospace10 #d2dae2ff | \"set \" Monospace10 #d2dae2ff | \"pt \" Monospace10 #d2dae2ff | \"value\" Monospace10 #d2dae2ff",
            "dark replay scratch hovered",
            "h43",
            "rect 10,20 330,63 r3 #2e3648ff",
            "edge clip 10,20 13,63",
            "rect 10,20 330,63 r3 #26a69aff",
            "spans 22,26 centred \"LONG 1\" Monospace11 #d2dae2ff | \"  100 → 100\" Monospace11 #96a0afff",
            "spans 292.9,26 bottom \"0 \" Monospace11 #d2dae2ff | \"pts\" Monospace11 #d2dae2ff",
            "spans 292.5,26 bottom \"0 \" Monospace11 #d2dae2ff | \"pts\" Monospace11 #d2dae2ff",
            "spans 22,43 centred \"> \" Monospace10 #f0b90bff | \"11:40:00\" Monospace10 #96a0afff | \" · 01:35\" Monospace10 #96a0afff",
            "spans 250,43 bottom \"— \" Monospace10 #96a0afff | \"set \" Monospace10 #96a0afff | \"pt \" Monospace10 #96a0afff | \"value\" Monospace10 #96a0afff",
            "dark narrow loss",
            "h44",
            "rect 10,20 160,64 r3 #1e2330ff",
            "edge clip 10,20 13,64",
            "rect 10,20 160,64 r3 #ef5350ff",
            "spans 22,26 centred \"SHORT 1\" Monospace11 #d2dae2ff | \"  100 → 107\" Monospace11 #96a0afff",
            "spans 22,43.5 centred \"? \" Monospace10 #96a0afff | \"10:40:00\" Monospace10 #96a0afff",
            "spans 117.4,43 bottom \"-7 \" Monospace11 #f6a09fff | \"pts\" Monospace11 #d2dae2ff",
            "spans 117,43 bottom \"-7 \" Monospace11 #f6a09fff | \"pts\" Monospace11 #d2dae2ff",
        ],
    );
}

/// A view over a gain, a loss and a scratch, one a minute.
fn view() -> ReportView {
    let mut refs = history::TradeRefs::default();
    let trades = [
        trade(Side::Buy, 12, 1),
        trade(Side::Sell, -7, 2),
        trade(Side::Buy, 0, 3),
    ];
    let rows = trades.into_iter().map(|trade| HistoryRow {
        symbol: "WINZ26".to_owned(),
        source: Some(SessionSource::Live),
        trade_ref: refs.next(&trade),
        trade,
        session: None,
        tags: Vec::new(),
    });
    let history = LoadedHistory {
        rows: rows.collect(),
        files: 1,
        unreadable_files: 0,
        problem_rows: 0,
        sessions: Default::default(),
    };
    let all = SourceFilter::All;
    let tz = TzOffset::new(0);
    ReportView::cut(&history, ReportPeriod::All, all, &Default::default(), tz)
        .with_pnl(PnlReader::plain())
}

#[test]
fn the_headline_tiles_word_net_win_rate_and_profit_factor() {
    let view = view();
    let mut got = Vec::new();
    for (name, theme) in themes() {
        for tile in tiles(&view, &theme) {
            let ink = hex(&ink(&theme, tile.ink));
            let (label, value, subline) = (tile.label, tile.value, tile.subline);
            got.push(format!("{name} {label} {value:?} {ink} {subline:?}"));
        }
    }
    check(
        "tiles",
        &got,
        &[
            "light NET \"+5 pts/ct\" #1b6e2eff \"3 trades · — set pt value\"",
            "light WIN RATE \"33%\" #202020ff \"1 W · 1 L · 1 scratch\"",
            "light PROFIT FACTOR \"1.71\" #202020ff \"+12 / -7\"",
            "dark NET \"+5 pts/ct\" #26a69aff \"3 trades · — set pt value\"",
            "dark WIN RATE \"33%\" #d2dae2ff \"1 W · 1 L · 1 scratch\"",
            "dark PROFIT FACTOR \"1.71\" #d2dae2ff \"+12 / -7\"",
        ],
    );
}

#[test]
fn the_trade_list_lines_its_header_and_bands_its_rows() {
    let view = view();
    let mut got = Vec::new();
    for (name, theme) in themes() {
        let cells = |ordinal| view.trade_cells(ordinal);
        let widths = list_widths((0..view.rows.len()).map(cells), &theme, &HalfMeasure);
        got.push(format!("{name} widths {widths:?}"));
        let rows = [
            (None, false),
            (Some(0), false),
            (Some(1), false),
            (Some(2), true),
        ];
        for (ordinal, hovered) in rows {
            let held;
            let list = match ordinal {
                None => ListRow::Header,
                Some(ordinal) => {
                    held = cells(ordinal);
                    ListRow::Trade(ordinal, &held)
                }
            };
            let scene = list_row_scene(ROW, &list, hovered, &widths, &theme, &HalfMeasure);
            got.extend(describe(&scene));
        }
    }
    check(
        "trade list",
        &got,
        &[
            "light widths [38.0, 70.0, 58.0, 66.0, 56.0, 122.0, 52.0, 74.0, 196.0, 96.0, 58.0]",
            "spans 14,25 bottom \"#\" Monospace10 #202020ff",
            "spans 52,25 bottom \"DATE\" Monospace10 #202020ff",
            "spans 122,25 bottom \"TIME\" Monospace10 #202020ff",
            "spans 180,25 bottom \"SYMBOL\" Monospace10 #202020ff",
            "spans 246,25 bottom \"SIDE\" Monospace10 #202020ff",
            "spans 302,25 bottom \"ENTRY \" Monospace10 #202020ff | \"→ \" Monospace10 #202020ff | \"EXIT\" Monospace10 #202020ff",
            "spans 424,25 bottom \"HELD\" Monospace10 #202020ff",
            "spans 476,25 bottom \"EXIT\" Monospace10 #202020ff",
            "spans 550,25 bottom \"P&L\" Monospace10 #202020ff",
            "spans 746,25 bottom \"EQUITY\" Monospace10 #202020ff",
            "spans 842,25 bottom \"SOURCE\" Monospace10 #202020ff",
            "segment 10,44 330,44 w1 #7c7c7cff",
            "spans 14,25 bottom \"1\" Monospace10 #202020ff",
            "spans 52,25 bottom \"2026-11-09\" Monospace10 #202020ff",
            "spans 122,25 bottom \"00:01:00\" Monospace10 #202020ff",
            "spans 180,25 bottom \"WINZ26\" Monospace10 #202020ff",
            "spans 246,25 bottom \"LONG \" Monospace10 #202020ff | \"1\" Monospace10 #202020ff",
            "spans 302,25 bottom \"100 \" Monospace10 #202020ff | \"→ \" Monospace10 #202020ff | \"112\" Monospace10 #202020ff",
            "spans 424,25 bottom \"01:35\" Monospace10 #202020ff",
            "spans 476,25 bottom \"manual\" Monospace10 #202020ff",
            "spans 550.4,16.5 bottom \"+12 \" Monospace11 #1b6e2eff | \"pts \" Monospace11 #202020ff | \"× \" Monospace11 #202020ff | \"1\" Monospace11 #202020ff",
            "spans 550,16.5 bottom \"+12 \" Monospace11 #1b6e2eff | \"pts \" Monospace11 #202020ff | \"× \" Monospace11 #202020ff | \"1\" Monospace11 #202020ff",
            "spans 550,33.5 bottom \"— \" Monospace10 #505050ff | \"set \" Monospace10 #505050ff | \"pt \" Monospace10 #505050ff | \"value\" Monospace10 #505050ff",
            "spans 746,25 bottom \"+12 \" Monospace10 #1b6e2eff | \"pts/ct\" Monospace10 #202020ff",
            "spans 842,25 bottom \"Sim \" Monospace10 #202020ff | \"live\" Monospace10 #202020ff",
            "rect 10,20 330,44 r0 #f7f7f7ff",
            "spans 14,25 bottom \"2\" Monospace10 #202020ff",
            "spans 52,25 bottom \"2026-11-09\" Monospace10 #202020ff",
            "spans 122,25 bottom \"00:02:00\" Monospace10 #202020ff",
            "spans 180,25 bottom \"WINZ26\" Monospace10 #202020ff",
            "spans 246,25 bottom \"SHORT \" Monospace10 #202020ff | \"1\" Monospace10 #202020ff",
            "spans 302,25 bottom \"100 \" Monospace10 #202020ff | \"→ \" Monospace10 #202020ff | \"107\" Monospace10 #202020ff",
            "spans 424,25 bottom \"01:35\" Monospace10 #202020ff",
            "spans 476,25 bottom \"manual\" Monospace10 #202020ff",
            "spans 550.4,16.5 bottom \"-7 \" Monospace11 #88181eff | \"pts \" Monospace11 #202020ff | \"× \" Monospace11 #202020ff | \"1\" Monospace11 #202020ff",
            "spans 550,16.5 bottom \"-7 \" Monospace11 #88181eff | \"pts \" Monospace11 #202020ff | \"× \" Monospace11 #202020ff | \"1\" Monospace11 #202020ff",
            "spans 550,33.5 bottom \"— \" Monospace10 #505050ff | \"set \" Monospace10 #505050ff | \"pt \" Monospace10 #505050ff | \"value\" Monospace10 #505050ff",
            "spans 746,25 bottom \"+5 \" Monospace10 #1b6e2eff | \"pts/ct\" Monospace10 #202020ff",
            "spans 842,25 bottom \"Sim \" Monospace10 #202020ff | \"live\" Monospace10 #202020ff",
            "rect 10,20 330,44 r0 #e2e2e2ff",
            "spans 14,25 bottom \"3\" Monospace10 #202020ff",
            "spans 52,25 bottom \"2026-11-09\" Monospace10 #202020ff",
            "spans 122,25 bottom \"00:03:00\" Monospace10 #202020ff",
            "spans 180,25 bottom \"WINZ26\" Monospace10 #202020ff",
            "spans 246,25 bottom \"LONG \" Monospace10 #202020ff | \"1\" Monospace10 #202020ff",
            "spans 302,25 bottom \"100 \" Monospace10 #202020ff | \"→ \" Monospace10 #202020ff | \"100\" Monospace10 #202020ff",
            "spans 424,25 bottom \"01:35\" Monospace10 #202020ff",
            "spans 476,25 bottom \"manual\" Monospace10 #202020ff",
            "spans 550.4,16.5 bottom \"0 \" Monospace11 #202020ff | \"pts \" Monospace11 #202020ff | \"× \" Monospace11 #202020ff | \"1\" Monospace11 #202020ff",
            "spans 550,16.5 bottom \"0 \" Monospace11 #202020ff | \"pts \" Monospace11 #202020ff | \"× \" Monospace11 #202020ff | \"1\" Monospace11 #202020ff",
            "spans 550,33.5 bottom \"— \" Monospace10 #505050ff | \"set \" Monospace10 #505050ff | \"pt \" Monospace10 #505050ff | \"value\" Monospace10 #505050ff",
            "spans 746,25 bottom \"+5 \" Monospace10 #1b6e2eff | \"pts/ct\" Monospace10 #202020ff",
            "spans 842,25 bottom \"Sim \" Monospace10 #202020ff | \"live\" Monospace10 #202020ff",
            "dark widths [38.0, 70.0, 58.0, 66.0, 56.0, 122.0, 52.0, 74.0, 196.0, 96.0, 58.0]",
            "spans 14,25 bottom \"#\" Monospace10 #6e7887ff",
            "spans 52,25 bottom \"DATE\" Monospace10 #6e7887ff",
            "spans 122,25 bottom \"TIME\" Monospace10 #6e7887ff",
            "spans 180,25 bottom \"SYMBOL\" Monospace10 #6e7887ff",
            "spans 246,25 bottom \"SIDE\" Monospace10 #6e7887ff",
            "spans 302,25 bottom \"ENTRY \" Monospace10 #6e7887ff | \"→ \" Monospace10 #6e7887ff | \"EXIT\" Monospace10 #6e7887ff",
            "spans 424,25 bottom \"HELD\" Monospace10 #6e7887ff",
            "spans 476,25 bottom \"EXIT\" Monospace10 #6e7887ff",
            "spans 550,25 bottom \"P&L\" Monospace10 #6e7887ff",
            "spans 746,25 bottom \"EQUITY\" Monospace10 #6e7887ff",
            "spans 842,25 bottom \"SOURCE\" Monospace10 #6e7887ff",
            "segment 10,44 330,44 w1 #2e3648ff",
            "spans 14,25 bottom \"1\" Monospace10 #6e7887ff",
            "spans 52,25 bottom \"2026-11-09\" Monospace10 #d2dae2ff",
            "spans 122,25 bottom \"00:01:00\" Monospace10 #96a0afff",
            "spans 180,25 bottom \"WINZ26\" Monospace10 #d2dae2ff",
            "spans 246,25 bottom \"LONG \" Monospace10 #26a69aff | \"1\" Monospace10 #26a69aff",
            "spans 302,25 bottom \"100 \" Monospace10 #96a0afff | \"→ \" Monospace10 #96a0afff | \"112\" Monospace10 #96a0afff",
            "spans 424,25 bottom \"01:35\" Monospace10 #96a0afff",
            "spans 476,25 bottom \"manual\" Monospace10 #96a0afff",
            "spans 550.4,16.5 bottom \"+12 \" Monospace11 #26a69aff | \"pts \" Monospace11 #26a69aff | \"× \" Monospace11 #26a69aff | \"1\" Monospace11 #26a69aff",
            "spans 550,16.5 bottom \"+12 \" Monospace11 #26a69aff | \"pts \" Monospace11 #26a69aff | \"× \" Monospace11 #26a69aff | \"1\" Monospace11 #26a69aff",
            "spans 550,33.5 bottom \"— \" Monospace10 #96a0afff | \"set \" Monospace10 #96a0afff | \"pt \" Monospace10 #96a0afff | \"value\" Monospace10 #96a0afff",
            "spans 746,25 bottom \"+12 \" Monospace10 #26a69aff | \"pts/ct\" Monospace10 #26a69aff",
            "spans 842,25 bottom \"Sim \" Monospace10 #6e7887ff | \"live\" Monospace10 #6e7887ff",
            "rect 10,20 330,44 r0 #10141dff",
            "spans 14,25 bottom \"2\" Monospace10 #6e7887ff",
            "spans 52,25 bottom \"2026-11-09\" Monospace10 #d2dae2ff",
            "spans 122,25 bottom \"00:02:00\" Monospace10 #96a0afff",
            "spans 180,25 bottom \"WINZ26\" Monospace10 #d2dae2ff",
            "spans 246,25 bottom \"SHORT \" Monospace10 #ef5350ff | \"1\" Monospace10 #ef5350ff",
            "spans 302,25 bottom \"100 \" Monospace10 #96a0afff | \"→ \" Monospace10 #96a0afff | \"107\" Monospace10 #96a0afff",
            "spans 424,25 bottom \"01:35\" Monospace10 #96a0afff",
            "spans 476,25 bottom \"manual\" Monospace10 #96a0afff",
            "spans 550.4,16.5 bottom \"-7 \" Monospace11 #ef5350ff | \"pts \" Monospace11 #ef5350ff | \"× \" Monospace11 #ef5350ff | \"1\" Monospace11 #ef5350ff",
            "spans 550,16.5 bottom \"-7 \" Monospace11 #ef5350ff | \"pts \" Monospace11 #ef5350ff | \"× \" Monospace11 #ef5350ff | \"1\" Monospace11 #ef5350ff",
            "spans 550,33.5 bottom \"— \" Monospace10 #96a0afff | \"set \" Monospace10 #96a0afff | \"pt \" Monospace10 #96a0afff | \"value\" Monospace10 #96a0afff",
            "spans 746,25 bottom \"+5 \" Monospace10 #26a69aff | \"pts/ct\" Monospace10 #26a69aff",
            "spans 842,25 bottom \"Sim \" Monospace10 #6e7887ff | \"live\" Monospace10 #6e7887ff",
            "rect 10,20 330,44 r0 #2e3648ff",
            "spans 14,25 bottom \"3\" Monospace10 #6e7887ff",
            "spans 52,25 bottom \"2026-11-09\" Monospace10 #d2dae2ff",
            "spans 122,25 bottom \"00:03:00\" Monospace10 #96a0afff",
            "spans 180,25 bottom \"WINZ26\" Monospace10 #d2dae2ff",
            "spans 246,25 bottom \"LONG \" Monospace10 #26a69aff | \"1\" Monospace10 #26a69aff",
            "spans 302,25 bottom \"100 \" Monospace10 #96a0afff | \"→ \" Monospace10 #96a0afff | \"100\" Monospace10 #96a0afff",
            "spans 424,25 bottom \"01:35\" Monospace10 #96a0afff",
            "spans 476,25 bottom \"manual\" Monospace10 #96a0afff",
            "spans 550.4,16.5 bottom \"0 \" Monospace11 #96a0afff | \"pts \" Monospace11 #96a0afff | \"× \" Monospace11 #96a0afff | \"1\" Monospace11 #96a0afff",
            "spans 550,16.5 bottom \"0 \" Monospace11 #96a0afff | \"pts \" Monospace11 #96a0afff | \"× \" Monospace11 #96a0afff | \"1\" Monospace11 #96a0afff",
            "spans 550,33.5 bottom \"— \" Monospace10 #96a0afff | \"set \" Monospace10 #96a0afff | \"pt \" Monospace10 #96a0afff | \"value\" Monospace10 #96a0afff",
            "spans 746,25 bottom \"+5 \" Monospace10 #26a69aff | \"pts/ct\" Monospace10 #26a69aff",
            "spans 842,25 bottom \"Sim \" Monospace10 #6e7887ff | \"live\" Monospace10 #6e7887ff",
        ],
    );
}
