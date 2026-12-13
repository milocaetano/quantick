use super::*;

#[test]
fn identical_csv_has_no_diff() {
    let text = "bar_index,close\n0,1.0\n";
    assert!(diff_plot_csv(text, text).is_none());
}

#[test]
fn expected_side_tolerates_comments_and_blanks() {
    let expected = "# fixture note\n\nbar_index,close\n0,1.0\n";
    let got = "bar_index,close\n0,1.0\n";
    assert!(diff_plot_csv(expected, got).is_none());
}

#[test]
fn diff_names_the_line() {
    let expected = "bar_index,close\n0,1.0\n";
    let got = "bar_index,close\n0,2.0\n";
    let report = diff_plot_csv(expected, got).expect("lines differ");
    assert!(report.contains("line 1"), "{report}");
    assert!(report.contains("expected `0,1.0`, got `0,2.0`"), "{report}");
}

#[test]
fn diff_flags_missing_and_extra_lines() {
    let report = diff_plot_csv("a\nb\n", "a\n").expect("shorter");
    assert!(report.contains("missing"), "{report}");
    let report = diff_plot_csv("a\n", "a\nb\n").expect("longer");
    assert!(report.contains("unexpected"), "{report}");
}
