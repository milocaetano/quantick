use super::*;
use rust_decimal::Decimal;

fn bar(low: i64, high: i64, close: i64) -> Bar {
    Bar {
        open_time: 0,
        close_time: 0,
        open: Decimal::from(close),
        high: Decimal::from(high),
        low: Decimal::from(low),
        close: Decimal::from(close),
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ONE,
        trade_count: 1,
    }
}

fn split_fit() -> PriceAxisFit {
    PriceAxisFit {
        native_tape: true,
        tape_range: Some((90.0, 130.0)),
        previous_auto: None,
        bounds: (20.0, 220.0),
        tape_padding_px: 30.0,
    }
}

#[test]
fn split_fit_pads_the_union_once_and_holds_across_frames() {
    let bars = [bar(70, 100, 95)];
    let mut fit = split_fit();
    let (range, _) = fit.resolve(bars.iter(), None, bars.last()).unwrap();
    let scale = PriceScale::from_range(range.0, range.1, 20.0, 220.0);
    assert!((scale.y(70.0) - 190.0).abs() < 1e-4);
    assert!((scale.y(130.0) - 50.0).abs() < 1e-4);
    for _ in 0..20 {
        fit.previous_auto = Some(range);
        assert_eq!(
            fit.resolve(bars.iter(), None, bars.last()).unwrap().0,
            range
        );
    }
}

#[test]
fn empty_split_falls_back_to_tape_and_partial_only_split_fits_its_candle() {
    let mut fit = split_fit();
    let empty = fit.resolve(std::iter::empty(), None, None).unwrap().0;
    let expected = tape_price_window(fit.tape_range, None, None, 20.0, 220.0, 30.0)
        .unwrap()
        .range();
    assert_eq!(empty, expected);
    fit.tape_range = None;
    fit.previous_auto = Some(empty);
    assert_eq!(
        fit.resolve(std::iter::empty(), None, None).unwrap().0,
        empty
    );
    let partial = bar(40, 160, 100);
    let partial_fit = fit
        .resolve(std::iter::empty(), Some(&partial), Some(&partial))
        .unwrap()
        .0;
    assert!(partial_fit.0 < 40.0 && partial_fit.1 > 160.0);
}

#[test]
fn window_slices_straddle_the_seam_and_take_the_partial_in_its_slot() {
    let (prefix, closed, partial) = (vec![bar(1, 2, 1); 3], vec![bar(3, 4, 3); 2], bar(5, 6, 5));
    let series = (&prefix[..], &closed[..], Some(&partial));
    let (p, c, f) = window_slices(series, (2, 6));
    assert_eq!((p.len(), c.len(), f.is_some()), (1, 2, true));
    let (p, c, f) = window_slices(series, (4, 5));
    assert_eq!((p.len(), c.len(), f.is_some()), (0, 1, false));
    let (p, c, f) = window_slices(series, (9, 12));
    assert_eq!((p.len(), c.len(), f.is_some()), (0, 0, false));
}

/// The beside view tape only returns to: the tape back on its default
/// band, the strip on the trail left of it, and the candles' floor kept.
#[test]
fn tape_only_measures_the_candles_of_the_beside_view_it_returns_to() {
    assert_eq!(tape_only_candles_px(1_000.0, 0.0), 650.0);
    assert_eq!(tape_only_candles_px(1_000.0, 84.0), 566.0);
    let floor = crate::flow_band::TRAIL_CANDLES_MIN_PX;
    assert_eq!(tape_only_candles_px(100.0, 84.0), floor);
    assert_eq!(beside_candles_right(10.0, 660.0, 84.0), 576.0);
    assert_eq!(beside_candles_right(10.0, 660.0, 0.0), 660.0);
}

/// Trader 2026-11-03: a few cents of prints filled the whole tape-only
/// pane, and a short squeeze of the gutter turned it upside down. Tape
/// only fits a narrow tape with the candles the beside view holds, never
/// the spike just left of them, and the flip counts in that fit.
#[test]
fn tape_only_fits_the_beside_candles_and_flips_against_them() {
    let view = crate::viewport::Viewport::new();
    let (total, chart_width, strip) = (400, 1_000.0, 84.0);
    let (start, end) = view.visible_range(tape_only_candles_px(chart_width, strip), total);
    assert!(start > 0 && end == total, "{start}..{end}");
    let mut closed = vec![bar(95, 105, 100); total];
    closed[start - 1] = bar(95, 500, 100);
    let mut fit = split_fit();
    fit.tape_range = Some((100.0, 100.2));
    let none: &[Bar] = &[];
    let fitted = |slots| {
        let (prefix, closed, partial) = window_slices((none, &closed, None), slots);
        fit.resolve(prefix.iter().chain(closed), partial, closed.last())
            .unwrap()
    };
    let (range, flip_span) = fitted((start, end));
    assert!(range.0 < 95.0 && range.1 > 105.0, "the candles: {range:?}");
    assert!(range.1 < 500.0, "never the spike left of them: {range:?}");
    let wider = view.visible_range(tape_only_candles_px(chart_width, 0.0), total);
    assert!(
        fitted(wider).0.1 > 500.0,
        "the strip's width holds the spike"
    );
    let mut price = crate::price_view::PriceView::new();
    price.drag_zoom_against(1e6, range, flip_span);
    assert!(!price.is_inverted(), "the first pull only flattens");
    let (lo, hi) = price.resolve(range);
    let threshold = flip_span * crate::price_view::FLIP_SPAN_FACTOR;
    assert!(
        (hi - lo - threshold).abs() < 1e-6,
        "{} vs {threshold}",
        hi - lo
    );
    price.drag_zoom_against(1.01, range, flip_span);
    assert!(price.is_inverted(), "and the next pull flips it");
}

