//! Every pane's drawings kept consistent with the market store, across the
//! desk: a pane whose market, bars or scope moved puts its marks away and
//! brings out the new key's; an edit is written once the gesture ends; the
//! other panes a write reaches follow it; a contract roll carries them.
//!
//! Contract: the host implements [`DeskPanes`] once over the panes it holds
//! and calls these functions with its [`LayoutStore`]; the decisions of when
//! and in what order panes go to the store, come out of it or follow one
//! another's writes are made here. Per pane, the work is [`PaneMarks`]'s.
//! The host tells the time (`now`), which stamps the store's change.
//!
//! Per-frame cost on a quiet desk: compares per pane, no allocation.

use crate::{DrawingTool, Drawings, PaneMarks, PaneSync};
use quantick_chart_interaction::pane::PaneSide;
use quantick_workspace::layout_document::LayoutId;
use quantick_workspace::layout_store::LayoutStore;
use quantick_workspace::market_settings::{DrawingKey, DrawingScope, PaneWrite};
use quantick_workspace::market_settings_store::MarketSettingsStore;
use quantick_workspace::pane_layout::PaneLayout;
use std::time::Instant;

#[cfg(test)]
#[path = "desk_tests.rs"]
mod desk_tests;

/// A pane by tab id and its place in the tab.
pub type PaneAt = (u64, PaneSide);

/// A pane read: its marks, its layout bookkeeping and the bars it is cut to now.
pub type PaneRead<'a, B> = (&'a Drawings<DrawingTool>, &'a PaneLayout<B>, B);

/// The panes of a desk, as the drawings sync reads and writes them. The host
/// owns the panes, the chrome editing them and how a pane re-anchors.
pub trait DeskPanes {
    /// The host's bar rule ([`PaneMarks::now`]).
    type Bars: Copy + PartialEq;

