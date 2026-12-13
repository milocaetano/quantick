use super::*;

/// Every refusal [`apply`] can make, with the code and text callers carry, and
/// the merge in force afterwards: a refused edit leaves the report as it was.
#[test]
fn apply_refuses_each_unreadable_edit_and_leaves_the_report_unchanged() {
    let scratch = crate::scratch::ScratchDir::new("apply-report");
    std::fs::create_dir_all(scratch.join("WINZ26")).unwrap();
    let brl = Currency::new("BRL").unwrap();
    let rows = [
        (
            ReportEdit::Days(vec!["2026-02-30".into()]),
            "invalid_dates",
            "`2026-02-30` is not a YYYY-MM-DD date",
        ),
        (
            ReportEdit::Period("2years".into()),
            "invalid_period",
            "Choose a report preset or a positive duration.",
        ),
        (
            ReportEdit::Period("1234567890123456d".into()),
            "invalid_period",
            "Choose a report preset or a positive duration.",
        ),
        (
            ReportEdit::Symbols(vec!["WINZ26".into(), "ETHUSDT".into()]),
            "unknown_symbol",
            "no journal holds ETHUSDT",
        ),
        (
            ReportEdit::Merge(Some("EUR".into())),
            "invalid_currency",
            "EUR is not on offer",
        ),
        (
            ReportEdit::Merge(Some("x!".into())),
            "invalid_currency",
            "x! is not on offer",
        ),
    ];
    for (edit, code, text) in rows {
        let mut merge = Some(brl.clone());
        let refusal = apply(edit, &scratch, |change| {
            if let Some(ReportChange::Merge(currency)) = change {
                merge = currency;
            }
            readout(merge.clone(), &brl)
        })
        .err()
        .unwrap_or_else(|| panic!("{code}: accepted"));
        assert_eq!(
            (refusal.code(), refusal.to_string().as_str()),
            (code, text),
            "{code}"
        );
        assert_eq!(
            merge.as_ref(),
            Some(&brl),
            "{code}: the merge in force stays"
        );
    }
}

/// Pill labels read in any case before a typed span does, so `7D` is the pill.
#[test]
fn apply_reads_a_period_as_its_pill_first_then_as_a_span() {
    for (text, period) in [
        ("7D", ReportPeriod::Week),
        ("all", ReportPeriod::All),
        ("2d", ReportPeriod::Custom(2 * 86_400_000)),
    ] {
        let mut applied = None;
        apply(ReportEdit::Period(text.into()), Path::new(""), |change| {
            if let Some(ReportChange::Period(period)) = change {
                applied = Some(period);
            }
            ReportReadout::default()
        })
        .unwrap_or_else(|refusal| panic!("{text}: {refusal}"));
        assert_eq!(applied, Some(period), "{text}");
    }
}

fn readout(request: Option<Currency>, offered: &Currency) -> ReportReadout {
    ReportReadout {
        merge: super::super::merge::MergeView {
            request,
            currencies: vec![offered.clone()],
            ..Default::default()
        },
        ..Default::default()
    }
}
