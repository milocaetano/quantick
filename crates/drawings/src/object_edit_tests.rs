//! One drawing's edits by id, and the pane-wide show all / unlock all: each
//! moves once as one undo step, a repeat records nothing, and an id this
//! chart does not show is refused.
use crate::{
    ChartPoint, DrawingId, DrawingScope, DrawingTool, Drawings, EditRefusal, ObjectEdit, PaneEdit,
};
use quantick_workspace::layout_document::LayoutId;

const LEVELS: LayoutId = LayoutId(1);
const FLOWS: LayoutId = LayoutId(2);

/// A store on the `LEVELS` layout holding two dated horizontal lines.
fn two_levels() -> Drawings<DrawingTool> {
    let mut drawings = Drawings::default();
    drawings.set_live_layouts([LEVELS, FLOWS]);
    drawings.set_layout(Some(LEVELS));
    let line = DrawingTool::by_id("horizontal-line").expect("a registered tool");
    for (bar, price) in [(2.0, 90.0), (3.0, 80.0)] {
        let time = Some(1_700_000_000_000 + bar as i64 * 60_000);
        assert!(drawings.place(line, ChartPoint::at_time(bar, price, time)));
    }
    drawings
}

/// Turn the first mark on all timeframes, as the trader's pick does.
fn first_on_all_timeframes(drawings: &mut Drawings<DrawingTool>) -> DrawingId {
    let before = drawings.items()[0].clone();
    drawings.items_mut()[0].set_scope(DrawingScope::AllCharts);
    drawings.record_edit_of(0, before);
    drawings.items()[0].id
}

#[test]
fn each_edit_moves_once_and_a_repeat_records_no_undo() {
    let rows = [
        ("rename", ObjectEdit::Rename("Key level".to_owned()), 0),
        ("lock", ObjectEdit::SetLocked(true), 0),
        ("hide", ObjectEdit::SetHidden(true), 0),
        ("front", ObjectEdit::BringToFront, 0),
        ("unlock", ObjectEdit::SetLocked(false), 0),
        ("show", ObjectEdit::SetHidden(false), 0),
    ];
    for (row, edit, index) in rows {
        let mut drawings = two_levels();
        if matches!(edit, ObjectEdit::SetLocked(false)) {
            drawings.set_locked_at(index, true);
        }
        if matches!(edit, ObjectEdit::SetHidden(false)) {
            drawings.set_hidden_at(index, true);
        }
        let id = drawings.items()[index].id;
        let depth = drawings.undo_depth();
        assert_eq!(edit.apply(&mut drawings, id), Ok(true), "{row}: moves");
        assert_eq!(drawings.undo_depth(), depth + 1, "{row}: one undo step");
        assert_eq!(edit.apply(&mut drawings, id), Ok(false), "{row}: repeat");
        assert_eq!(drawings.undo_depth(), depth + 1, "{row}: no step");
        let after = &drawings.items()[drawings.index_of(id).unwrap()];
        match edit {
            ObjectEdit::Rename(name) => assert_eq!(after.name.as_deref(), Some(&*name), "{row}"),
            ObjectEdit::SetLocked(locked) => assert_eq!(after.locked, locked, "{row}"),
            ObjectEdit::SetHidden(hidden) => assert_eq!(after.hidden, hidden, "{row}"),
            ObjectEdit::BringToFront => {
                assert_eq!(drawings.items().last().unwrap().id, id, "{row}: topmost");
            }
        }
    }
}

#[test]
fn an_id_this_chart_does_not_show_is_refused() {
    let mut drawings = two_levels();
    let kept = first_on_all_timeframes(&mut drawings);
    drawings.set_layout(Some(FLOWS));
    for (row, id) in [
        ("unknown", DrawingId(999)),
        ("kept to another layout", kept),
    ] {
        for edit in [ObjectEdit::SetHidden(true), ObjectEdit::BringToFront] {
            let refused = edit.apply(&mut drawings, id);
            assert_eq!(refused, Err(EditRefusal::Unknown), "{row} {edit:?}");
        }
    }
    assert!(drawings.items().iter().all(|mark| !mark.hidden));
}

/// A mark another layout lends this chart through "All windows" is that
/// layout's to lock, as [`Drawings::set_all_locked`] leaves it; hiding it here
/// stays reachable.
#[test]
fn locking_a_mark_another_layout_lends_is_refused() {
    let mut drawings = two_levels();
    let lent = first_on_all_timeframes(&mut drawings);
    assert!(drawings.set_all_windows_at(0, true));
    drawings.set_layout(Some(FLOWS));
    assert!(drawings.shown_index_of(lent).is_some(), "it shows here");
    let refused = ObjectEdit::SetLocked(true).apply(&mut drawings, lent);
    assert_eq!(refused, Err(EditRefusal::NotOwned));
    assert!(!drawings.items()[0].locked);
    assert_eq!(
        ObjectEdit::SetHidden(true).apply(&mut drawings, lent),
        Ok(true)
    );
}

#[test]
fn show_all_and_unlock_all_move_once_and_a_repeat_records_no_undo() {
    for edit in [PaneEdit::ShowAll, PaneEdit::UnlockAll] {
        let mut drawings = two_levels();
        drawings.set_all_hidden(true);
        drawings.set_all_locked(true);
        let depth = drawings.undo_depth();
        assert!(edit.apply(&mut drawings), "{edit:?}: moves");
        assert_eq!(drawings.undo_depth(), depth + 1, "{edit:?}: one undo step");
        assert!(!edit.apply(&mut drawings), "{edit:?}: repeat");
        assert_eq!(drawings.undo_depth(), depth + 1, "{edit:?}: no step");
        match edit {
            PaneEdit::ShowAll => assert!(!drawings.all_hidden() && drawings.all_locked()),
            PaneEdit::UnlockAll => {
                assert!(drawings.all_hidden(), "the layer stays hidden");
                assert!(drawings.items().iter().all(|mark| !mark.locked));
            }
        }
    }
}
