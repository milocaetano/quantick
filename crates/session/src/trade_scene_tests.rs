use quantick_appearance::scene::{ScenePrim, TextMeasure, texts};
use quantick_appearance::{FontRole, PremultipliedRgba, ResolvedTheme};
use quantick_chart::flow_geometry::FlowRect;
use quantick_chart::geometry::PriceScale;
use quantick_engine::{Side, civil::TzOffset};
use quantick_trading::{ClosedTrade, ExitReason};
use rust_decimal::Decimal;

use crate::trade_scene::{ShownTrade, TradeAxes, TradeFrame, shown_trades, trade_scene};
use quantick_chart_interaction::trade_display::{TradeDisplay, TradeScope};
use quantick_paper::format::Prices;
use quantick_paper::report::chart_trades::ChartPick;
use quantick_paper::report::sessions::{SessionKey, TradeRef};
use quantick_paper::report::{HistoryRow, SessionSource};
use quantick_trading::TradeMode;

fn trade(open_s: i64, close_s: i64, pnl: i64) -> ClosedTrade {
    ClosedTrade {
        exit_reason: ExitReason::TakeProfit,
        entry_agg_id: Some(1),
        exit_agg_id: Some(2),
        mae_points: Some(Decimal::ZERO),
        mfe_points: Some(Decimal::from(pnl.max(0))),
        ..ClosedTrade::new(
            Side::Buy,
            Decimal::ONE,
            Decimal::from(100),
            Decimal::from(100 + pnl),
            open_s * 1000,
            close_s * 1000,
        )
    }
}

/// Every run is 6 points per character and 12 high.
struct Fixed;

impl TextMeasure for Fixed {
    fn measure(&self, text: &str, _: FontRole, _: f32) -> [f32; 2] {
        [text.chars().count() as f32 * 6.0, 12.0]
    }
}

/// What one pass put on screen.
struct Painted {
    prims: Vec<ScenePrim>,
    texts: Vec<String>,
    /// The filled marks — the entry triangles and exit diamonds — as their
    /// vertices, in paint order.
    polygons: Vec<Vec<[f32; 2]>>,
}

/// Run one pass, the pane's time→slot mapping covering the whole tape.
fn painted(trades: &[ClosedTrade], pointer: Option<[f32; 2]>) -> Painted {
    painted_over(trades, pointer, |ms| usize::try_from(ms / 1000).ok())
}

/// Run one pass with `slot_at_time` standing in for the pane's own lookup —
/// `None` is how a pane says its bars do not reach that instant, which is the
/// whole subject of the tests below.
fn painted_over(
    trades: &[ClosedTrade],
    pointer: Option<[f32; 2]>,
    slot_at_time: impl Fn(i64) -> Option<usize>,
) -> Painted {
    let shown: Vec<_> = trades
        .iter()
        .map(|trade| ShownTrade {
            trade,
            journaled: false,
        })
        .collect();
    painted_shown(&shown, pointer, slot_at_time)
}

