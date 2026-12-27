use super::*;
use crate::panel_test_support::TestPass as _;

/// Lay the bar out for real, off-screen, in its live and replay shapes —
/// every section drawn, no duplicated widget id, no panicking widget.
#[test]
fn the_status_bar_lays_out_against_a_real_context() {
    let ctx = egui::Context::default();
    let tz = TzOffset::default();
    for replaying in [false, true] {
        let model = StatusModel {
            venue: "Binance".to_owned(),
            symbol: "BTCUSDT".to_owned(),
            replay: replaying.then_some(ReplayFigures {
                speed: 10.0,
                progress: 0.4,
            }),
            feed_arrival_ms: (!replaying).then_some(120),
            feed_latency: None,
            tape_age_ms: (!replaying).then_some(200),
            deal_recording: None,
            deal_chip: None,
            side_note: replaying.then(|| "side: inferred (tick rule)".to_owned()),
            side_detail: None,
            sim_pnl: Some(("SIM +12.5 pts".to_owned(), std::cmp::Ordering::Greater)),
            kill: None,
            price_auto: false,
            fps: Some(60.0),
            frame_avg_ms: Some(16.7),
            frame_cpu_ms: Some(4.2),
            show_perf: true,
            saves_off: None,
        };
        for width in [650.0, 1000.0, 1500.0] {
            for frame in 0..2 {
                let output = ctx.test_pass(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 800.0),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        let response =
                            ctx.root_ui(|ui| draw(ui, &model, tz, &StatusLead::default()));
                        assert_eq!(
                            response,
                            StatusResponse::default(),
                            "an un-clicked frame asks nothing of the app"
                        );
                    },
                );
                let labels: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|shape| {
                        if let egui::Shape::Text(text) = &shape.shape {
                            let rect = egui::Rect::from_min_size(text.pos, text.galley.size());
                            if frame > 0 {
                                assert!(
                                    shape.clip_rect.contains_rect(rect),
                                    "clipped {}: {rect:?} outside {:?}",
                                    text.galley.text(),
                                    shape.clip_rect
                                );
                            }
                            Some((text.galley.text(), rect))
                        } else {
                            None
                        }
                    })
                    .collect();
                assert!(
                    labels
                        .iter()
                        .any(|(label, _)| label.contains("SIM +12.5 pts"))
                );
                for (index, (label, rect)) in labels.iter().enumerate() {
                    assert!(
                        rect.left() >= 0.0 && rect.right() <= width,
                        "clipped {label}: {rect:?}"
                    );
                    for (other, other_rect) in &labels[index + 1..] {
                        assert!(
                            !rect.intersects(*other_rect),
                            "overlap {label} / {other}: {rect:?} / {other_rect:?}"
                        );
                    }
                }
            }
        }
    }
    assert_eq!(
        tz,
        TzOffset::default(),
        "an un-clicked frame changes nothing"
    );
}

/// The quote-driven disclosure has to reach actual pixels, not just the
/// model: a chart of one-unit prints that says nothing reads as a real
/// tape where every trade happened to be the same size.
#[test]
fn the_quote_driven_disclosure_is_really_painted() {
    let ctx = egui::Context::default();
    let model = StatusModel {
            venue: "MetaTrader 5".to_owned(),
            symbol: "US500".to_owned(),
            replay: None,
            feed_arrival_ms: Some(106),
            feed_latency: None,
            tape_age_ms: Some(150),
            deal_recording: None,
            deal_chip: None,
            side_note: Some("prints: quote-derived".to_owned()),
            side_detail: Some(
                "this venue quotes prices but prints no trades: every candle is built \n                 from one synthetic print per tick"
                    .to_owned(),
            ),
            sim_pnl: None,
            kill: None,
            price_auto: true,
            fps: Some(60.0),
            frame_avg_ms: Some(16.7),
            frame_cpu_ms: Some(4.2),
            show_perf: false,
            saves_off: None,
        };
    let painted = bar_text(&ctx, &model);
    assert!(
        painted.contains("prints: quote-derived"),
        "the honesty label never reached the screen; painted: {painted}"
    );
    assert!(painted.contains("US500"), "painted: {painted}");
}

/// Every text the bar paints, after egui settles its layout on the
/// second pass.
fn bar_text(ctx: &egui::Context, model: &StatusModel) -> String {
    let mut painted = String::new();
    for _ in 0..2 {
        let output = ctx.test_pass(egui::RawInput::default(), |ctx| {
            let _ = ctx.root_ui(|ui| draw(ui, model, TzOffset::default(), &StatusLead::default()));
        });
        painted = crate::paint_test_support::painted_text(&output).join(" ");
    }
    painted
}

/// The bar spec, the forming bar, the bar counts, the history hint and the
/// trade count left the line: the price tag carries the forming bar now.
/// What stays — workspace, feed, clock, perf, the manual-price hint — still
/// paints.
#[test]
fn the_trimmed_segments_are_gone_and_the_rest_stays() {
    let ctx = egui::Context::default();
    let model = super::native_layout_tests::model(false);
    let model = StatusModel {
        price_auto: false,
        ..model
    };
    let painted = bar_text(&ctx, &model);
    for gone in [
        "tick(50)",
        "37/50",
        " bars",
        "trades",
        "double-click for live",
    ] {
        assert!(
            !painted.contains(gone),
            "{gone:?} is still painted: {painted}"
        );
    }
    for kept in ["fps", "cpu", "price: manual", "WDOU26"] {
        assert!(painted.contains(kept), "{kept:?} is missing: {painted}");
    }
}

/// Slow frames warn on a running market, not while the first chart loads.
#[test]
fn slow_frames_warn_only_once_the_market_speaks() {
    let model = |feed_arrival_ms| StatusModel {
        frame_avg_ms: Some(50.0),
        feed_arrival_ms,
        ..super::native_layout_tests::model(false)
    };
    assert!(warns_slow(&model(Some(120))));
    assert!(!warns_slow(&model(None)));
}
