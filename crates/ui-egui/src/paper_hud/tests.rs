use super::*;
use crate::panel_test_support::TestPass as _;
use quantick_engine::Trade;
use rust_decimal::Decimal;

fn print(agg_id: u64, price: i64) -> Trade {
    Trade {
        agg_id,
        timestamp_ms: i64::try_from(agg_id).expect("small test ids") * 1000,
        price: Decimal::from(price),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

/// The HUD reaches real pixels while a position is open, and paints
/// nothing at all while flat.
#[test]
fn the_hud_paints_the_position_and_only_the_position() {
    let ctx = egui::Context::default();
    let chart = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(800.0, 400.0));
    let scale = PriceScale::from_range(90.0, 110.0, 0.0, 400.0);
    let mut paper = PaperTrading::new();

    let painted = |paper: &mut PaperTrading| {
        let mut text = String::new();
        for _ in 0..2 {
            let output = ctx.test_pass(egui::RawInput::default(), |ctx| {
                draw(ctx, chart, paper, &scale);
            });
            text.clear();
            for shape in output.shapes {
                if let egui::epaint::Shape::Text(galley) = shape.shape {
                    text.push_str(galley.galley.text());
                    text.push(' ');
                }
            }
        }
        text
    };

    assert!(painted(&mut paper).is_empty(), "flat paints no HUD");
    paper.seed(&print(0, 100));
    paper.market(Side::Buy);
    paper.on_trade(&print(1, 100));
    let text = painted(&mut paper);
    assert!(text.contains("SIM LONG 1 @ 100"), "painted: {text}");
    assert!(text.contains("Close"), "painted: {text}");
    assert!(text.contains("Reverse"), "painted: {text}");
}

/// Unknown is not flat: the card stays, claims no side, size or result, and
/// its one button is the ticket's Flatten, from every last reading.
#[test]
fn an_unreadable_position_keeps_its_card_without_a_size() {
    use egui_kittest::{Harness, kittest::Queryable as _};
    use quantick_paper::fake_broker::{TradeMode, broker};

    let chart = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(800.0, 400.0));
    for last in [Some(Side::Buy), Some(Side::Sell), None] {
        let (venue, script) = broker(TradeMode::Real);
        let mut paper = PaperTrading::new();
        paper.core_mut().attach_broker(venue);
        let scale = PriceScale::from_range(90.0, 110.0, 0.0, 400.0);
        let mut card = Harness::new_ui_state(
            |ui, paper: &mut PaperTrading| draw(ui.ctx(), chart, paper, &scale),
            paper,
        );
        crate::theme::install_fonts(&card.ctx);
        let paper = card.state_mut();
        paper.seed(&print(0, 100));
        if let Some(side) = last {
            paper.market(side);
            paper.on_trade(&print(1, 100));
        }
        let read = last.map(|side| match side {
            Side::Buy => "REAL LONG 1",
            Side::Sell => "REAL SHORT 1",
        });
        let normal = |card: &mut Harness<'_, PaperTrading>| {
            card.run();
            assert_eq!(card.query_by_label("× Close").is_some(), last.is_some());
            assert!(read.is_none_or(|chip| card.query_by_label(chip).is_some()));
            assert!(card.query_by_label("Flatten all").is_none());
            assert!(card.query_by_label("REAL POSITION UNKNOWN").is_none());
        };
        normal(&mut card);

        let reverse = (card.query_by_label_contains("Reverse")).map(|button| button.rect());

        script.borrow_mut().position_unknown = true;
        card.run();
        let status = card.state().account().status_cell().expect("not flat").0;
        assert_eq!(status, "REAL POSITION UNKNOWN");
        card.get_by_label(&status);
        for gone in [
            "@ ", "pts", "R$", "entry ", "Close", "Reverse", "LONG", "SHORT",
        ] {
            assert!(
                card.query_by_label_contains(gone).is_none(),
                "{last:?}: {gone}"
            );
        }
        let flatten = card.get_by_label("Flatten all");
        assert!(reverse.is_none_or(|reverse| !reverse.intersects(flatten.rect())));
        flatten.click();
        card.run();
        assert_eq!(script.borrow().flattens, 1, "{last:?}");

        script.borrow_mut().position_unknown = false;
        normal(&mut card);
    }
}
