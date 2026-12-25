use super::*;

#[test]
fn moving_a_selected_drawing_preserves_its_shape() {
    let mut drawings = Drawings::default();
    let rectangle = tool("rectangle");
    drawings.place(rectangle, ChartPoint::at(1.0, 100.0));
    drawings.place(rectangle, ChartPoint::at(3.0, 110.0));
    drawings.translate_selected(2.0, -5.0);
    assert_eq!(
        drawings.items()[0].points,
        [ChartPoint::at(3.0, 95.0), ChartPoint::at(5.0, 105.0)]
    );
}

#[test]
fn moving_one_anchor_does_not_move_the_other_points() {
    let mut drawings = Drawings::default();
    let rectangle = tool("rectangle");
    drawings.place(rectangle, ChartPoint::at(1.0, 100.0));
    drawings.place(rectangle, ChartPoint::at(3.0, 110.0));
    let opposite = drawings.items()[0].points[1];
    let replacement = ChartPoint::at(0.5, 95.0);

    assert!(drawings.move_anchor(0, 0, replacement));

    assert_eq!(drawings.items()[0].points[0], replacement);
    assert_eq!(drawings.items()[0].points[1], opposite);
    assert!(!drawings.move_anchor(5, 0, replacement));
    assert!(!drawings.move_anchor(0, 5, replacement));
}

#[test]
fn deleting_the_selected_drawing_clears_both_object_and_selection() {
    let mut drawings = Drawings::default();
    let line = tool("horizontal-line");
    assert!(drawings.place(line, ChartPoint::at(1.0, 100.0)));
    assert_eq!(drawings.selected(), Some(0));

    assert_eq!(drawings.delete_selected(false), DeleteOutcome::Deleted);

    assert!(drawings.items().is_empty());
    assert_eq!(drawings.selected(), None);
}

/// The id is identity where the index is only position: reorders and
/// deletes move objects around the `Vec`, and the id keeps naming the
/// same object through all of it.
#[test]
fn ids_survive_reorder_and_delete_where_indices_do_not() {
    let mut drawings = Drawings::default();
    let line = tool("horizontal-line");
    for price in [100.0, 110.0, 120.0] {
        drawings.place(line, ChartPoint::at(1.0, price));
    }
    let second = drawings.items()[1].id;
    assert_eq!(drawings.index_of(second), Some(1));

    drawings.bring_to_front(0);
    drawings.select(Some(drawings.index_of(drawings.items()[0].id).unwrap()));
    assert_eq!(
        drawings.index_of(second),
        Some(0),
        "the reorder moved it; the id still finds it"
    );

    drawings.select(drawings.index_of(second));
    drawings.delete_selected(false);
    assert_eq!(
        drawings.index_of(second),
        None,
        "deleted is gone, not renumbered"
    );
}

#[test]
fn an_undone_delete_restores_the_object_under_its_old_id() {
    let mut drawings = Drawings::default();
    drawings.place(tool("horizontal-line"), ChartPoint::at(1.0, 100.0));
    let id = drawings.items()[0].id;
    drawings.delete_selected(false);
    assert_eq!(drawings.index_of(id), None);
    drawings.undo();
    assert_eq!(
        drawings.index_of(id),
        Some(0),
        "an undo restores identity, not a lookalike"
    );

    // And a fresh object after the undo still gets an id never seen
    // before — the counter does not rewind with the history.
    drawings.place(tool("horizontal-line"), ChartPoint::at(2.0, 105.0));
    assert!(drawings.items()[1].id > id);
}

#[test]
fn a_duplicate_is_a_new_object_with_a_name_of_its_own() {
    let mut drawings = Drawings::default();
    drawings.place(tool("horizontal-line"), ChartPoint::at(1.0, 100.0));
    drawings.rename_at(0, "congestão 108k");
    // These assert on the store, not on what rode across.
    let _ = drawings.duplicate_selected(2.0);
    let [original, copy] = drawings.items() else {
        panic!("one original and one copy");
    };
    assert_ne!(original.id, copy.id);
    assert_eq!(original.name.as_deref(), Some("congestão 108k"));
    assert_eq!(copy.name.as_deref(), Some("line-2"));
}