/// [`painted_over`] for trades already through [`shown_trades`].
fn painted_shown(
    trades: &[ShownTrade<'_>],
    pointer: Option<[f32; 2]>,
    slot_at_time: impl Fn(i64) -> Option<usize>,
) -> Painted {
    painted_priced(trades, pointer, slot_at_time, Prices::default())
}

/// [`painted_shown`] on a market whose axis writes `prices`.
fn painted_priced(
    trades: &[ShownTrade<'_>],
    pointer: Option<[f32; 2]>,
    slot_at_time: impl Fn(i64) -> Option<usize>,
    prices: Prices,
) -> Painted {
    let theme = ResolvedTheme::default();
    let scale = PriceScale::from_range(80.0, 120.0, 0.0, 400.0);
    let frame = TradeFrame {
        chart: FlowRect {
            left: 0.0,
            top: 0.0,
            right: 800.0,
            bottom: 400.0,
        },
        scale: &scale,
        background: PremultipliedRgba::from_rgb(0, 0, 0),
        pointer,
        tz: TzOffset::default(),
        pnl: quantick_paper::pnl::PnlReader::plain().of("WINV26"),
        prices,
        theme: &theme,
    };
    let x_at_slot = |slot: usize| ((slot % 100) as f32) * 4.0;
    let axes = TradeAxes {
        slot_at_time: &slot_at_time,
        x_at_slot: &x_at_slot,
    };
    let layer = trade_scene(&frame, trades, None, &axes, &Fixed);
    let texts = texts(&layer.prims).map(str::to_owned).collect();
    let polygons = layer
        .prims
        .iter()
        .filter_map(|prim| match prim {
            ScenePrim::OutlinedPolygon(points, ..) => Some(points.clone()),
            _ => None,
        })
        .collect();
    Painted {
        prims: layer.prims,
        texts,
        polygons,
    }
}

/// A mapping that answers only for the window `[from, to]` seconds — a
/// pane whose bars start and end there, in the tests' own units.
fn tape(from: i64, to: i64) -> impl Fn(i64) -> Option<usize> {
    move |ms: i64| {
        (from * 1_000..=to * 1_000)
            .contains(&ms)
            .then(|| usize::try_from(ms / 1_000).ok())
            .flatten()
    }
}

#[test]
fn a_round_trip_paints_marks_and_nothing_paints_empty() {
    let empty = painted(&[], None);
    let one = painted(&[trade(10, 20, 5)], None);
    assert!(
        one.prims.len() > empty.prims.len(),
        "a closed trade adds its marks: {} vs {}",
        one.prims.len(),
        empty.prims.len()
    );
    assert!(
        one.texts.is_empty(),
        "no cap note under the limit: {:?}",
        one.texts
    );
}

#[test]
fn the_cap_discloses_what_it_withheld() {
    let trades: Vec<ClosedTrade> = (0..260).map(|index| trade(index, index + 1, 1)).collect();
    let out = painted(&trades, None);
    assert!(
        out.texts
            .iter()
            .any(|text| text == "trade paint: 200 of 260 shown"),
        "withheld marks are counted out loud: {:?}",
        out.texts
    );
}

#[test]
fn a_hovered_mark_speaks_the_ledgers_words() {
    // Entry: slot 10 → x 40; price 100 → y 200 on this scale.
    let out = painted(&[trade(10, 20, 5)], Some([41.0, 202.0]));
    let tooltip = out.texts.join(" ");
    assert!(
        tooltip.contains("LONG 1 · 100 → 105 · +5 pts"),
        "the tooltip heads with the ledger row's words: {:?}",
        out.texts
    );
    assert!(
        tooltip.contains("take profit"),
        "and tells the exit reason: {:?}",
        out.texts
    );
}

/// The tooltip writes its prices in the axis's decimals, so two close fills
/// stay two prices, and a whole-point market reads without decimals.
#[test]
fn a_hovered_mark_writes_its_prices_in_the_axis_decimals() {
    for (decimals, entry, exit, route) in [
        (
            8,
            "100.00123456",
            "100.0012432",
            "100.00123456 → 100.00124320",
        ),
        (0, "100", "105", "100 → 105"),
        (0, "100.125", "105", "100.12 → 105"),
    ] {
        let closed = ClosedTrade {
            entry_price: entry.parse().unwrap(),
            exit_price: exit.parse().unwrap(),
            ..trade(10, 20, 5)
        };
        let shown = [ShownTrade {
            trade: &closed,
            journaled: false,
        }];
        let slot_at_time = |ms: i64| usize::try_from(ms / 1000).ok();
        let out = painted_priced(
            &shown,
            Some([41.0, 202.0]),
            slot_at_time,
            Prices { decimals },
        );
        let tooltip = out.texts.join(" ");
        assert!(tooltip.contains(&format!("· {route} ·")), "{tooltip}");
    }
}

/// The covered trade's geometry, pinned: the rule below removes marks
/// the tape cannot prove, and this is the half that must not move.
#[test]
fn a_covered_round_trip_lands_on_its_own_bars() {
    // Entry slot 15 → x 60, price 100 → y 200, apex one gap under it
    // because a long points down. Exit slot 25 → x 100, price 105 → y
    // 150, diamond centred there.
    let out = painted_over(&[trade(15, 25, 5)], None, tape(10, 30));
    assert_eq!(out.polygons.len(), 2, "one triangle and one diamond");
    let [apex_x, apex_y] = out.polygons[0][0];
    assert!(
        (apex_x - 60.0).abs() < 0.01 && (apex_y - 203.0).abs() < 0.01,
        "the entry apex sits on the bar holding the fill: {apex_x} {apex_y}"
    );
    let [top_x, top_y] = out.polygons[1][0];
    assert!(
        (top_x - 100.0).abs() < 0.01 && (top_y - 145.5).abs() < 0.01,
        "and the exit diamond on its own: {top_x} {top_y}"
    );
}

/// The rule itself: a fill the bars on screen do not reach paints no
/// mark — not a triangle, not a diamond, not half a round trip — and
/// says so instead of leaving an empty chart to explain itself.
#[test]
fn a_trade_the_tape_does_not_cover_paints_nothing() {
    for (name, round_trip) in [
        ("older than the oldest bar", trade(2, 5, 5)),
        ("newer than the newest print", trade(40, 50, 5)),
        ("entry off the tape, exit on it", trade(5, 20, 5)),
        ("entry on the tape, exit past it", trade(20, 40, 5)),
    ] {
        let out = painted_over(&[round_trip], None, tape(10, 30));
        assert!(out.polygons.is_empty(), "{name}: a mark was painted");
        assert_eq!(
            out.texts,
            vec!["trade paint: 1 off the bars on screen".to_owned()],
            "{name}: the chart did not say what it left off"
        );
    }
}

/// One end covered is not half a trade — a connector to a bar the fill
/// has nothing to do with is the lie the rule exists to refuse — and an
/// unpainted mark answers no pointer.
#[test]
fn an_off_tape_trade_cannot_be_hovered_either() {
    // The pixel the entry mark would have occupied had it been clamped
    // onto the tape's first bar (slot 10 → x 40, price 100 → y 200).
    let out = painted_over(&[trade(2, 5, 5)], Some([41.0, 202.0]), tape(10, 30));
    let text = out.texts.join(" ");
    assert!(
        !text.contains("LONG"),
        "an unpainted mark still answered the pointer: {:?}",
        out.texts
    );
}

/// The cap counts paint, not ledger rows: trades the tape does not
/// cover were never candidates, so they are reported as what they are
/// rather than as "withheld".
#[test]
fn the_cap_counts_only_what_the_tape_covers() {
    let trades: Vec<ClosedTrade> = (0..260).map(|index| trade(index, index + 1, 1)).collect();
    // The rebuilt tape holds the last hundred round trips; the other
    // hundred and sixty are off it.
    let out = painted_over(&trades, None, tape(160, 400));
    assert_eq!(
        out.texts,
        vec!["trade paint: 160 off the bars on screen".to_owned()],
        "a hundred marks fit under the cap of 200, and the rest are named"
    );
    assert_eq!(
        out.polygons.len(),
        200,
        "two marks each for the hundred the tape proves"
    );
}

/// Both counts at once: the cap bit *and* the tape fell short.
#[test]
fn the_notice_carries_the_cap_and_the_tape_together() {
    let trades: Vec<ClosedTrade> = (0..500).map(|index| trade(index, index + 1, 1)).collect();
    let out = painted_over(&trades, None, tape(100, 500));
    assert_eq!(
        out.texts,
        vec!["trade paint: 200 of 400 shown · 100 off the bars on screen".to_owned()],
        "the corner reports both reasons a round trip is not on screen"
    );
}

/// A fill the pane cannot place (its x is not a number) is not visible, so it
/// paints nothing, as before the marks left the window.
#[test]
fn a_trade_with_no_x_paints_nothing() {
    let theme = ResolvedTheme::default();
    let scale = PriceScale::from_range(80.0, 120.0, 0.0, 400.0);
    let frame = TradeFrame {
        chart: FlowRect {
            left: 0.0,
            top: 0.0,
            right: 800.0,
            bottom: 400.0,
        },
        scale: &scale,
        background: PremultipliedRgba::from_rgb(0, 0, 0),
        pointer: None,
        tz: TzOffset::default(),
        pnl: quantick_paper::pnl::PnlReader::plain().of("WINV26"),
        prices: Prices::default(),
        theme: &theme,
    };
    let slot_at_time = |ms: i64| usize::try_from(ms / 1000).ok();
    let x_at_slot = |_: usize| f32::NAN;
    let axes = TradeAxes {
        slot_at_time: &slot_at_time,
        x_at_slot: &x_at_slot,
    };
    let shown = [ShownTrade {
        trade: &trade(10, 20, 5),
        journaled: false,
    }];
    let layer = trade_scene(&frame, &shown, None, &axes, &Fixed);
    assert!(layer.prims.is_empty(), "NaN x painted {:?}", layer.prims);
}

/// A journaled row of `source`, closing at `close_s`, in session file `file`.
fn journaled(file: &str, source: Option<SessionSource>, close_s: i64) -> HistoryRow {
    let trade = trade(close_s - 5, close_s, 5);
    HistoryRow {
        symbol: "WINV26".into(),
        source,
        session: SessionKey::parse(&format!("WINV26/{file}.csv")),
        trade_ref: TradeRef {
            opened_ms: trade.opened_ms,
            closed_ms: trade.closed_ms,
            nth: 0,
        },
        tags: Vec::new(),
        trade,
    }
}

/// Journaled live, replay, broker and pre-source rows, then this session's
/// live and replay closes, as the closing seconds each paints.
fn shown_closes(display: TradeDisplay, pick: Option<ChartPick<'_>>) -> (Vec<i64>, Option<usize>) {
    let rows = [
        journaled("a", Some(SessionSource::Live), 10),
        journaled("b", Some(SessionSource::Replay), 20),
        journaled("c", Some(SessionSource::Broker(TradeMode::Unknown)), 30),
        journaled("d", None, 40),
    ];
    let session = [trade(45, 50, 1), trade(55, 60, -1)];
    let sources = [SessionSource::Live, SessionSource::Replay];
    let (shown, selected) = shown_trades(display, (&session, &sources), (&rows, &[]), pick);
    (
        shown
            .iter()
            .map(|shown| shown.trade.closed_ms / 1000)
            .collect(),
        selected,
    )
}

#[test]
fn the_display_picks_trades_by_scope_and_source() {
    let all = TradeDisplay::default();
    let scoped = |scope| {
        let mut display = all;
        display.set_scope(scope);
        display
    };
    let cases: [(&str, TradeDisplay, &[i64]); 5] = [
        (
            "All, live and replay: the pre-source file reads live",
            all,
            &[10, 20, 40, 50, 60],
        ),
        ("This session only", scoped(TradeScope::Session), &[50, 60]),
        ("None", scoped(TradeScope::None), &[]),
        (
            "replay alone",
            TradeDisplay { live: false, ..all },
            &[20, 60],
        ),
        (
            "broker alone",
            TradeDisplay {
                live: false,
                replay: false,
                broker: true,
                ..all
            },
            &[30],
        ),
    ];
    for (name, display, expected) in cases {
        assert_eq!(
            shown_closes(display, None),
            (expected.to_vec(), None),
            "{name}"
        );
    }
}

/// A picked row paints however hidden, and nothing of it stays once the pick
/// is let go.
#[test]
fn a_picked_row_paints_while_the_display_hides_it() {
    let none = TradeDisplay {
        shown: false,
        ..TradeDisplay::default()
    };
    let key = SessionKey::parse("WINV26/c.csv").unwrap();
    let at = TradeRef {
        opened_ms: 25_000,
        closed_ms: 30_000,
        nth: 0,
    };
    let journaled = ChartPick::Journaled(&key, at);
    assert_eq!(
        shown_closes(none, Some(journaled)),
        (vec![30], Some(0)),
        "journaled, scope None"
    );
    assert_eq!(
        shown_closes(none, None),
        (vec![], None),
        "deselected, it goes"
    );
    let session_only = TradeDisplay {
        journaled: false,
        live: false,
        ..TradeDisplay::default()
    };
    assert_eq!(
        shown_closes(session_only, Some(ChartPick::Session(0))),
        (vec![50, 60], Some(0)),
        "a session pick names its own close, not a place in what is shown"
    );
}

/// A broker trade closed in this session is read back from the file the
/// session still writes, and paints as this session's: filled, kept under the
/// scope "This session", and picked by its journal row.
#[test]
fn a_session_broker_trade_paints_as_this_sessions() {
    let broker = Some(SessionSource::Broker(TradeMode::Unknown));
    let session_broker = [journaled("now", broker, 70)];
    let display = TradeDisplay {
        broker: true,
        ..TradeDisplay::default()
    };
    let mut session_only = display;
    session_only.set_scope(TradeScope::Session);
    let key = SessionKey::parse("WINV26/now.csv").unwrap();
    let at = session_broker[0].trade_ref;
    let pick = Some(ChartPick::Journaled(&key, at));
    let (shown, selected) = shown_trades(session_only, (&[], &[]), (&[], &session_broker), pick);
    assert_eq!(shown.len(), 1, "the session scope keeps it");
    assert!(!shown[0].journaled, "filled, as this session's");
    assert_eq!(selected, Some(0), "its ledger row picks it");
}

/// This session's marks are filled; a journaled trade's are hollow, the
/// canvas inside its outline.
#[test]
fn journaled_marks_are_hollow_and_session_marks_filled() {
    let fills = |journaled| {
        let trade = trade(10, 20, 5);
        let out = painted_shown(
            &[ShownTrade {
                trade: &trade,
                journaled,
            }],
            None,
            |ms| usize::try_from(ms / 1000).ok(),
        );
        out.prims
            .into_iter()
            .filter_map(|prim| match prim {
                ScenePrim::OutlinedPolygon(_, fill, _) => Some(fill),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let canvas = PremultipliedRgba::from_rgb(0, 0, 0).into();
    assert!(fills(true).iter().all(|fill| *fill == canvas), "hollow");
    assert!(fills(false).iter().all(|fill| *fill != canvas), "filled");
}

/// A click within the tooltip's reach of either picked mark keeps the pick;
/// farther off, or with no marks standing, it lands off it.
#[test]
fn a_click_lands_off_the_pick_beyond_the_tooltip_reach() {
    let marks = Some([[10.0, 10.0], [50.0, 10.0]]);
    let cases = [
        ("on the entry", marks, [12.0, 12.0], false),
        ("on the exit, at the reach", marks, [58.0, 10.0], false),
        ("between them", marks, [30.0, 10.0], true),
        ("no marks", None, [10.0, 10.0], true),
    ];
    for (row, marks, pointer, off) in cases {
        assert_eq!(crate::trade_scene::off_pick(marks, pointer), off, "{row}");
    }
}

/// Bars 100 s wide: two fills in the same hundred seconds share a bar.
fn wide_bars(ms: i64) -> Option<usize> {
    usize::try_from(ms / 100_000).ok()
}

/// A round trip inside one bar paints one small dot at its entry and nothing
/// else; on bars narrow enough to tell the fills apart it is drawn whole.
#[test]
fn a_trade_inside_one_bar_is_only_a_dot() {
    let closed = [trade(110, 150, 5)];
    let dot = painted_over(&closed, None, wide_bars);
    assert!(
        matches!(dot.prims[..], [ScenePrim::OutlinedCircle(at, radius, ..)]
            if at == [4.0, 200.0] && radius <= 2.0),
        "{:?}",
        dot.prims
    );
    assert_eq!(painted(&closed, None).polygons.len(), 2, "whole again");
}

#[test]
fn a_hovered_dot_tells_the_whole_round_trip_and_lets_go() {
    let closed = [trade(110, 150, 5)];
    let over = painted_over(&closed, Some([10.0, 205.0]), wide_bars);
    assert_eq!(
        over.texts,
        [
            "LONG 1 · 100 → 105 · +5 pts × 1 · — set pt value",
            "21:01:50 → 21:02:30 · take profit",
        ]
    );
    let away = painted_over(&closed, Some([30.0, 200.0]), wide_bars);
    assert!(away.texts.is_empty(), "{:?}", away.texts);
}

/// Dots a pointer cannot tell apart are listed together; past the limit the
/// rest are counted out loud.
#[test]
fn dots_under_one_pointer_are_all_listed() {
    for (count, heads, more) in [(10, 10, None), (15, 12, Some("+3 more"))] {
        let closed: Vec<_> = (0..count).map(|at| trade(100 + at, 150, 1)).collect();
        let out = painted_over(&closed, Some([4.0, 200.0]), wide_bars);
        let listed = out.texts.iter().filter(|text| text.starts_with("LONG"));
        assert_eq!(listed.count(), heads, "{count}: {:?}", out.texts);
        assert_eq!(
            out.texts.iter().find(|text| text.ends_with("more")),
            more.map(str::to_owned).as_ref(),
            "{count}"
        );
    }
}