    /// Every pane there is, tab by tab, flow first.
    fn addresses(&self) -> impl Iterator<Item = PaneAt> + '_;
    fn pane(&self, at: PaneAt) -> Option<PaneRead<'_, Self::Bars>>;
    fn marks(&mut self, at: PaneAt) -> Option<PaneMarks<'_, Self::Bars>>;
    /// Every pane's marks in [`Self::addresses`] order.
    fn for_each_marks(&mut self, visit: impl FnMut(PaneMarks<'_, Self::Bars>));
    /// A drag, a draft or a gesture in flight on the pane.
    fn gesture_in_flight(&self, at: PaneAt) -> bool;
    /// End whatever off-canvas edit addresses the pane's marks by index,
    /// before they are swapped under it.
    fn leave_gestures(&mut self, at: PaneAt);
    /// Re-anchor what the pane took from the store, now or once it has bars.
    fn reanchor(&mut self, at: PaneAt);
    /// The `(feed, symbol)` a tab's panes show.
    fn shown_market(&self, tab: u64) -> Option<(&str, &str)>;
    /// Whether a strategy names one of the pane's marks: a re-cut keeps its key.
    fn watched_by_strategy(&self, at: PaneAt) -> bool;
    /// The workspace scope a tab's panes on strip `layout` draw in.
    fn drawing_scope(&self, tab: u64, layout: LayoutId) -> Option<DrawingScope>;
    /// The key the pane's drawings belong to now.
    fn drawing_key(&self, at: PaneAt, store: &LayoutStore) -> Option<DrawingKey>;
    /// Each tab's marks lent between its panes follow the store.
    fn follow_lent_marks(&mut self, store: &MarketSettingsStore);
}

/// Any pane whose drawings changed since they were last written, and is not
/// mid-gesture, has its set copied into the market store at the bars it is
/// cut to; the panes the write reaches follow it.
pub fn persist_changed<P: DeskPanes>(panes: &mut P, store: &mut LayoutStore, now: Instant) {
    follow_quiet_recuts(panes, store);
    refresh_twins(panes, store, None);
    let changed: Vec<PaneAt> = panes
        .addresses()
        .filter(|&at| {
            panes.pane(at).is_some_and(|(drawings, layout, _)| {
                layout.drawings_dirty(drawings.revision()) && !drawings.in_gesture()
            })
        })
        .collect();
    for at in changed {
        let Some(marks) = panes.marks(at) else {
            continue;
        };
        let Some((key, write)) = marks.persist(store.market_mut().settings_mut()) else {
            continue;
        };
        if write.merged {
            settle(panes, at);
        }
        if write.changed() {
            store.market_mut().mark_changed(now);
            refresh_twins(panes, store, Some((at, &key, write)));
        }
    }
}

/// Each frame before a write: each tab's lent marks, then
/// [`PaneMarks::follow_store`] on every pane.
fn follow_quiet_recuts<P: DeskPanes>(panes: &mut P, store: &LayoutStore) {
    panes.follow_lent_marks(store.market());
    let (market, session) = (store.market(), store.session());
    panes.for_each_marks(|marks| marks.follow_store(market, session));
}

/// Every other pane a write reaches ([`PaneWrite::reaches`]), or with none
/// every pane that waited one out, is brought to the store once it can take
/// it ([`PaneMarks::follow_write`]), or its next edit writes a stale set over
/// it. The selection crosses the rebuild by id.
fn refresh_twins<P: DeskPanes>(
    panes: &mut P,
    store: &mut LayoutStore,
    write: Option<(PaneAt, &DrawingKey, PaneWrite)>,
) {
    let writer = write.map(|(at, ..)| at);
    let twins: Vec<(PaneAt, bool)> = panes
        .addresses()
        .filter(|&at| {
            let behind = |layout: &PaneLayout<P::Bars>| layout.is_behind();
            match writer {
                Some(writer) => writer != at,
                None => panes.pane(at).is_some_and(|(_, layout, _)| behind(layout)),
            }
        })
        .map(|at| (at, panes.gesture_in_flight(at)))
        .collect();
    let reach = write.map(|(_, key, write)| (key, write));
    for (at, busy) in twins {
        let follow = panes
            .marks(at)
            .and_then(|marks| marks.follow_write(reach, busy));
        if let Some((key, sync)) = follow {
            panes.leave_gestures(at);
            adopt(panes, store, at, &key, sync);
        }
    }
}

/// A tab whose market moved out from under a pane, a chart cut to other bars
/// or a pane moved to another scope: the drawings go to the key they were
/// drawn on and the new key's come out. A roll inside one asset lands on the
/// same key. A re-cut of a pane a strategy watches keeps its key until the
/// strategy stops: it names one of these drawings, and a re-cut is no reason
/// to kill it. Moving the tab to another market still does.
pub fn follow_market_changes<P: DeskPanes>(panes: &mut P, store: &mut LayoutStore, now: Instant) {
    let session = store.session();
    let moved: Vec<PaneAt> = panes
        .addresses()
        .filter(|&at| {
            let (Some((_, layout, bars)), Some((feed, symbol))) =
                (panes.pane(at), panes.shown_market(at.0))
            else {
                return false;
            };
            let recut = (!panes.watched_by_strategy(at)).then_some(&bars);
            let scope = panes.drawing_scope(at.0, session.strip_layout_of(layout.layout_id()));
            layout.needs_rekey(feed, symbol, recut) || layout.needs_scope(scope)
        })
        .collect();
    for at in moved {
        panes.leave_gestures(at);
        let left = panes
            .pane(at)
            .and_then(|(_, layout, _)| layout.drawings_key.clone());
        let write = put_away(panes, store, at);
        bring_out(panes, store, at, now);
        if let Some(left) = left.filter(|_| write.changed()) {
            refresh_twins(panes, store, Some((at, &left, write)));
            store.market_mut().mark_changed(now);
        }
    }
}

/// Serialise what a pane holds into the store under the key it holds, and
/// empty the pane.
fn put_away<P: DeskPanes>(panes: &mut P, store: &mut LayoutStore, at: PaneAt) -> PaneWrite {
    let Some(marks) = panes.marks(at) else {
        return PaneWrite::default();
    };
    marks.put_away(store.market_mut().settings_mut())
}

/// Adopt the drawings of the pane's current market, role and scope. A context
/// chart first claims what a legacy file kept under its address
/// ([`quantick_workspace::market_settings::MarketSettings::claim_for`]), and
/// the panes already on its key take the claim.
pub fn bring_out<P: DeskPanes>(panes: &mut P, store: &mut LayoutStore, at: PaneAt, now: Instant) {
    let Some(key) = panes.drawing_key(at, store) else {
        return;
    };
    // A twin mid-gesture would write its stale set over a claim when it lets
    // go; the slot waits in the file until the next time it is asked.
    let busy = panes.addresses().any(|other| {
        let on_key = |(_, layout, _): (_, &PaneLayout<P::Bars>, _)| {
            layout.drawings_key.as_ref() == Some(&key)
        };
        panes.pane(other).is_some_and(on_key) && panes.gesture_in_flight(other)
    });
    let claimed = !busy
        && store
            .market_mut()
            .settings_mut()
            .claim_for(&key, at.1.index());
    if claimed {
        store.market_mut().mark_changed(now);
    }
    let source = panes.shown_market(at.0);
    let source = source.map(|(venue, symbol)| (venue.to_owned(), symbol.to_owned()));
    adopt(panes, store, at, &key, PaneSync::Adopt);
    let Some(marks) = panes.marks(at) else {
        return;
    };
    marks.layout.drawings_key = Some(key.clone());
    marks.layout.drawings_source = source;
    marks.layout.drawings_spec = Some(marks.now);
    if claimed {
        refresh_twins(panes, store, Some((at, &key, PaneWrite::ALL)));
    }
}

/// Take what `key` shows at the pane's held bars from the store, the `sync`
/// way, and settle the pane on it.
fn adopt<P: DeskPanes>(
    panes: &mut P,
    store: &mut LayoutStore,
    at: PaneAt,
    key: &DrawingKey,
    sync: PaneSync,
) {
    let Some(marks) = panes.marks(at) else {
        return;
    };
    marks.sync(sync, store.market_mut().settings_mut(), key);
    settle(panes, at);
}

/// Re-anchor what a pane took from the store, and count it written.
fn settle<P: DeskPanes>(panes: &mut P, at: PaneAt) {
    panes.reanchor(at);
    if let Some(marks) = panes.marks(at) {
        marks.layout.saved_revision = marks.drawings.revision();
    }
}

/// A contract roll's half of the drawings. Contracts of one asset are one
/// market, so nothing moves; a roll onto another asset copies what is on
/// screen to it, and a pane already there shows the result instead of writing
/// its old set back. Answers how many drawings were carried. The roll's rule
/// refused a gesture on either contract before this.
pub fn carry_roll<P: DeskPanes>(
    panes: &mut P,
    store: &mut LayoutStore,
    feed: &str,
    from: &str,
    to: &str,
    now: Instant,
) -> usize {
    persist_changed(panes, store, now);
    let (to, carried) = store.market_mut().carry_roll(feed, from, to);
    if carried == 0 {
        return 0;
    }
    let holding: Vec<(PaneAt, DrawingKey)> = panes
        .addresses()
        .filter_map(|at| {
            let key = panes.pane(at)?.1.drawings_key.clone()?;
            (key.market == to).then_some((at, key))
        })
        .collect();
    for (at, key) in holding {
        adopt(panes, store, at, &key, PaneSync::Readopt);
    }
    store.market_mut().mark_changed(now);
    carried
}