#[test]
fn rename_is_one_undo_step_and_whitespace_gives_a_generated_name() {
    let mut drawings = Drawings::default();
    let line = tool("horizontal-line");
    drawings.place(line, ChartPoint::at(1.0, 100.0));
    assert_eq!(
        drawings.items()[0].display_label(0),
        "line-1",
        "a placed mark is named"
    );

    drawings.rename_at(0, "  zona de venda  ");
    assert_eq!(drawings.items()[0].name.as_deref(), Some("zona de venda"));
    assert_eq!(drawings.items()[0].display_label(0), "zona de venda");

    drawings.rename_at(0, "   ");
    assert_eq!(
        drawings.items()[0].name.as_deref(),
        Some("line-2"),
        "whitespace takes the next generated name"
    );

    drawings.undo();
    assert_eq!(drawings.items()[0].name.as_deref(), Some("zona de venda"));
    drawings.undo();
    assert_eq!(drawings.items()[0].name.as_deref(), Some("line-1"));
}

#[test]
fn a_locked_drawing_ignores_geometry_edits_until_unlocked() {
    let mut drawings = Drawings::default();
    drawings.place(tool("horizontal-line"), ChartPoint::at(2.0, 100.0));
    drawings.set_selected_locked(true);

    drawings.translate_selected(3.0, 5.0);
    assert!(!drawings.move_anchor(0, 0, ChartPoint::at(9.0, 50.0)));
    assert_eq!(
        drawings.items()[0].points[0],
        ChartPoint::at(2.0, 100.0),
        "locked geometry must not move"
    );

    drawings.set_selected_locked(false);
    drawings.translate_selected(3.0, 5.0);
    assert_eq!(drawings.items()[0].points[0], ChartPoint::at(5.0, 105.0));
}

#[test]
fn deleting_a_locked_drawing_requires_explicit_force() {
    let mut drawings = Drawings::default();
    drawings.place(tool("horizontal-line"), ChartPoint::at(1.0, 100.0));
    drawings.set_selected_locked(true);

    assert_eq!(
        drawings.delete_selected(false),
        DeleteOutcome::NeedsConfirmation
    );
    assert_eq!(drawings.items().len(), 1, "unforced delete must not land");

    assert_eq!(drawings.delete_selected(true), DeleteOutcome::Deleted);
    assert!(drawings.items().is_empty());

    assert!(drawings.undo(), "a forced delete is still undoable");
    assert_eq!(drawings.items().len(), 1);
    assert!(drawings.items()[0].locked, "undo restores the lock too");
}

/// Placing a drawing releases hide-all (audit M8): the finished object
/// must land on screen, never silently invisible behind the rail's eye —
/// and undo restores the hidden state along with the store.
#[test]
fn placing_a_drawing_releases_hide_all() {
    let mut drawings = Drawings::default();
    drawings.set_all_hidden(true);
    drawings.place(tool("horizontal-line"), ChartPoint::at(1.0, 100.0));
    assert!(!drawings.all_hidden(), "the new mark is visible");
    assert!(drawings.undo(), "placement is one undoable step");
    assert!(drawings.items().is_empty());
    assert!(
        drawings.all_hidden(),
        "undoing the placement restores hide-all too"
    );
}

/// Delete-all is one command, one undo entry, locked objects included —
/// the caller's count-bearing confirmation is the gate, not the lock.
#[test]
fn delete_all_takes_everything_in_one_undoable_step() {
    let mut drawings = Drawings::default();
    assert_eq!(drawings.delete_all(), 0, "an empty store deletes nothing");
    drawings.place(tool("horizontal-line"), ChartPoint::at(1.0, 100.0));
    drawings.set_selected_locked(true);
    drawings.place(tool("horizontal-line"), ChartPoint::at(2.0, 105.0));
    let undo_before = drawings.undo_depth();

    assert_eq!(drawings.delete_all(), 2, "locked and unlocked both go");
    assert!(drawings.items().is_empty());
    assert_eq!(
        drawings.undo_depth(),
        undo_before + 1,
        "one command, one entry"
    );
    assert!(drawings.undo(), "and it comes back whole");
    assert_eq!(drawings.items().len(), 2);
    assert!(
        drawings.items().iter().any(|drawing| drawing.locked),
        "the lock survives the round trip"
    );
}

