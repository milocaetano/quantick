//! The built-in library's Pine side of the two-engine golden: each script
//! in `fixtures/library` draws exactly what `golden.txt` records. The app
//! ships these indicators in JavaScript; shell-runtime's parity test holds
//! the JavaScript twins to the same file, so the Pine output is the
//! reference both engines answer to.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use quantick_indicators::Indicator;
use quantick_indicators::golden::{
    LibraryCase, bars_from_bars_csv, describe, diff_plot_csv, library_cases, plot_csv,
    run_indicator,
};
use quantick_pine::{ScriptIndicator, compile};

fn library() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/library")
}

/// The case's description lines and its plot CSV, as `golden.txt` holds them.
fn draw(case: &LibraryCase) -> (String, String) {
    let script = &case.script;
    let source = std::fs::read_to_string(library().join(format!("{script}.pine"))).unwrap();
    let compiled = compile(&source, script).unwrap_or_else(|errors| panic!("{script}: {errors:?}"));
    let base = ScriptIndicator::new(compiled, &source);
    let values = case.bind(base.input_values());
    let mut indicator: Box<dyn Indicator> = base.rebind(&values).unwrap_or_else(|| Box::new(base));
    let bars = bars_from_bars_csv(&std::fs::read_to_string(library().join("bars.csv")).unwrap());
    run_indicator(indicator.as_mut(), &bars).unwrap_or_else(|error| panic!("{script}: {error:?}"));
    (describe(indicator.as_ref()), plot_csv(indicator.as_ref()))
}

#[test]
fn the_pine_library_draws_its_golden() {
    let path = library().join("golden.txt");
    let text = std::fs::read_to_string(&path).unwrap();
    let cases = library_cases(&text);
    assert!(cases.len() >= 10, "golden.txt lost its cases");
    if std::env::var_os("QUANTICK_BLESS_LIBRARY_GOLDEN").is_some() {
        let mut out: String = (text.lines())
            .take_while(|line| !line.starts_with("## "))
            .map(|line| format!("{line}\n"))
            .collect();
        for case in &cases {
            let (described, csv) = draw(case);
            out.push_str(&format!("{}\n{described}{csv}", case.header()));
        }
        std::fs::write(&path, out).unwrap();
        return;
    }
    for case in &cases {
        let (described, csv) = draw(case);
        let expected: String = (case.expected.lines())
            .filter(|line| line.starts_with('#'))
            .map(|line| format!("{line}\n"))
            .collect();
        assert_eq!(described, expected, "{}: the look changed", case.name);
        if let Some(report) = diff_plot_csv(&case.expected, &csv) {
            panic!("{}: {report}", case.name);
        }
    }
}
