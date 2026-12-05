use super::*;

#[test]
fn an_object_s_notes_name_its_author_then_its_lock_then_its_eye_then_its_projected_time() {
    use quantick_drawings::{ChartPoint, DRAWING_TOOLS, DrawingAuthor, DrawingBand, Drawings};
    let mut store = Drawings::default();
    let note = DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.holds_text())
        .unwrap();
    store.place_on(
        note,
        &DrawingBand::Price,
        ChartPoint::at_time(1.0, 10.0, None),
    );
    let mut drawing = store.items()[0].clone();
    assert!(
        object_notes(&drawing).is_empty(),
        "the trader's own, unlocked, shown"
    );
    drawing.author = Some(DrawingAuthor {
        actor_kind: "agent".to_owned(),
        client_name: "assistant".to_owned(),
    });
    (drawing.locked, drawing.hidden) = (true, true);
    drawing.points[0].time_projected = true;
    assert_eq!(
        object_notes(&drawing),
        [
            "Placed by assistant (agent) - not by you.",
            LOCKED_NOTE,
            HIDDEN_NOTE,
            PROJECTED_NOTE
        ]
    );
    assert!(PROJECTED_NOTE.contains("projected"));
}
/// Automatic placement is not a preference, so it is not written down.
/// Only a hand — or the hook standing in for one — makes a position the
/// file has to remember.
#[test]
fn only_a_hand_placed_position_reaches_the_file() {
    let mut inspector = State::default();
    assert_eq!(inspector.remembered_position(), None);
    inspector.pos = Some([10.0, 20.0]);
    assert_eq!(
        inspector.remembered_position(),
        None,
        "a placed position is the app's decision, not the trader's"
    );
    inspector.place_by_hand([30.0, 40.0]);
    assert_eq!(inspector.remembered_position(), Some([30.0, 40.0]));
    assert!(
        !inspector.take_position_dirty(),
        "parking alone owes nothing: the drag calls it on every frame the              hand moves, and the file write is owed when the hand comes off"
    );
    inspector.position_dirty = true;
    assert!(inspector.take_position_dirty(), "and then exactly once");
    assert!(!inspector.take_position_dirty());
}

/// A file with a nonsense position leaves automatic placement in charge
/// rather than parking the panel at an invented pixel: NaN survives
/// `clamp`, so neither coordinate may slip through, and neither the point
/// nor the hand's claim may outlive the refusal.
#[test]
fn a_nonsense_remembered_position_is_refused() {
    let mut inspector = State::default();
    for pair in [
        [f32::NAN, 40.0],
        [30.0, f32::NAN],
        [f32::INFINITY, 40.0],
        [30.0, f32::INFINITY],
    ] {
        inspector.place_by_hand([30.0, 40.0]);
        inspector.restore_position(Some(pair));
        assert_eq!(inspector.pos, None, "{pair:?} is not a position");
        assert!(!inspector.moved, "{pair:?} hands back automatic placement");
    }
    inspector.restore_position(Some([12.0, 34.0]));
    assert_eq!(inspector.remembered_position(), Some([12.0, 34.0]));
}

/// The floating host's frame: an open panel asked to prepare `index` on a
/// chart `width` wide.
fn prepare(inspector: &mut State, shared: &mut Shared, index: usize, width: f32) -> Option<bool> {
    shared.open = true;
    inspector.prepare_floating(shared, index, Some(width))
}

const NARROW: f32 = AUTO_PIN_CHART_WIDTH_PX - 30.0;
const WIDE: f32 = AUTO_PIN_CHART_WIDTH_PX + 200.0;

/// The narrow-chart auto-pin yields to a parked window: a point restored
/// from the workspace says the trader wants it floating there, the same
/// statement the pin makes (the pin's own case is
/// `tests::migration_preserves_state_and_effects`). A file silent about the
/// position is not that statement, even after a session that did park it;
/// the restore is authoritative.
#[test]
fn a_restored_position_outranks_the_narrow_chart_auto_pin() {
    let parked = Some([300.0, 200.0]);
    for (row, remembered, width, docks) in [
        ("a silent file after a parked session", None, NARROW, true),
        ("a silent file on a wide chart", None, WIDE, false),
        ("a restored parked point", parked, NARROW, false),
    ] {
        let mut inspector = State::default();
        // A previous session that did park the popup.
        inspector.place_by_hand([10.0, 10.0]);
        inspector.restore_position(remembered);
        let mut shared = Shared::default();
        let prepared = prepare(&mut inspector, &mut shared, 0, width);
        assert_eq!(shared.pinned, docks, "{row}: docked");
        assert_eq!(
            prepared,
            (!docks).then_some(true),
            "{row}: a docking frame defers to the pinned host"
        );
        assert_eq!(
            shared.last_selection,
            (!docks).then_some(0),
            "{row}: only a floating frame claims the selection"
        );
    }
}

/// The auto-pin fires on a selection change, never on a selection the
/// floating panel already holds.
#[test]
fn the_auto_pin_waits_for_a_new_selection() {
    let mut inspector = State::default();
    let mut shared = Shared::default();
    assert_eq!(prepare(&mut inspector, &mut shared, 0, WIDE), Some(true));
    assert_eq!(prepare(&mut inspector, &mut shared, 0, NARROW), Some(false));
    assert!(!shared.pinned, "the held selection floats on");
    assert_eq!(prepare(&mut inspector, &mut shared, 1, NARROW), None);
    assert!(shared.pinned, "the next one docks");
}

/// One window, every tool: a position remembered from a previous session
/// greets whichever drawing is selected next, not only the one that was
/// selected when the hand let go.
#[test]
fn a_remembered_position_greets_the_next_drawing_too() {
    let mut inspector = State::default();
    inspector.restore_position(Some([420.0, 200.0]));
    let mut shared = Shared::default();
    for index in [3, 7] {
        assert_eq!(
            prepare(&mut inspector, &mut shared, index, WIDE),
            Some(true),
            "drawing {index} is a new selection"
        );
        assert_eq!(inspector.pos, Some([420.0, 200.0]), "drawing {index}");
        assert!(inspector.moved, "drawing {index} keeps the hand's claim");
    }
}

/// Double-clicking the title bar hands the popup back to automatic
/// placement, and that is a decision the file has to hear: the next launch
/// must not return the position the trader just gave up.
#[test]
fn giving_the_placement_back_forgets_the_point_and_owes_one_write() {
    let mut inspector = State::default();
    inspector.place_by_hand([120.0, 90.0]);
    inspector.reset_automatic(Some([40.0, 60.0]));
    assert!(!inspector.moved, "automatic placement is back in charge");
    assert_eq!(
        inspector.pos,
        Some([40.0, 60.0]),
        "drawn where the rule puts it"
    );
    assert_eq!(
        inspector.remembered_position(),
        None,
        "and the file forgets the discarded point"
    );
    assert!(inspector.take_position_dirty(), "the write is owed");
    assert!(!inspector.take_position_dirty(), "exactly once");
}
