//! `draw.*` end to end on the real engine: the calls a script makes, the
//! drawing list the host keeps, the refusals it counts and the preview's
//! own set.

use quantick_engine::{Bar, Side, Trade};
use quantick_indicators::javascript::{BATCH_BARS, JsIndicator};
use quantick_indicators::{
    Ctx, Indicator, IndicatorBar, MAX_DRAW_CALLS_PER_BAR, MAX_DRAWINGS_PER_KIND, ObjectSnapshot,
    PlotId, Shape, golden,
};
use rust_decimal::Decimal;

/// One bar per minute, each a single print, rising by one.
fn bars(count: i64) -> Vec<IndicatorBar> {
    (0..count)
        .map(|n| {
            let trade = Trade {
                agg_id: n as u64,
                timestamp_ms: n * 60_000,
                price: Decimal::from(100 + n),
                quantity: Decimal::ONE,
                side: if n % 2 == 0 { Side::Buy } else { Side::Sell },
            };
            IndicatorBar::from(&Bar::opened_by(&trade))
        })
        .collect()
}

fn load(source: &str) -> JsIndicator {
    JsIndicator::load(crate::scripts::script_runtime(), source).expect("the script loads")
}

/// Every bar in one batch of calls, as the host replays history.
fn run_batched(indicator: &mut JsIndicator, bars: &[IndicatorBar]) {
    let cvd: Vec<f64> = (bars.iter())
        .scan(0.0, |sum, bar| {
            *sum += bar.delta();
            Some(*sum)
        })
        .collect();
    indicator
        .on_close_many(bars, 0, &cvd)
        .expect("the script runs");
}

fn snapshot(indicator: &JsIndicator) -> ObjectSnapshot {
    indicator
        .objects()
        .expect("a script keeps drawings")
        .snapshot()
}

fn column(indicator: &JsIndicator, plot: usize) -> Vec<f64> {
    let plots = indicator.plots();
    (0..plots.len())
        .map(|row| plots.value(PlotId::new(plot), row))
        .collect()
}

/// A level line from three bars back, a box over the last two bars, a text
/// on every tenth bar, a circle at each new high moved along, and the oldest
/// text removed past three.
const SCRIPT: &str = r##"indicator("drawings probe", { overlay: true });
if (!Number.isNaN(low[3])) {
  draw.line("level", { from: { barsAgo: 3, price: low[3] }, to: { barsAgo: 0, price: low[3] },
    color: "#FF0000", dashed: true });
}
if (!Number.isNaN(high[1])) {
  draw.box("range", { from: { barsAgo: 1, price: high[1] }, to: { time: time[0], price: low[0] } });
}
state.texts = state.texts ?? [];
if (time[0] % 600000 === 0) {
  const key = "t" + time[0];
  draw.text(key, { area: "both", at: { time: time[0] + 1, price: high[0] }, text: "bar " + close[0],
    size: "large", anchor: "below" });
  state.texts.push(key);
  if (state.texts.length > 3) draw.remove(state.texts.shift());
}
draw.circle("high", { at: { barsAgo: 0, price: high[0] }, radius: 5, filled: false });
plot(draw.status.kept, "kept");
"##;

#[test]
fn the_same_calls_give_the_same_drawing_list_however_the_bars_are_run() {
    let bars = bars(150);
    let mut batched = load(SCRIPT);
    run_batched(&mut batched, &bars);
    let mut one_by_one = load(SCRIPT);
    golden::run_indicator(&mut one_by_one, &bars).expect("the script runs");
    let list = snapshot(&batched);
    assert_eq!(list, snapshot(&one_by_one));
    assert_eq!(column(&batched, 0), column(&one_by_one, 0));
    let drawings: Vec<_> = list.drawings().collect();
    let keys: Vec<&str> = drawings.iter().map(|d| d.key.as_str()).collect();
    // Bars 120, 130 and 140 keep their texts: 0 to 110 were removed.
    assert_eq!(
        keys,
        ["high", "range", "level", "t7200000", "t7800000", "t8400000"]
    );
    let Shape::Line {
        from, to, dashed, ..
    } = &drawings[2].shape
    else {
        panic!("the level is a line");
    };
    assert_eq!(
        (from.bar, from.time, from.price),
        (146, 146 * 60_000, 246.0)
    );
    assert_eq!((to.bar, to.price), (149, 246.0));
    assert!(dashed);
    let Shape::Text { at, .. } = &drawings[5].shape else {
        panic!("the last text");
    };
    assert_eq!(
        (at.bar, at.time),
        (140, 140 * 60_000 + 1),
        "a time lands on its bar"
    );
    assert_eq!(list.status.refused, 0);
    assert_eq!(column(&batched, 0).last(), Some(&6.0), "draw.status.kept");
}

