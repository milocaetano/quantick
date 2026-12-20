use super::{
    ConfigField, Invalidation, LayoutPart, RECENT_SETTLED, RebuildRecord, RequestPart,
    SettledCause, TapeFold, TapeRefold,
};
use crate::HeatmapConfig;
use crate::engine::ProjectionRequest;

/// A row: its name, the change, and the field code it must name.
type ConfigRow = (&'static str, fn(&mut HeatmapConfig), Option<&'static str>);
/// A row: the change, and the request part it must name.
type RequestRow = (fn(&mut ProjectionRequest), Option<RequestPart>);

#[test]
fn a_config_change_names_its_first_changed_field() {
    let rows: [ConfigRow; 4] = [
        ("unchanged", |_| {}, None),
        ("opacity", |config| config.opacity /= 2.0, Some("opacity")),
        (
            "lane window",
            |config| config.live_lane.window = crate::LaneWindow::Fixed { ms: 7_000 },
            Some("live_lane"),
        ),
        (
            "two fields, the first declared wins",
            |config| {
                config.show_gaps = !config.show_gaps;
                config.retention_ms += 1;
            },
            Some("retention_ms"),
        ),
    ];
    let old = HeatmapConfig::default();
    for (row, change, expected) in rows {
        let mut new = old.clone();
        change(&mut new);
        assert_eq!(
            ConfigField::changed(&old, &new).map(ConfigField::code),
            expected,
            "{row}"
        );
    }
}

#[test]
fn a_request_change_names_its_first_changed_field() {
    let old = ProjectionRequest {
        timeline_revision: 0,
        first_bar_index: 0,
        zoom_slots: 0,
        closed: Vec::new(),
        partial: None,
        lane: true,
        on_newest_bar: true,
        lane_reference_ms: None,
        lane_now_ms: None,
        lane_end_cap_ms: None,
        price_range: (98.0, 102.0),
        dot_zoom: None,
    };
    let rows: [RequestRow; 4] = [
        (|_| {}, None),
        (
            |ask| ask.price_range.1 += 1.0,
            Some(RequestPart::PriceRange),
        ),
        (|ask| ask.lane_now_ms = Some(5), Some(RequestPart::LaneNow)),
        (
            |ask| {
                ask.price_range.0 -= 1.0;
                ask.first_bar_index = 3;
            },
            Some(RequestPart::FirstBar),
        ),
    ];
    for (row, (change, expected)) in rows.into_iter().enumerate() {
        let mut new = old.clone();
        change(&mut new);
        assert_eq!(RequestPart::changed(&old, &new), expected, "row {row}");
    }
}

#[test]
fn causes_read_as_dotted_codes() {
    let rows = [
        (
            SettledCause::Invalidated(Invalidation::Config(ConfigField("live_lane"))),
            "invalidated.config.live_lane",
        ),
        (
            SettledCause::Layout(LayoutPart::PriceRows),
            "layout.price_rows",
        ),
        (SettledCause::NewData, "new_data"),
    ];
    for (cause, code) in rows {
        assert_eq!(cause.to_string(), code);
    }
}

#[test]
fn the_record_keeps_counts_per_cause_and_only_the_newest_settled_causes() {
    let mut record = RebuildRecord::default();
    record.note_settled(SettledCause::First);
    for _ in 0..RECENT_SETTLED {
        record.note_settled(SettledCause::NewData);
    }

    assert_eq!(record.recent_settled.len(), RECENT_SETTLED);
    assert!(
        !record.recent_settled.contains(&SettledCause::First),
        "the oldest left"
    );
    assert_eq!(record.settled[&SettledCause::First], 1, "but stays counted");
    assert_eq!(
        record.settled[&SettledCause::NewData],
        RECENT_SETTLED as u64
    );
}

#[test]
fn a_tape_fold_is_counted_and_a_change_of_outcome_is_worth_a_journal_line() {
    let refolded = |cause| TapeFold::Refolded(cause);
    let rows = [
        (TapeFold::Continued, true),
        (TapeFold::Continued, false),
        (refolded(TapeRefold::LatePrint), true),
        (refolded(TapeRefold::LatePrint), false),
        (refolded(TapeRefold::Window), true),
        (TapeFold::Continued, true),
    ];
    let mut record = RebuildRecord::default();
    for (pass, (fold, changed)) in rows.into_iter().enumerate() {
        assert_eq!(record.note_tape(fold), changed, "pass {pass}: {fold:?}");
    }
    assert_eq!(record.tape_continued, 3);
    let counted: Vec<_> = (record.tape_refolded.iter())
        .map(|(cause, count)| (cause.to_string(), *count))
        .collect();
    assert_eq!(
        counted,
        [("window".to_owned(), 1), ("late_print".to_owned(), 2)]
    );

    // A held tape's folds are counted apart, with the newest one's cost.
    let mut held = RebuildRecord::default();
    for (pass, (fold, changed)) in rows.into_iter().enumerate() {
        let cost_us = u64::try_from(pass).unwrap() + 1;
        assert_eq!(
            held.note_held_tape(fold, cost_us),
            changed,
            "held fold {pass}: {fold:?}"
        );
    }
    assert_eq!((held.held_tape_continued, held.held_tape_fold_us), (3, 6));
    assert_eq!(held.held_tape_refolded, record.tape_refolded);
    assert_eq!(
        (held.tape_continued, held.tape_refolded.len()),
        (0, 0),
        "a held fold is never a live pass"
    );

    // Its book's reads are counted and journalled apart from its folds.
    for (pass, (read, changed)) in rows.into_iter().enumerate() {
        let cost_us = u64::try_from(pass).unwrap() + 1;
        assert_eq!(
            held.note_held_book(read, cost_us),
            changed,
            "held book read {pass}: {read:?}"
        );
    }
    assert_eq!((held.held_book_continued, held.held_book_read_us), (3, 6));
    assert_eq!(held.held_book_reread, record.tape_refolded);
}