#[test]
fn creating_dragging_and_deleting_are_one_undo_entry_each() {
    let mut drawings = Drawings::default();
    let rectangle = tool("rectangle");
    // Creation: two anchors, one entry.
    drawings.place(rectangle, ChartPoint::at(1.0, 100.0));
    drawings.place(rectangle, ChartPoint::at(3.0, 110.0));
    assert_eq!(drawings.undo_depth(), 1);

    // One drag over many frames: one entry.
    drawings.begin_gesture();
    for _ in 0..5 {
        drawings.translate_selected(0.5, 1.0);
    }
    drawings.commit_gesture();
    assert_eq!(drawings.undo_depth(), 2);

    // A gesture that changes nothing records nothing.
    drawings.begin_gesture();
    drawings.commit_gesture();
    assert_eq!(drawings.undo_depth(), 2);

    drawings.delete_selected(false);
    assert_eq!(drawings.undo_depth(), 3);

    assert!(drawings.undo(), "undo the delete");
    assert_eq!(drawings.items().len(), 1);
    assert!(drawings.undo(), "undo the drag");
    assert_eq!(drawings.items()[0].points[0], ChartPoint::at(1.0, 100.0));
    assert!(drawings.undo(), "undo the creation");
    assert!(drawings.items().is_empty());
    assert!(!drawings.undo(), "history is exhausted");
}

#[test]
fn redo_replays_an_undone_edit_until_a_new_command_clears_it() {
    let mut drawings = Drawings::default();
    drawings.place(tool("horizontal-line"), ChartPoint::at(1.0, 100.0));
    drawings.undo();
    assert!(drawings.items().is_empty());
    assert!(drawings.redo());
    assert_eq!(drawings.items().len(), 1);

    drawings.undo();
    drawings.place(tool("horizontal-line"), ChartPoint::at(4.0, 90.0));
    assert!(!drawings.redo(), "a new command clears the redo stack");
}

#[test]
fn hide_all_is_a_layer_over_each_drawings_own_eye() {
    let mut drawings = Drawings::default();
    for price in [100.0, 105.0] {
        drawings.place(tool("horizontal-line"), ChartPoint::at(1.0, price));
    }
    drawings.select(Some(0));
    drawings.set_selected_hidden(true);
    assert!(!drawings.is_visible(0));
    assert!(drawings.is_visible(1));

    drawings.set_all_hidden(true);
    assert!(!drawings.is_visible(0));
    assert!(!drawings.is_visible(1));

    drawings.set_all_hidden(false);
    assert!(
        !drawings.is_visible(0),
        "show-all must preserve the individual eye"
    );
    assert!(drawings.is_visible(1));

    drawings.select(Some(0));
    drawings.set_selected_hidden(false);
    assert!(drawings.is_visible(0));
}

#[test]
fn duplicate_lands_offset_unlocked_and_selected_as_one_entry() {
    let mut drawings = Drawings::default();
    drawings.place(tool("horizontal-line"), ChartPoint::at(4.0, 100.0));
    drawings.set_selected_locked(true);
    let depth = drawings.undo_depth();

    // These assert on the store, not on what rode across.
    let _ = drawings.duplicate_selected(2.0);

    assert_eq!(drawings.items().len(), 2);
    assert_eq!(drawings.selected(), Some(1), "the copy becomes selected");
    assert_eq!(drawings.items()[1].points[0].bar, 6.0, "the copy is offset");
    assert!(
        !drawings.items()[1].locked,
        "a copy starts unlocked even when the source was locked"
    );
    assert_eq!(drawings.undo_depth(), depth + 1);
    drawings.undo();
    assert_eq!(drawings.items().len(), 1);
}

#[test]
fn lock_all_is_one_reversible_undo_entry_and_never_deletes() {
    let mut drawings = Drawings::default();
    for price in [100.0, 105.0] {
        drawings.place(tool("horizontal-line"), ChartPoint::at(1.0, price));
    }
    let depth_before = drawings.undo_depth();

    drawings.set_all_locked(true);
    assert!(drawings.all_locked());
    assert_eq!(drawings.items().len(), 2);
    assert_eq!(drawings.undo_depth(), depth_before + 1);

    assert!(drawings.undo());
    assert!(!drawings.all_locked(), "undo releases the bulk lock");
    assert_eq!(drawings.items().len(), 2);
}

#[test]
fn undo_snapshots_shift_with_prepended_history() {
    let mut drawings = Drawings::default();
    drawings.place(tool("horizontal-line"), ChartPoint::at(2.0, 100.0));
    drawings.begin_gesture();
    drawings.translate_selected(1.0, 0.0);
    drawings.commit_gesture();

    drawings.shift_bars(3);
    assert_eq!(drawings.items()[0].points[0].bar, 6.0);

    drawings.undo();
    assert_eq!(
        drawings.items()[0].points[0].bar,
        5.0,
        "the undone position must sit on the shifted bars, not the stale ones"
    );
}
