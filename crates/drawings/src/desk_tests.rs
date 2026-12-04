//! The desk-wide drawings sync over a fake desk of [`Chart`]s.
use super::*;
use crate::pane_sync::pane_sync_tests::{Chart, level_at, prices, tick};
use crate::store_marks;
use quantick_workspace::layout_document::LayoutBook;
use quantick_workspace::market_settings::PaneRole;
use std::path::PathBuf;

const FLOW: PaneAt = (1, PaneSide::Flow);
const CONTEXT: PaneAt = (1, PaneSide::Time(0));
const SECOND: PaneAt = (1, PaneSide::Time(1));
const OTHER_TAB: PaneAt = (2, PaneSide::Flow);
const VENUE: &str = "binance";

/// Panes as a host holds them, and what the sync asked of it.
struct Desk {
    charts: Vec<(PaneAt, Chart)>,
    markets: Vec<(u64, &'static str)>,
    busy: Vec<PaneAt>,
    watched: Vec<PaneAt>,
    left: Vec<PaneAt>,
    lent_followed: usize,
}

impl Desk {
    /// `panes` cut to their bars on `markets`, each seeded in `store`'s
    /// session and brought out in order.
    fn open(
        store: &mut LayoutStore,
        markets: &[(u64, &'static str)],
        panes: &[(PaneAt, u32)],
    ) -> Self {
        let mut desk = Self {
            charts: Vec::new(),
            markets: markets.to_vec(),
            busy: Vec::new(),
            watched: Vec::new(),
            left: Vec::new(),
            lent_followed: 0,
        };
        for &(at, now) in panes {
            let id = at.0 * 10 + at.1.index() as u64;
            let mut chart = Chart::unkeyed(now);
            chart.layout.view = store.session_mut().register_in(at.0, id, None);
            store.session_mut().seed(id, None, None);
            desk.charts.push((at, chart));
            bring_out(&mut desk, store, at, Instant::now());
        }
        desk
    }

    fn chart(&mut self, at: PaneAt) -> &mut Chart {
        let found = self.charts.iter_mut().find(|(held, _)| *held == at);
        &mut found.expect("a pane of the desk").1
    }

    fn move_tab(&mut self, tab: u64, symbol: &'static str) {
        self.markets.retain(|(held, _)| *held != tab);
        self.markets.push((tab, symbol));
    }
}

impl DeskPanes for Desk {
    type Bars = u32;

    fn addresses(&self) -> impl Iterator<Item = PaneAt> + '_ {
        self.charts.iter().map(|(at, _)| *at)
    }
    fn pane(&self, at: PaneAt) -> Option<PaneRead<'_, u32>> {
        let (_, chart) = self.charts.iter().find(|(held, _)| *held == at)?;
        Some((&chart.drawings, &chart.layout, chart.now))
    }
    fn marks(&mut self, at: PaneAt) -> Option<PaneMarks<'_, u32>> {
        let (_, chart) = self.charts.iter_mut().find(|(held, _)| *held == at)?;
        Some(chart.marks())
    }
    fn for_each_marks(&mut self, mut visit: impl FnMut(PaneMarks<'_, u32>)) {
        for (_, chart) in &mut self.charts {
            visit(chart.marks());
        }
    }
    fn gesture_in_flight(&self, at: PaneAt) -> bool {
        let in_gesture = self
            .pane(at)
            .is_some_and(|(drawings, ..)| drawings.in_gesture());
        in_gesture || self.busy.contains(&at)
    }
    fn leave_gestures(&mut self, at: PaneAt) {
        self.left.push(at);
    }
    fn reanchor(&mut self, _: PaneAt) {}
    fn shown_market(&self, tab: u64) -> Option<(&str, &str)> {
        let (_, symbol) = self.markets.iter().find(|(held, _)| *held == tab)?;
        Some((VENUE, symbol))
    }
    fn watched_by_strategy(&self, at: PaneAt) -> bool {
        self.watched.contains(&at)
    }
    fn drawing_scope(&self, _: u64, layout: LayoutId) -> Option<DrawingScope> {
        Some(DrawingScope {
            workspace: 1,
            layout,
        })
    }
    fn drawing_key(&self, at: PaneAt, store: &LayoutStore) -> Option<DrawingKey> {
        let (_, layout, now) = self.pane(at)?;
        let (venue, symbol) = self.shown_market(at.0)?;
        let bars = (at.1 != PaneSide::Flow).then(|| tick(now));
        let strip = store.session().strip_layout_of(layout.layout_id());
        let scope = self.drawing_scope(at.0, strip)?;
        let asset = store.market().asset(venue, symbol);
        Some(DrawingKey::of_pane(venue, asset, bars).in_scope(scope))
    }
    fn follow_lent_marks(&mut self, _: &MarketSettingsStore) {
        self.lent_followed += 1;
    }
}

fn layout_store() -> LayoutStore {
    LayoutStore::new(LayoutBook::default(), PathBuf::from("layouts.toml"), true)
}

fn key_of(desk: &mut Desk, at: PaneAt) -> DrawingKey {
    desk.chart(at)
        .layout
        .drawings_key
        .clone()
        .expect("a keyed pane")
}

#[test]
fn a_write_reaches_every_other_pane_and_not_the_writer() {
    let mut store = layout_store();
    let mut desk = Desk::open(&mut store, &[(1, "BTCUSDT")], &[(FLOW, 1), (CONTEXT, 5)]);
    level_at(&mut desk.chart(FLOW).drawings, 1.0, 100.0);
    let selected = desk.chart(FLOW).drawings.selected_id();

    persist_changed(&mut desk, &mut store, Instant::now());

    assert_eq!(
        prices(&desk.chart(CONTEXT).drawings),
        [100.0],
        "the twin follows"
    );
    assert_eq!(desk.left, [CONTEXT], "only the twin is rebuilt");
    assert_eq!(desk.chart(FLOW).drawings.selected_id(), selected);
}

/// A context chart claims what a legacy file kept under its address, unless
/// a twin on its key is mid-gesture: the slot then waits in the file.
#[test]
fn a_twin_mid_gesture_keeps_a_legacy_slot_waiting() {
    for twin_busy in [true, false] {
        let mut store = layout_store();
        let mut desk = Desk::open(&mut store, &[(1, "BTCUSDT")], &[(CONTEXT, 5)]);
        let key = key_of(&mut desk, CONTEXT);
        let waiting = DrawingKey {
            role: PaneRole::ContextSlot(SECOND.1.index()),
            ..key.clone()
        };
        let mut legacy = Chart::unkeyed(5);
        level_at(&mut legacy.drawings, 1.0, 100.0);
        legacy.drawings.items_mut()[0].set_scope(crate::DrawingScope::ThisChart);
        let settings = store.market_mut().settings_mut();
        store_marks(settings, &waiting, &tick(5), legacy.drawings.items(), &[]);
        if twin_busy {
            desk.busy.push(CONTEXT);
        }
        let mut second = Chart::unkeyed(5);
        second.layout.view = store.session_mut().register_in(1, 12, None);
        desk.charts.push((SECOND, second));

        bring_out(&mut desk, &mut store, SECOND, Instant::now());

        let left = store.market().settings().drawings(&waiting).len();
        let (shown, twin) = if twin_busy { (0, 0) } else { (1, 1) };
        assert_eq!(left, 1 - shown, "slot left waiting, twin busy: {twin_busy}");
        let second = desk.chart(SECOND).drawings.items().len();
        assert_eq!(
            second, shown,
            "claimed onto the pane, twin busy: {twin_busy}"
        );
        let twin_holds = desk.chart(CONTEXT).drawings.items().len();
        assert_eq!(
            twin_holds, twin,
            "the twin takes the claim, twin busy: {twin_busy}"
        );
    }
}

#[test]
fn a_moved_market_puts_the_old_set_away_before_the_new_one_comes_out() {
    let mut store = layout_store();
    let mut desk = Desk::open(&mut store, &[(1, "ETHUSDT")], &[(FLOW, 1)]);
    level_at(&mut desk.chart(FLOW).drawings, 1.0, 200.0);
    persist_changed(&mut desk, &mut store, Instant::now());
    desk.move_tab(1, "BTCUSDT");
    follow_market_changes(&mut desk, &mut store, Instant::now());
    assert!(
        desk.chart(FLOW).drawings.items().is_empty(),
        "BTC holds none"
    );

    level_at(&mut desk.chart(FLOW).drawings, 1.0, 100.0);
    desk.move_tab(1, "ETHUSDT");
    follow_market_changes(&mut desk, &mut store, Instant::now());

    assert_eq!(prices(&desk.chart(FLOW).drawings), [200.0]);
    assert_eq!(desk.left, [FLOW, FLOW], "its edits closed before each swap");
    desk.move_tab(1, "BTCUSDT");
    follow_market_changes(&mut desk, &mut store, Instant::now());
    let kept = prices(&desk.chart(FLOW).drawings);
    assert_eq!(kept, [100.0], "the unwritten edit was put away");
}

#[test]
fn a_roll_carries_the_marks_and_readopts_the_panes_on_the_target() {
    let mut store = layout_store();
    let markets = [(1, "BTCUSDT"), (2, "ETHUSDT")];
    let mut desk = Desk::open(&mut store, &markets, &[(FLOW, 1), (OTHER_TAB, 1)]);
    level_at(&mut desk.chart(FLOW).drawings, 1.0, 100.0);

    let carried = carry_roll(
        &mut desk,
        &mut store,
        VENUE,
        "BTCUSDT",
        "ETHUSDT",
        Instant::now(),
    );

    assert_eq!(carried, 1, "the unwritten mark is written, then carried");
    assert_eq!(prices(&desk.chart(OTHER_TAB).drawings), [100.0]);
    let again = carry_roll(
        &mut desk,
        &mut store,
        VENUE,
        "BTCUSDT",
        "BTCUSDT",
        Instant::now(),
    );
    assert_eq!(again, 0, "one asset is one market");
}

#[test]
fn a_pane_mid_gesture_is_written_once_the_gesture_ends() {
    let mut store = layout_store();
    let mut desk = Desk::open(&mut store, &[(1, "BTCUSDT")], &[(FLOW, 1)]);
    let key = key_of(&mut desk, FLOW);
    desk.chart(FLOW).drawings.begin_gesture();
    level_at(&mut desk.chart(FLOW).drawings, 1.0, 100.0);

    persist_changed(&mut desk, &mut store, Instant::now());
    let written = || store.market().settings().shared_drawings(&key).len();
    assert_eq!(written(), 0, "mid-gesture");

    desk.chart(FLOW).drawings.commit_gesture();
    persist_changed(&mut desk, &mut store, Instant::now());
    assert_eq!(store.market().settings().shared_drawings(&key).len(), 1);
}

/// A flow chart cut to other bars with no mark pinned to either moves only
/// its held bars: nothing is put away or rebuilt.
#[test]
fn a_quiet_recut_moves_only_the_bars() {
    let mut store = layout_store();
    let mut desk = Desk::open(&mut store, &[(1, "BTCUSDT")], &[(FLOW, 1)]);
    level_at(&mut desk.chart(FLOW).drawings, 1.0, 100.0);
    persist_changed(&mut desk, &mut store, Instant::now());
    let revision = desk.chart(FLOW).drawings.revision();
    desk.chart(FLOW).now = 2;

    persist_changed(&mut desk, &mut store, Instant::now());
    follow_market_changes(&mut desk, &mut store, Instant::now());

    assert_eq!(desk.chart(FLOW).layout.drawings_spec, Some(2));
    assert_eq!(
        desk.chart(FLOW).drawings.revision(),
        revision,
        "not rebuilt"
    );
    assert!(desk.left.is_empty(), "not swapped");
    assert_eq!(desk.lent_followed, 2, "lent marks follow each write pass");
}

/// A context chart re-cut while a strategy watches it keeps its key: the
/// strategy names one of its drawings.
#[test]
fn a_watched_context_chart_keeps_its_key_on_a_recut() {
    for watched in [true, false] {
        let mut store = layout_store();
        let mut desk = Desk::open(&mut store, &[(1, "BTCUSDT")], &[(CONTEXT, 5)]);
        let held = key_of(&mut desk, CONTEXT);
        if watched {
            desk.watched.push(CONTEXT);
        }
        desk.chart(CONTEXT).now = 15;

        follow_market_changes(&mut desk, &mut store, Instant::now());

        let kept = key_of(&mut desk, CONTEXT) == held;
        assert_eq!(kept, watched, "key kept, watched: {watched}");
    }
}
