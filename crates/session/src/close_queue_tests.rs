use super::*;

fn question(tab: u64) -> CloseQuestion {
    CloseQuestion {
        tab,
        symbol: format!("T{tab}"),
        workspace: "Scalp".to_owned(),
        changes: vec!["RSI".to_owned()],
        saving: SaveEffects::default(),
        followers: Vec::new(),
    }
}

fn edits_of(name: &str, refusal: Option<String>) -> ScriptQuestion {
    ScriptQuestion {
        name: name.to_owned(),
        at_stake: vec!["It has 1 error.".to_owned()],
        refusal,
    }
}

/// Run the queue to its next wait, as the caller does, answering `held`
/// tabs as pending and no script edits. Answers the settled steps.
fn drive(queue: &mut CloseQueue, held: &[u64]) -> (Vec<(u64, Option<bool>)>, CloseStep) {
    drive_with(queue, held, None)
}

/// [`drive`], the script panel holding unsaved edits of `script`.
fn drive_with(
    queue: &mut CloseQueue,
    held: &[u64],
    script: Option<&str>,
) -> (Vec<(u64, Option<bool>)>, CloseStep) {
    let mut settled = Vec::new();
    loop {
        match queue.next(|tab| held.contains(&tab).then(|| question(tab))) {
            CloseStep::Settle { tab, save, .. } => settled.push((tab, save)),
            CloseStep::ReadScript => queue.script_read(script.map(|name| edits_of(name, None))),
            stop => return (settled, stop),
        }
    }
}

#[test]
fn a_single_tab_with_edits_asks_and_save_settles_it() {
    let mut queue = CloseQueue::default();
    assert!(queue.request(CloseScope::Tabs, [7]));
    assert_eq!(drive(&mut queue, &[7]), (vec![], CloseStep::Ask));
    assert_eq!(queue.question().map(|asked| asked.tab), Some(7));
    queue.answer(CloseAnswer::Save);
    let settled = drive(&mut queue, &[7]);
    assert_eq!(settled.0, vec![(7, Some(true))]);
    assert_eq!(settled.1, CloseStep::Done(CloseScope::Tabs));
    assert!(!queue.take_exit(), "a tab close never exits");
    assert_eq!(queue.next(|_| None), CloseStep::Idle);
}

#[test]
fn a_window_asks_once_per_pending_tab_in_order() {
    let mut queue = CloseQueue::default();
    queue.request(CloseScope::Tabs, [1, 2, 3, 4]);
    let first = drive(&mut queue, &[2, 4]);
    assert_eq!(first, (vec![(1, None)], CloseStep::Ask));
    assert_eq!(queue.question().map(|asked| asked.tab), Some(2));
    queue.answer(CloseAnswer::CloseWithoutSaving);
    let second = drive(&mut queue, &[2, 4]);
    assert_eq!(second, (vec![(2, Some(false)), (3, None)], CloseStep::Ask));
    assert_eq!(queue.question().map(|asked| asked.tab), Some(4));
    queue.answer(CloseAnswer::Save);
    let last = drive(&mut queue, &[2, 4]);
    assert_eq!(last.0, vec![(4, Some(true))]);
    assert_eq!(last.1, CloseStep::Done(CloseScope::Tabs));
}

#[test]
fn cancel_aborts_the_rest_of_the_request() {
    let mut queue = CloseQueue::default();
    queue.request(CloseScope::Tabs, [1, 2, 3]);
    assert_eq!(drive(&mut queue, &[1, 2]).1, CloseStep::Ask);
    queue.answer(CloseAnswer::Save);
    assert_eq!(drive(&mut queue, &[1, 2]).0, vec![(1, Some(true))]);
    queue.answer(CloseAnswer::Cancel);
    assert_eq!(drive(&mut queue, &[1, 2]), (vec![], CloseStep::Idle));
    assert!(queue.question().is_none());
    assert!(
        queue.request(CloseScope::Tabs, [3]),
        "the next close starts"
    );
}

/// An exit settles nothing until every tab is answered: a Cancel on the
/// second leaves the first's Close without saving unapplied.
#[test]
fn an_exit_cancelled_late_settles_nothing() {
    let mut queue = CloseQueue::default();
    queue.request(CloseScope::App, [1, 2, 3]);
    assert_eq!(drive(&mut queue, &[1, 2]), (vec![], CloseStep::Ask));
    queue.answer(CloseAnswer::CloseWithoutSaving);
    assert_eq!(drive(&mut queue, &[1, 2]), (vec![], CloseStep::Ask));
    queue.answer(CloseAnswer::Cancel);
    assert_eq!(drive(&mut queue, &[1, 2]), (vec![], CloseStep::Idle));
    assert!(!queue.take_exit(), "a cancelled exit keeps the app open");
}

/// An answered exit settles the saves and the quiet tabs first, in strip
/// order, and the discards last.
#[test]
fn an_answered_exit_settles_saves_before_discards() {
    let mut queue = CloseQueue::default();
    queue.request(CloseScope::App, [1, 2, 3]);
    drive(&mut queue, &[1, 2]);
    queue.answer(CloseAnswer::CloseWithoutSaving);
    drive(&mut queue, &[1, 2]);
    queue.answer(CloseAnswer::Save);
    let settled = drive(&mut queue, &[1, 2]);
    assert_eq!(
        settled.0,
        vec![(2, Some(true)), (3, None), (1, Some(false))]
    );
    assert_eq!(settled.1, CloseStep::Done(CloseScope::App));
    assert!(queue.take_exit());
}

