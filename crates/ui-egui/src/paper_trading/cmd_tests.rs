use super::*;
use crate::panel_test_support::TestPass as _;
use crate::paper_trading::PaperTrading;

/// The default step of a market priced in eight decimals reads whole.
#[test]
fn a_long_default_step_is_not_cut() {
    let mut paper = PaperTrading::new();
    paper.seed(&quantick_engine::Trade {
        agg_id: 1,
        timestamp_ms: 1_000,
        price: "0.00180026".parse().unwrap(),
        quantity: 1.into(),
        side: quantick_engine::Side::Buy,
    });
    let (desk, account) = paper.desk_and_account();
    let output = egui::Context::default().panel_pass(egui::RawInput::default(), |ui| {
        draw_cmd_trading_settings(ui, &mut desk.cmd_trading, &mut desk.ruler, account);
    });
    let whole = output.shapes.iter().any(|clipped| {
        matches!(&clipped.shape, egui::Shape::Text(text)
            if text.galley.text() == "0.0000001" && !text.galley.elided)
    });
    assert!(whole, "the step is cut");
}
