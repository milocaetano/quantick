use super::*;
use crate::panel_test_support::ShowInRoot as _;
use crate::panel_test_support::TestPass as _;

#[test]
fn painting_the_editor_never_changes_the_plan() {
    let ctx = egui::Context::default();
    let mut paper = super::super::PaperTrading::new();
    let mut plan = OrderStrategy::starter(0, None);
    plan.rows[0].gain_ticks = Some(111);
    plan.rows[0].loss_ticks = None;
    paper.account_mut().add_order_strategy(plan.clone());
    paper.on_trade(&quantick_engine::Trade {
        agg_id: 1,
        timestamp_ms: 1000,
        price: Decimal::new(1005, 1),
        quantity: Decimal::ONE,
        side: quantick_engine::Side::Buy,
    });
    for _ in 0..3 {
        let _ = ctx.test_pass(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show_in_root(ctx, |ui| {
                assert!(!draw_strategy_rows(ui, paper.account_mut(), Some(0), None));
            });
        });
    }
    assert_eq!(paper.account().order_strategies()[0], plan);
}