/// Candles beside the native tape share a price axis fitted to both sources;
/// manual Y and inversion still belong to the trader, and off-screen bars
/// cannot stretch Auto Y.
#[test]
fn native_split_fits_visible_candles_and_tape_and_honours_manual_y() {
    use crate::price_view::PriceView;
    let bars = [bar(400, 1_600, 1_000), bar(990, 1_010, 1_005)];
    let fitted = |native_tape, price_view: &PriceView, tape_range| {
        let fit = PriceAxisFit {
            native_tape,
            tape_range,
            previous_auto: None,
            bounds: (0.0, 580.0),
            tape_padding_px: 0.0,
        };
        let (auto, _) = fit.resolve(bars.iter(), None, bars.last()).expect("scale");
        price_view.scale(auto, 0.0, 580.0)
    };
    let tape_range = Some((995.0, 1_015.0));
    let (lo, hi) = fitted(true, &PriceView::new(), tape_range).range();
    assert_eq!((lo, hi), (340.0, 1_660.0));
    assert_eq!(
        fitted(true, &PriceView::new(), Some((300.0, 1_800.0))).range(),
        (225.0, 1_875.0),
        "tape prices outside the candles remain on the shared axis"
    );
    let mut inverted = PriceView::new();
    inverted.set_inverted(true);
    let inv = fitted(true, &inverted, tape_range);
    assert_eq!(inv.range(), (lo, hi));
    assert!(inv.y(400.0) < inv.y(1_600.0));
    let (lo, hi) = fitted(false, &PriceView::new(), tape_range).range();
    assert!(lo < 400.0 && hi > 1_600.0);

    let mut manual = PriceView::new();
    manual.pan(10_000.0, (994.0, 1_016.0));
    manual.set_inverted(true);
    assert_eq!(
        fitted(true, &manual, tape_range).range(),
        (10_994.0, 11_016.0)
    );
    assert_eq!(
        fitted(true, &manual, Some((900.0, 1_200.0))).range(),
        (10_994.0, 11_016.0)
    );
    assert!(fitted(true, &manual, tape_range).is_inverted());

    let prefix = [bar(-10_000, 20_000, 1_000), bar(700, 900, 800)];
    let closed = [bar(990, 1_010, 1_005)];
    let partial = bar(850, 1_150, 1_005);
    for (start, end, expected) in [
        (1, 3, (684.25, 1_030.75)),
        (1, 4, (677.5, 1_172.5)),
        (2, 3, (988.75, 1_016.25)),
    ] {
        let (p, c, f) = window_slices((&prefix, &closed, Some(&partial)), (start, end));
        let fit = PriceAxisFit {
            native_tape: true,
            tape_range,
            previous_auto: Some((-10_000.0, 20_000.0)),
            bounds: (0.0, 580.0),
            tape_padding_px: 0.0,
        };
        let (auto, _) = fit.resolve(p.iter().chain(c), f, Some(&partial)).unwrap();
        assert_eq!(
            PriceView::new().scale(auto, 0.0, 580.0).range(),
            expected,
            "{start}..{end}"
        );
    }
}

/// Tape only fits the tape and the candles the beside view would show, never
/// the rest; manual Y is honoured until reset.
#[test]
fn tape_only_fits_the_tape_and_beside_candles_and_honours_manual_y() {
    use crate::price_view::PriceView;
    let bars = [bar(400, 1_600, 1_000), bar(990, 1_010, 1_005)];
    let fitted = |tape_only, price_view: &PriceView, tape_range| {
        let slots = if tape_only { (1, 2) } else { (0, bars.len()) };
        let (p, c, f) = window_slices((&[], &bars, None), slots);
        let fit = PriceAxisFit {
            native_tape: tape_only,
            tape_range,
            previous_auto: None,
            bounds: (0.0, 580.0),
            tape_padding_px: 0.0,
        };
        let (auto, _) = fit.resolve(p.iter().chain(c), f, bars.last()).unwrap();
        price_view.scale(auto, 0.0, 580.0)
    };
    let tape_range = Some((995.0, 1_015.0));
    let (lo, hi) = fitted(true, &PriceView::new(), tape_range).range();
    assert!((lo - 988.75).abs() < 1e-9 && (hi - 1_016.25).abs() < 1e-9);
    let (lo, hi) = fitted(false, &PriceView::new(), tape_range).range();
    assert!(lo < 400.0 && hi > 1_600.0);
    assert_eq!(
        fitted(false, &PriceView::new(), Some((-10_000.0, 20_000.0))).range(),
        (lo, hi)
    );
    let mut manual = PriceView::new();
    manual.pan(10_000.0, (400.0, 1_600.0));
    manual.set_inverted(true);
    let scale = fitted(true, &manual, tape_range);
    assert_eq!(scale.range(), (10_400.0, 11_600.0));
    assert!(scale.y(995.0) < scale.y(1_015.0));
    assert_eq!(
        fitted(false, &manual, tape_range).range(),
        (10_400.0, 11_600.0)
    );
    assert_eq!(
        fitted(true, &manual, Some((900.0, 1_200.0))).range(),
        scale.range()
    );
    manual.reset();
    assert_eq!(
        fitted(true, &manual, tape_range).range(),
        (988.75, 1_016.25)
    );
}
