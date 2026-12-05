//! Promoting a drawing to an alert target, over the fake desk of
//! `layout_ops_tests`: the refusals, the key and the order of the writes.

use super::*;
use crate::scratch::ScratchDir;
use quantick_drawings::ChartPoint;
use quantick_workspace::drawing_identity;

/// Panes A and B of tab 1 and C of tab 2, each on its market's marks, and
/// the selector of a dated horizontal line on A.
fn alert_desk() -> (Desk, DrawingSelector) {
    let mut desk = Desk::new(&[A, B, C]);
    for (at, symbol) in [(A, "BTCUSDT"), (B, "BTCUSDT"), (C, "ETHUSDT")] {
        let pane = desk.pane_mut(at);
        pane.key = Some(DrawingKey::of_pane("binance", symbol.to_owned(), None));
        pane.layout.drawings_key = pane.key.clone();
    }
    let tool = quantick_drawings::DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == "horizontal-line")
        .expect("a horizontal line");
    let drawings = &mut desk.pane_mut(A).drawings;
    assert!(drawings.place(tool, ChartPoint::at_time(0.0, 10.0, Some(1000))));
    let drawing_id = drawings.items()[0].id.0;
    let selector = DrawingSelector {
        tab_id: 1,
        pane_id: 10,
        drawing_id,
    };
    (desk, selector)
}

fn btc() -> DrawingKey {
    DrawingKey::of_pane("binance", "BTCUSDT".to_owned(), None)
}

/// Each refusal, and the key a promotion is stored under.
#[test]
fn an_alert_source_is_refused_unless_its_pane_is_current_and_quiet() {
    type Edit = fn(&mut Desk, &mut DrawingSelector);
    let rows: [(&str, Edit, Result<DrawingKey, TargetResolveError>); 9] = [
        ("a quiet line", |_, _| {}, Ok(btc())),
        (
            "another tab",
            |_, sel| sel.tab_id = 2,
            Err(TargetResolveError::Missing),
        ),
        (
            "no such pane",
            |_, sel| sel.pane_id = 99,
            Err(TargetResolveError::Missing),
        ),
        (
            "no key",
            |desk, _| desk.pane_mut(A).key = None,
            Err(TargetResolveError::Missing),
        ),
        (
            "marks of another market",
            |desk, _| desk.pane_mut(A).layout.drawings_key = desk.pane(C).key.clone(),
            Err(TargetResolveError::SourceChanged),
        ),
        (
            "a gesture on the pane",
            |desk, _| desk.pane_mut(A).facts.gesture_in_flight = true,
            Err(TargetResolveError::Busy),
        ),
        (
            "a gesture on a mirror",
            |desk, _| desk.pane_mut(B).facts.gesture_in_flight = true,
            Err(TargetResolveError::Busy),
        ),
        (
            "a gesture on another market",
            |desk, _| desk.pane_mut(C).facts.gesture_in_flight = true,
            Ok(btc()),
        ),
        (
            "a drawing it does not show",
            |_, sel| sel.drawing_id += 1,
            Err(TargetResolveError::Missing),
        ),
    ];
    for (row, edit, expected) in rows {
        let (mut desk, mut selector) = alert_desk();
        edit(&mut desk, &mut selector);
        let source = alert_source(&desk, selector).map(|source| source.key);
        assert_eq!(source, expected, "{row}");
    }
}

/// A line shown on every timeframe is stored under its market's
/// all-timeframes key, and keeps the identity it already carries.
#[test]
fn an_all_timeframes_line_is_keyed_for_every_timeframe() {
    let (mut desk, selector) = alert_desk();
    let key = btc().all_timeframes_key();
    let held = drawing_identity::issue("w", &key, selector.drawing_id, "e").expect("issued");
    let line = &mut desk.pane_mut(A).drawings.items_mut()[0];
    line.set_all_timeframes(true);
    line.durable_identity = Some(held.clone());
    let source = alert_source(&desk, selector).expect("promotable");
    assert_eq!((source.key, source.existing), (key, Some(held)));
}

fn no_entropy(_: &mut [u8]) -> Result<(), ()> {
    Err(())
}

/// What the identity step refuses, before anything is stamped or committed.
#[test]
fn an_identity_that_cannot_be_issued_or_named_once_is_refused() {
    type Edit = fn(&mut Desk);
    let rows: [(&str, Edit, TargetResolveError); 2] = [
        ("no entropy", |_| {}, TargetResolveError::Unavailable),
        (
            "an identity from another market",
            |desk| {
                let eth = desk.pane(C).key.clone().expect("keyed");
                let foreign = drawing_identity::issue("w", &eth, 1, "e").expect("issued");
                desk.pane_mut(A).drawings.items_mut()[0].durable_identity = Some(foreign);
            },
            TargetResolveError::SourceChanged,
        ),
    ];
    let dir = ScratchDir::new("alert-target-refusals");
    let book = WorkspaceBookStore::open_at(dir.join("workspaces.toml"));
    for (row, edit, expected) in rows {
        let (mut desk, selector) = alert_desk();
        edit(&mut desk);
        let before = desk.pane(A).drawings.items()[0].durable_identity.clone();
        let resolved = resolve_alert_target(&mut desk, &book, selector, no_entropy, Instant::now());
        assert_eq!(resolved, Err(expected), "{row}");
        assert_eq!(desk.calls, [Call::Persist], "{row}: only the first write");
        let after = &desk.pane(A).drawings.items()[0].durable_identity;
        assert_eq!(after, &before, "{row}: nothing stamped");
    }
}

/// Two drawings answering to one id name no single target.
#[test]
fn a_selector_naming_two_drawings_is_ambiguous() {
    let (mut desk, selector) = alert_desk();
    let drawings = &mut desk.pane_mut(A).drawings;
    let copy = drawings.items()[0].clone();
    let _ = drawings.paste(&copy, 1.0);
    drawings.items_mut()[1].id = copy.id;
    let dir = ScratchDir::new("alert-target-ambiguous");
    let book = WorkspaceBookStore::open_at(dir.join("workspaces.toml"));
    let entropy = |bytes: &mut [u8]| {
        bytes.fill(7);
        Ok(())
    };
    let resolved = resolve_alert_target(&mut desk, &book, selector, entropy, Instant::now());
    assert_eq!(resolved, Err(TargetResolveError::Ambiguous));
}

/// The identity is stamped on the pane between two writes of the panes'
/// drawings, and a store that cannot be written refuses the commit.
#[test]
fn the_identity_is_stamped_between_two_writes_before_the_commit() {
    let (mut desk, selector) = alert_desk();
    desk.store.market_mut().set_blocked(true);
    let dir = ScratchDir::new("alert-target-commit");
    let book = WorkspaceBookStore::open_at(dir.join("workspaces.toml"));
    let entropy = |bytes: &mut [u8]| {
        bytes.fill(7);
        Ok(())
    };
    let resolved = resolve_alert_target(&mut desk, &book, selector, entropy, Instant::now());
    assert!(
        matches!(resolved, Err(TargetResolveError::WriteFailed(_))),
        "{resolved:?}"
    );
    assert_eq!(desk.calls, [Call::Persist, Call::Persist]);
    let stamped = desk.pane(A).drawings.items()[0].durable_identity.clone();
    let stamped = stamped.expect("stamped before the commit");
    assert!(drawing_identity::belongs_to(&stamped, &btc()));
}
