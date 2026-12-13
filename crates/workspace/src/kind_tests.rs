use super::*;

/// The compiler carries most of this test: `PaneKind::Fake` exists only under
/// `cfg(test)`, so if `resolve_shares` or `apply_min_width` matched on a kind,
/// adding it would have stopped the build.
#[test]
fn a_pane_kind_the_engine_has_never_heard_of_lays_out_anyway() {
    let kinds = [PaneKind::Fake, PaneKind::Fake, PaneKind::Flow];
    let widths = vec![PaneWidth::Auto; kinds.len()];
    let mut shares = vec![0.0_f32; widths.len()];
    resolve_shares(&widths, 1000.0, &mut shares);
    let spent: f32 = shares.iter().sum();
    assert!((spent - 1.0).abs() < 1e-3, "the row spent {spent}");
}