/// One new key per bar, and past the call limit on bar 5.
const GREEDY: &str = r#"indicator("greedy", { overlay: true });
draw.circle("c" + time[0], { at: { barsAgo: 0, price: close[0] } });
let kept = 0;
if (time[0] === 300000) {
  for (let i = 0; i < 70; i++) if (draw.text("burst" + i, { at: { barsAgo: 0, price: 1 }, text: "x" })) kept++;
}
plot(draw.status.refused, "refused");
plot(kept, "burst kept");
plot(draw.status.replaced, "replaced");
"#;

#[test]
fn refusals_are_counted_where_the_script_and_the_chart_read_them() {
    let count = MAX_DRAWINGS_PER_KIND as i64 + 20;
    let bars = bars(count);
    let mut indicator = load(GREEDY);
    run_batched(&mut indicator, &bars);
    let list = snapshot(&indicator);
    // Bar 5 spent one call on its circle, so 63 of the 70 texts were kept.
    let burst = MAX_DRAW_CALLS_PER_BAR - 1;
    assert_eq!(column(&indicator, 1)[5], burst as f64);
    let circles = list.drawings().filter(|d| d.kind == "circle").count();
    assert_eq!(
        circles, MAX_DRAWINGS_PER_KIND,
        "a full kind refuses new keys"
    );
    let refused = 70 - burst + 20;
    assert_eq!(list.status.refused, refused as u64);
    assert_eq!(
        column(&indicator, 0).last(),
        Some(&(refused as f64)),
        "the script reads the same count"
    );
    assert_eq!(
        list.drawings().next().map(|d| d.key.as_str()),
        Some("c0"),
        "nothing old was dropped"
    );
    assert_eq!(list.status.replaced, 0);
}

#[test]
fn replace_oldest_makes_room_and_counts_the_replaced_apart() {
    let source = GREEDY.replace(
        "{ overlay: true }",
        r#"{ overlay: true, drawings: "replace_oldest" }"#,
    );
    let bars = bars(MAX_DRAWINGS_PER_KIND as i64 + 20);
    let mut indicator = load(&source);
    run_batched(&mut indicator, &bars);
    let list = snapshot(&indicator);
    let circles: Vec<&str> = (list.drawings())
        .filter(|d| d.kind == "circle")
        .map(|d| d.key.as_str())
        .collect();
    assert_eq!(circles.len(), MAX_DRAWINGS_PER_KIND);
    assert_eq!(circles[0], "c1200000", "the 20 oldest went");
    assert_eq!(list.status.refused, 7, "only the burst past the calls");
    assert_eq!(list.status.replaced, 20);
    assert_eq!(column(&indicator, 0).last(), Some(&7.0));
    assert_eq!(
        column(&indicator, 2).last(),
        Some(&20.0),
        "the script reads it too"
    );
}

/// Draws on every bar and throws on bar 70, inside the second batch.
const FAULTS: &str = r#"indicator("faults", { overlay: true });
draw.circle("c" + (time[0] / 60000) % 5, { at: { barsAgo: 0, price: close[0] } });
if (time[0] === 70 * 60000) throw new Error("bar 70");
plot(draw.status.kept, "kept");
"#;

#[test]
fn a_fresh_load_after_a_fault_keeps_the_drawings_of_the_bars_before_it() {
    const { assert!(BATCH_BARS < 70, "bar 70 is past the first batch") };
    let bars = bars(100);
    let mut faulted = load(FAULTS);
    let cvd = vec![0.0; bars.len()];
    let error = faulted
        .on_close_many(&bars, 0, &cvd)
        .expect_err("bar 70 throws");
    assert_eq!(error.bar_index, 70);
    let mut clean = load(FAULTS);
    golden::run_indicator(&mut clean, &bars[..70]).expect("the bars before the throw run");
    assert_eq!(snapshot(&faulted), snapshot(&clean));
    assert_eq!(
        column(&faulted, 0),
        column(&clean, 0),
        "the reloaded script read its keys back"
    );
}

#[test]
fn a_preview_draws_on_its_own_copy() {
    let bars = bars(12);
    let mut indicator = load(SCRIPT);
    run_batched(&mut indicator, &bars[..11]);
    let committed = snapshot(&indicator);
    let mut ctx = Ctx {
        bar_index: 11,
        cvd: &[],
    };
    let frame = indicator
        .preview(&bars[11], &mut ctx)
        .expect("the preview runs");
    let drawn = frame.objects.expect("the forming bar drew");
    let Some(Shape::Circle { at, .. }) =
        drawn.drawings().find(|d| d.key == "high").map(|d| &d.shape)
    else {
        panic!("the circle");
    };
    assert_eq!(at.bar, 11, "the preview's circle is on the forming bar");
    assert_eq!(
        snapshot(&indicator),
        committed,
        "the committed set did not move"
    );
    indicator
        .on_close(&bars[11], &mut ctx)
        .expect("the bar closes");
    let mut straight = load(SCRIPT);
    run_batched(&mut straight, &bars);
    assert_eq!(
        snapshot(&indicator),
        snapshot(&straight),
        "a preview leaves no trace"
    );
}
