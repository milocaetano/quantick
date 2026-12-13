use super::book_gap_rows;
use quantick_orderflow::projection::GapPrimitive;

fn gap(reason: &str) -> GapPrimitive {
    GapPrimitive {
        from_generation: None,
        to_generation: None,
        x0: 0.0,
        x1: 0.1,
        reason: reason.to_owned(),
        lead_span: None,
    }
}

/// The reasons the marks no longer write: sorted, counted and in the words
/// the hover uses, so a script reads what a hand reads.
#[test]
fn a_frames_gaps_read_back_as_one_row_per_reason() {
    let rows = book_gap_rows(&[
        gap("sequence_gap"),
        gap("capture_disabled"),
        gap("sequence_gap"),
    ]);
    let read: Vec<_> = rows
        .iter()
        .map(|row| (row.reason.as_str(), row.label.as_str(), row.stretches))
        .collect();
    assert_eq!(
        read,
        [
            ("capture_disabled", "L2 capture disabled", 1),
            ("sequence_gap", "L2 sequence gap \u{b7} resynchronizing", 2),
        ]
    );
    assert!(book_gap_rows(&[]).is_empty());
}

/// The tape's lead repaints a settled gap in its inset; the scope still
/// reports the one stretch the history holds.
#[test]
fn a_gap_repeated_in_the_tapes_lead_is_one_stretch() {
    let settled = gap("sequence_gap");
    let lead = GapPrimitive {
        x0: 0.5,
        x1: 0.5,
        lead_span: Some((-0.2, -0.1)),
        ..settled.clone()
    };
    let rows = book_gap_rows(&[settled.clone(), lead]);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].stretches, 1);
    assert_eq!(
        rows,
        book_gap_rows(&[settled]),
        "the lead never moves the key"
    );
}

/// The inset beyond a capped lead is no repeat: a script reads it as the
/// hand sees it.
#[test]
fn the_inset_beyond_a_capped_lead_is_reported() {
    let beyond = GapPrimitive {
        x0: 0.5,
        x1: 0.5,
        lead_span: Some((f64::NEG_INFINITY, -8.0)),
        ..gap(quantick_orderflow::projection::BOOK_BEYOND_LEAD)
    };
    let rows = book_gap_rows(&[beyond]);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].label, "L2 not read this far from the window");
}
