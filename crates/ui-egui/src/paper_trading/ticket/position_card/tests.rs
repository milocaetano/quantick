use super::*;
use crate::panel_test_support::ShowInRoot as _;
use crate::panel_test_support::TestPass as _;

#[test]
fn light_pnl_ink_preserves_dark_palette_on_profitable_stop() {
    let ctx = egui::Context::default();
    let position = Position {
        side: quantick_engine::Side::Buy,
        quantity: Decimal::ONE,
        avg_price: Decimal::from(100),
        opened_ms: 0,
        opened_agg_id: 0,
        low_price: Decimal::from(100),
        high_price: Decimal::from(120),
        stop_loss: Some(Decimal::from(110)),
        take_profit: None,
        origin: None,
    };
    for light in [false, true] {
        let mut appearance = quantick_appearance::Appearance::default();
        if light {
            appearance.apply(quantick_appearance::LIGHT).unwrap();
        }
        theme::sync(&ctx, &appearance);
        let palette = theme::get(&ctx);
        let output = ctx.test_pass(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show_in_root(ctx, |ui| {
                BracketLeg {
                    stop: true,
                    word: "SL",
                    level: Some((Decimal::from(110), "+10 pts".to_owned())),
                    offset: None,
                    clear_hover: "clear",
                }
                .show(ui, &position, quantick_paper::format::Prices::default());
            });
        });
        let text = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "+10 pts" => Some(text),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            text.galley.job.sections[0].format.color,
            if light {
                points_color(&palette, Decimal::TEN)
            } else {
                palette.sell()
            }
        );
    }
}

/// Wiring only: a leg's press names that leg alone, so the session's rule
/// decides what happens to the other one (and to a ladder's rungs).
#[test]
fn a_leg_press_names_only_its_own_leg() {
    let leg = |stop| BracketLeg {
        stop,
        word: "",
        level: None,
        offset: None,
        clear_hover: "",
    };
    let protect = |stop_loss, take_profit| {
        TradeCommand::Protect(Box::new(quantick_session::paper::ProtectInput {
            stop_loss,
            take_profit,
            breakeven: false,
        }))
    };
    assert_eq!(
        leg(true).with_level(Some(Decimal::from(97))),
        protect(Some(Some("97".to_owned())), None)
    );
    assert_eq!(leg(false).with_level(None), protect(None, Some(None)));
}
