use super::*;
use crate::panel_test_support::{ShowInRoot as _, TestPass as _};
use crate::paper_trading::PaperTrading;
use rust_decimal::Decimal;

/// The block drawn on a market that printed `price`, with `typed` in the step
/// field: whether `whole` can be read there, and how far `pts` is from `Step`.
fn step_field(price: &str, typed: &str, whole: &str) -> (bool, f32) {
    let ctx = egui::Context::default();
    let mut paper = PaperTrading::new();
    paper.seed(&quantick_engine::Trade {
        agg_id: 1,
        timestamp_ms: 1_000,
        price: price.parse().unwrap(),
        quantity: Decimal::ONE,
        side: quantick_engine::Side::Buy,
    });
    let (desk, account) = paper.desk_and_account();
    desk.ruler.step_text = typed.to_owned();
    // The second pass reads the first one's layout.
    let mut pass = || {
        ctx.test_pass(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show_in_root(ctx, |ui| {
                draw_cmd_trading_settings(ui, &mut desk.cmd_trading, &mut desk.ruler, account);
            });
        })
    };
    let _ = pass();
    let shapes = pass().shapes;
    let find = |wanted: &str| {
        let found = shapes.iter().find_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) if text.galley.text() == wanted => Some((clipped, text)),
            _ => None,
        });
        found.unwrap_or_else(|| panic!("{wanted:?} is painted"))
    };
    let (clipped, text) = find(whole);
    let (clip, at) = (
        clipped.clip_rect.x_range(),
        text.visual_bounding_rect().x_range(),
    );
    let read = !text.galley.elided && clip.contains(at.min) && clip.contains(at.max);
    if !read {
        let (elided, size) = (text.galley.elided, text.galley.size());
        eprintln!("{whole}: elided {elided}, galley {size:?}, text {at:?}, clip {clip:?}");
    }
    // A wrapped row's labels share one `pos`; where they are painted differs.
    let left = |label| find(label).1.visual_bounding_rect().left();
    (read, left("pts") - left("Step"))
}

/// The step reads whole at eight decimals, typed or hinted, and a short one
/// keeps the field's width.
#[test]
fn the_step_field_grows_only_for_a_step_it_would_cut() {
    let (_, usual) = step_field("138000", "5", "5");
    assert!(usual > STEP_FIELD_PX, "the field stands between the labels");
    for (price, typed, whole, grows) in [
        ("138000", "", "10", false),
        ("0.512", "0.005", "0.005", false),
        ("51.234", "", "0.005", false),
        ("5.1234", "", "0.0005", true),
        ("0.00180026", "", "0.0000001", true),
        ("0.00180026", "0.00000025", "0.00000025", true),
    ] {
        let (read, width) = step_field(price, typed, whole);
        assert!(read, "{whole} is cut");
        assert_eq!(width > usual, grows, "{whole}: {width} against {usual}");
    }
}