#[test]
fn nothing_pending_never_asks_and_an_exit_settles_every_tab() {
    let mut queue = CloseQueue::default();
    queue.request(CloseScope::App, [1, 2]);
    let all = drive(&mut queue, &[]);
    assert_eq!(all.0, vec![(1, None), (2, None)], "each tab flushes");
    assert_eq!(all.1, CloseStep::Done(CloseScope::App));
    assert!(queue.take_exit());
    assert!(!queue.take_exit(), "the exit is taken once");
}

#[test]
fn a_second_close_waits_for_the_first() {
    let mut queue = CloseQueue::default();
    queue.request(CloseScope::Tabs, [1]);
    assert_eq!(drive(&mut queue, &[1]).1, CloseStep::Ask);
    assert!(!queue.request(CloseScope::App, [1, 2]));
    queue.answer(CloseAnswer::Save);
    queue.abort();
    assert_eq!(queue.next(|_| None), CloseStep::Idle);
}

/// Every tab is asked about first, then the script, and no tab settles before
/// its save went through; a refused save asks again with the reason.
#[test]
fn an_exit_saves_the_script_before_any_tab_settles() {
    let mut queue = CloseQueue::default();
    queue.request(CloseScope::App, [1, 2]);
    assert_eq!(drive(&mut queue, &[1]), (vec![], CloseStep::Ask));
    assert!(queue.question().is_some() && queue.script_question().is_none());
    queue.answer(CloseAnswer::Save);
    assert_eq!(
        drive_with(&mut queue, &[1], Some("line.js")),
        (vec![], CloseStep::Ask)
    );
    assert!(queue.question().is_none());
    for refusal in [None, Some("line 2 throws".to_owned())] {
        let asked = edits_of("line.js", refusal);
        assert_eq!(queue.script_question(), Some(&asked));
        queue.answer(CloseAnswer::Save);
        assert_eq!(drive(&mut queue, &[1]), (vec![], CloseStep::SaveScript));
        assert!(queue.owes_script_save() && queue.script_question().is_none());
        queue.answer(CloseAnswer::Cancel);
        assert!(queue.owes_script_save(), "no question is up");
        if asked.refusal.is_none() {
            queue.script_saved(Some("line 2 throws".into()));
            assert_eq!(drive(&mut queue, &[1]), (vec![], CloseStep::Ask));
        }
    }
    queue.script_saved(None);
    let done = (
        vec![(1, Some(true)), (2, None)],
        CloseStep::Done(CloseScope::App),
    );
    assert_eq!(drive(&mut queue, &[1]), done);
    assert!(queue.take_exit());
}

#[test]
fn a_script_s_edits_are_let_go_or_kept_with_the_app() {
    for (answer, exits) in [
        (CloseAnswer::CloseWithoutSaving, true),
        (CloseAnswer::Cancel, false),
    ] {
        let mut queue = CloseQueue::default();
        queue.request(CloseScope::App, [1]);
        assert_eq!(
            drive_with(&mut queue, &[], Some("line.js")).1,
            CloseStep::Ask
        );
        queue.answer(answer);
        drive_with(&mut queue, &[], Some("line.js"));
        assert_eq!((queue.take_exit(), queue.scope()), (exits, None));
    }
    let mut queue = CloseQueue::default();
    queue.request(CloseScope::Tabs, [1]);
    let done = CloseStep::Done(CloseScope::Tabs);
    assert_eq!(
        drive_with(&mut queue, &[], Some("line.js")).1,
        done,
        "a tab's close leaves the script open"
    );
}

/// An exit with detached windows asks about them once, before any tab: Cancel
/// ends it with nothing settled, any other answer goes on to the tabs, whose
/// questions still come. A tab close is never asked about windows.
#[test]
fn an_exit_names_the_other_windows_before_it_asks_about_any_tab() {
    let named = vec!["Quantick - Market window 1".to_owned()];
    let mut queue = CloseQueue::default();
    queue.request(CloseScope::App, [1, 2]);
    queue.name_windows(named.clone());
    assert_eq!(drive(&mut queue, &[2]), (vec![], CloseStep::Ask));
    assert_eq!(queue.windows_question(), Some(named.as_slice()));
    queue.answer(CloseAnswer::Cancel);
    assert_eq!(queue.next(|_| None), CloseStep::Idle);
    assert!(!queue.take_exit());

    queue.request(CloseScope::App, [1, 2]);
    queue.name_windows(named.clone());
    drive(&mut queue, &[2]);
    queue.answer(CloseAnswer::CloseWithoutSaving);
    assert_eq!(drive(&mut queue, &[2]), (vec![], CloseStep::Ask));
    assert_eq!(queue.windows_question(), None);
    assert_eq!(queue.question().map(|asked| asked.tab), Some(2));

    let mut tabs = CloseQueue::default();
    tabs.request(CloseScope::Tabs, [1]);
    tabs.name_windows(named);
    assert_eq!(tabs.windows_question(), None);
}
