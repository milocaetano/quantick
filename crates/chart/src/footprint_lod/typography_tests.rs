use super::*;
use quantick_appearance::ResolvedTheme;
#[test]
fn original_metrics_are_exact_and_larger_fonts_raise_the_same_floors() {
    let dark = FootprintText::new(&Typography::default());
    let larger =
        ResolvedTheme::parse("version = 1\nname = 'Large'\n[typography.footprint]\nsize = 20")
            .unwrap();
    let large = FootprintText::new(&larger.typography);
    let floors = RowFloors::new(4.0, 12.0);
    assert_eq!(dark.row_floors(floors), floors);
    assert_eq!(dark.width_scale(), 1.0);
    assert_eq!(dark.fitted_size(14.0, 60.0), 12.0);
    assert_eq!(
        large.row_floors(floors),
        RowFloors {
            profile: 4.0,
            compact: 22.0,
            detailed: 24.0
        }
    );
    assert_eq!(large.width_scale(), 2.0);
    assert_eq!(large.fitted_size(28.0, 60.0), 20.0);
}
#[test]
fn proportional_digits_pay_for_their_wider_budget() {
    let theme = ResolvedTheme::parse(
        "version = 1\nname = 'Variable'\n[typography.footprint]\nfamily = 'proportional'",
    )
    .unwrap();
    let text = FootprintText::new(&theme.typography);
    assert!(text.width_scale() > 1.0);
    assert_eq!(text.fitted_size(30.0, 50.0), 10.0);
}
