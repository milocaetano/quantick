use super::*;

#[test]
fn a_pending_dialog_answers_by_what_its_thread_sent_then_reads_lost() {
    let chosen = PathBuf::from("chosen");
    for (row, answer, expected) in [
        ("cancelled", Some(None), DialogAnswer::Cancelled),
        (
            "chosen",
            Some(Some(chosen.clone())),
            DialogAnswer::Chosen(chosen),
        ),
        ("lost", None, DialogAnswer::Lost),
    ] {
        let (sender, pending) = PendingDialog::channel();
        assert_eq!(pending.poll(), None, "{row}: before");
        if let Some(answer) = answer {
            sender.send(answer).unwrap();
        }
        drop(sender);
        assert_eq!(pending.poll(), Some(expected), "{row}: the answer");
        assert_eq!(pending.poll(), Some(DialogAnswer::Lost), "{row}: after");
    }
}

#[test]
fn a_slot_yields_its_intent_with_the_answer_once_then_empties() {
    let mut slot = DialogSlot::default();
    assert_eq!(slot.poll(), None, "an empty slot");
    let (sender, dialog) = PendingDialog::channel();
    slot.hold("import", dialog);
    assert!(slot.is_open());
    assert_eq!(slot.poll(), None, "still open");
    assert!(slot.is_open(), "an open dialog stays held");
    sender.send(None).unwrap();
    assert_eq!(slot.poll(), Some(("import", DialogAnswer::Cancelled)));
    assert!(!slot.is_open(), "the answer empties the slot");
    assert_eq!(slot.poll(), None, "the answer comes once");
}

#[test]
fn a_slot_refuses_to_open_over_an_open_dialog() {
    let mut slot = DialogSlot::default();
    let (sender, dialog) = PendingDialog::channel();
    slot.hold("first", dialog);
    slot.open(
        "second",
        DialogRequest {
            thread: "quantick-test-dialog",
            title: "never shown",
            kind: DialogKind::PickFolder,
            filter: None,
            start_dir: None,
            file_name: None,
        },
    );
    sender.send(None).unwrap();
    assert_eq!(slot.poll(), Some(("first", DialogAnswer::Cancelled)));
}
