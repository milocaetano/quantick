//! Tabs on one workspace share one indicator set per strip layout. An edit on
//! one tab is on the panes of every other tab there on that strip layout; a
//! tab landing on a held workspace takes what its tabs show; tabs brought back
//! apart heal to the fullest set without an edit; a save from any of them
//! writes what they all show. Tabs on two workspaces never share.
use super::*;
use crate::book_upkeep::{
    TabRecipeHost, Upkeep, maintain, show_recipe, show_recipe_as, tab_holdings, take_shown_sets,
};
use crate::indicator_document::SavedKind;
use crate::workspace_book::{SaveOutcome, WorkspaceBook};
use crate::workspace_recipe::{DeclaredLayout, PaneRecipe, WorkspaceRecipe};
use crate::workspace_sync::TabRecipeSync;
use std::time::{Duration, Instant};

fn entry(kind: SavedKind) -> SavedIndicator {
    SavedIndicator {
        kind,
        hidden: false,
        mouse_vertical_line: false,
        inputs: Vec::new(),
        plot_styles: Vec::new(),
    }
}

fn native(id: &str) -> SavedIndicator {
    entry(SavedKind::native(id))
}

fn script(name: &str) -> SavedIndicator {
    entry(SavedKind::Script {
        name: name.to_owned(),
    })
}

/// The flow pane of tab `tab` is `tab + 1`, its context pane `tab + 2`.
fn panes(tab: u64) -> [u64; 2] {
    [tab + 1, tab + 2]
}

/// What a tab whose panes show `flow` and `trend` reads as.
fn showing(flow: Vec<SavedIndicator>, trend: Vec<SavedIndicator>) -> WorkspaceRecipe {
    WorkspaceRecipe {
        split_fraction: Some(0.5),
        panes: vec![
            PaneRecipe {
                indicators: flow,
                ..PaneRecipe::default()
            },
            PaneRecipe {
                indicators: trend,
                ..PaneRecipe::default()
            },
        ],
        ..WorkspaceRecipe::default()
    }
}

/// The window, cut to what the book and the layouts decide: open tabs, each a
/// flow pane on the strip layout `Force` and a context pane on `Trend`, over
/// one book, one sync and one session. A pane shows its copy's set, and an
/// edit on a pane is a write into its copy, as the window mirrors it.
struct Desk {
    book: WorkspaceBook,
    sync: TabRecipeSync,
    session: LayoutSession,
    /// The open tabs in strip order.
    tabs: Vec<u64>,
    now: Instant,
}

impl Desk {
    /// `tabs` open in strip order on `Default`, autosave off.
    fn open(tabs: &[u64]) -> Self {
        Self::open_with(tabs, &[], |_| false)
    }

    /// [`Self::open`] over a `Force` strip layout already holding `strip`; the
    /// context pane of each tab `on_force` shows `Force` too, not `Trend`.
    fn open_with(tabs: &[u64], strip: &[SavedIndicator], on_force: impl Fn(u64) -> bool) -> Self {
        let mut session = LayoutSession::new(LayoutBook::starter(Vec::new()));
        let force = session.book().active_id();
        session
            .indicators_mut(force)
            .unwrap()
            .extend_from_slice(strip);
        let trend = session.create(Some("Trend")).unwrap();
        let mut book = WorkspaceBook::default();
        book.set_autosave(false);
        for &tab in tabs {
            let context = if on_force(tab) { force } else { trend };
            for (pane, layout) in panes(tab).into_iter().zip([force, context]) {
                session.register_in(tab, pane, Some(layout));
                session.seed(pane, None, None);
            }
            book.open_tab(tab);
        }
        Self::over(book, session, tabs)
    }

    fn over(book: WorkspaceBook, session: LayoutSession, tabs: &[u64]) -> Self {
        let mut desk = Self {
            book,
            sync: TabRecipeSync::default(),
            session,
            tabs: tabs.to_vec(),
            now: Instant::now(),
        };
        desk.frames(2);
        desk
    }

    /// Tabs a desk brings back on workspace `name`, whose recipe is `stored`,
    /// in strip order, each with its own copies of `Force` and `Trend` holding
    /// the sets given: as a stored file from before the tabs shared them.
    fn restored(
        name: &str,
        stored: &WorkspaceRecipe,
        tabs: &[(u64, Vec<SavedIndicator>)],
        autosave: bool,
    ) -> Self {
        Self::restored_with(name, stored, tabs, &[], autosave)
    }

    /// [`Self::restored`], the desk keeping a copy of its own for the tabs
    /// in `kept`: tabs that held edits when the app closed.
    fn restored_with(
        name: &str,
        stored: &WorkspaceRecipe,
        tabs: &[(u64, Vec<SavedIndicator>)],
        kept: &[(u64, WorkspaceRecipe)],
        autosave: bool,
    ) -> Self {
        let mut layouts = LayoutBook::starter(Vec::new());
        let force = layouts.active_id();
        let trend = layouts.create(Some("Trend")).unwrap();
        let mut session_panes = Vec::new();
        for (tab, flow) in tabs {
            let copies = [force, trend].map(|layout| layouts.make_private_copy(layout).unwrap());
            layouts
                .get_mut(copies[0])
                .unwrap()
                .indicators
                .clone_from(flow);
            session_panes.extend(panes(*tab).into_iter().zip(copies));
        }
        let mut session = LayoutSession::new(layouts);
        for (pane, copy) in session_panes {
            session.register(pane, Some(copy));
            session.seed(pane, None, None);
        }
        let mut book = WorkspaceBook::default();
        book.open_tab(99);
        book.observe(99, stored).unwrap();
        book.save_as(99, name).unwrap();
        book.close_tab(99);
        book.set_autosave(autosave);
        let mut sync = TabRecipeSync::default();
        for (tab, _) in tabs {
            let copy = kept.iter().find(|(by, _)| by == tab);
            sync.arrive(
                *tab,
                Some(name.to_owned()),
                copy.map(|(_, copy)| copy.clone()),
            );
        }
        let ids: Vec<u64> = tabs.iter().map(|(tab, _)| *tab).collect();
        let mut desk = Self {
            book,
            sync,
            session,
            tabs: ids,
            now: Instant::now(),
        };
        desk.frames(2);
        desk
    }

    /// Put `tabs` on a new workspace `name`, saved from the first of them; the
    /// others are switched onto it as a row does.
    fn on(&mut self, name: &str, tabs: &[u64]) {
        let first = tabs[0];
        let live = self.live_recipe(first).unwrap();
        self.book.observe(first, &live).unwrap();
        self.book.save_as(first, name).unwrap();
        for &tab in &tabs[1..] {
            self.book.set(tab, name).unwrap();
            let recipe = self.book.tab_copy(tab).cloned().unwrap();
            show_recipe(self, tab, &recipe);
        }
        self.frames(2);
    }

    /// The window's frame start: the copies follow the workspaces.
    fn share(&mut self) -> OwnedCopies {
        let holdings = tab_holdings((&self.book, &self.sync));
        let book = &self.book;
        self.session
            .hold_workspaces(holdings, |tab| book.differs(tab));
        let panes: Vec<(u64, u64)> = (self.tabs.iter())
            .flat_map(|tab| panes(*tab).map(|pane| (*tab, pane)))
            .collect();
        self.session.own_copies(panes)
    }

    /// One frame, a third of a second after the last.
    fn frame(&mut self) -> Upkeep {
        self.share();
        self.now += Duration::from_millis(350);
        maintain(self, self.now)
    }

    /// `count` frames, writing through what autosave asks; answers the tabs
    /// written, in order.
    fn frames(&mut self, count: usize) -> Vec<u64> {
        let mut written = Vec::new();
        for _ in 0..count {
            for tab in self.frame().write_through {
                self.save(tab);
                written.push(tab);
            }
        }
        written
    }

    /// Save to, as the control call does it.
    fn save(&mut self, tab: u64) -> SaveOutcome {
        take_shown_sets(&mut self.book, &self.sync, tab);
        let saved = self.book.save_to(tab).unwrap();
        for other in &saved.tabs_changed {
            let recipe = self.book.tab_copy(*other).cloned().unwrap();
            show_recipe(self, *other, &recipe);
        }
        saved
    }

    /// Save as, as the control call does it.
    fn save_as(&mut self, tab: u64, name: &str) {
        take_shown_sets(&mut self.book, &self.sync, tab);
        self.book.save_as(tab, name).unwrap();
    }

    /// Close `tab` without saving, as the strip's close does.
    fn close(&mut self, tab: u64) {
        self.book.close_tab(tab);
        self.sync.forget(tab);
        self.tabs.retain(|open| *open != tab);
        for pane in panes(tab) {
            self.session.remove_pane(pane);
        }
    }

    /// The set pane `pane` shows.
    fn set(&self, pane: u64) -> Vec<SavedIndicator> {
        let copy = self.session.book().get(self.session.layout(pane));
        copy.map(|layout| layout.indicators.clone())
            .unwrap_or_default()
    }

    /// An indicator added on `pane`.
    fn add(&mut self, pane: u64, indicator: SavedIndicator) {
        let copy = self.session.layout(pane);
        self.session.indicators_mut(copy).unwrap().push(indicator);
    }

    fn modified(&self, tab: u64) -> bool {
        self.book.tab_state(tab).is_some_and(|state| state.modified)
    }
}

impl TabRecipeHost for Desk {
    fn recipe_book(&self) -> (&WorkspaceBook, &TabRecipeSync) {
        (&self.book, &self.sync)
    }
    fn recipe_book_mut(&mut self) -> (&mut WorkspaceBook, &mut TabRecipeSync) {
        (&mut self.book, &mut self.sync)
    }
    fn recipe_tabs(&self) -> Vec<u64> {
        self.tabs.clone()
    }
    fn active_recipe_tab(&self) -> u64 {
        self.tabs[0]
    }
    fn tab_settled(&self, _tab: u64) -> bool {
        true
    }
    fn live_recipe(&self, tab: u64) -> Option<WorkspaceRecipe> {
        let [flow, trend] = panes(tab).map(|pane| self.set(pane));
        self.tabs.contains(&tab).then(|| showing(flow, trend))
    }
    fn recipe_tab_symbol(&self, _tab: u64) -> Option<String> {
        Some("WINZ26".to_owned())
    }
    fn recipe_tab_layout(&self, _tab: u64) -> Option<String> {
        None
    }
    /// As the window builds it: the strip layout's set on every pane.
    fn new_tab_recipe(&self, _tab: u64) -> WorkspaceRecipe {
        let strip = &self.session.book().active().indicators;
        WorkspaceRecipe::new_tab_arrangement(DeclaredLayout::TimeAndFlow, strip)
    }
    fn recipe_signal(&self, tab: u64) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hash = std::hash::DefaultHasher::new();
        format!("{:?}", self.live_recipe(tab)).hash(&mut hash);
        hash.finish()
    }
    fn pin_tab_footprint(&mut self, _tab: u64) {}
    fn apply_recipe_canvas(&mut self, _tab: u64, _recipe: &WorkspaceRecipe) {}
    fn apply_recipe_switches(&mut self, _tab: u64, _recipe: &WorkspaceRecipe) {}
    /// What the window does: the copies follow first, then each pane the
    /// session names shows the set it names.
    fn apply_recipe_indicators(&mut self, tab: u64, recipe: &WorkspaceRecipe, told: bool) {
        self.share();
        let wanted = (panes(tab).into_iter().enumerate())
            .map(|(role, pane)| (pane, recipe.for_pane(role).0));
        let shown = self.session.landing_sets(wanted, told);
        for (pane, set) in shown {
            let copy = self.session.layout(pane);
            *self.session.indicators_mut(copy).unwrap() = set;
        }
    }
}

/// The trader's rule across tabs: on three tabs of one workspace every pane on
/// one strip layout holds one copy, so an add or a removal on one tab's Trend
/// pane is on the other two at once, with no save.
#[test]
fn three_tabs_on_one_workspace_show_one_set_per_strip_layout() {
    let mut desk = Desk::open(&[10, 20, 30]);
    desk.on("Scalp", &[10, 20, 30]);
    let force = [11, 21, 31].map(|pane| desk.session.layout(pane));
    let trend = [12, 22, 32].map(|pane| desk.session.layout(pane));
    assert!(force.iter().all(|copy| *copy == force[0]), "{force:?}");
    assert!(trend.iter().all(|copy| *copy == trend[0]), "{trend:?}");
    assert_ne!(force[0], trend[0]);
    let stored = desk.book.recipe("Scalp").cloned();

    desk.add(22, native("native.cvd"));
    desk.add(22, native("native.ema"));
    let both = vec![native("native.cvd"), native("native.ema")];
    assert_eq!(
        [12, 22, 32].map(|pane| desk.set(pane)),
        [(); 3].map(|()| both.clone())
    );
    desk.session.indicators_mut(trend[0]).unwrap().remove(0);
    let ema = vec![native("native.ema")];
    assert_eq!(
        [12, 22, 32].map(|pane| desk.set(pane)),
        [(); 3].map(|()| ema.clone())
    );
    assert!(desk.set(11).is_empty(), "Force is another strip layout");
    assert!(desk.frames(3).is_empty(), "autosave is off");
    assert_eq!(desk.book.recipe("Scalp").cloned(), stored, "no save");
}

/// Tabs on another workspace never share, though their strip layouts are the
/// same ones by name; a tab saved under a new name stops sharing, keeping
/// what it showed.
#[test]
fn another_workspace_and_a_save_as_never_share() {
    let mut desk = Desk::open(&[10, 20, 30]);
    desk.on("Scalp", &[10, 20]);
    desk.on("Swing", &[30]);
    let origin = |desk: &Desk, pane| desk.session.book().origin_of(desk.session.layout(pane));
    assert_eq!(origin(&desk, 31), origin(&desk, 11), "one strip layout");
    assert_ne!(desk.session.layout(31), desk.session.layout(11));
    assert_eq!(desk.session.layout(21), desk.session.layout(11));
    desk.add(11, native("native.cvd"));
    assert!(desk.set(31).is_empty(), "Swing's Force pane");

    desk.book.save_as(20, "Scalp 2").unwrap();
    let owned = desk.share();
    assert!(
        owned.reshow.is_empty(),
        "it keeps what it showed: {owned:?}"
    );
    assert_ne!(desk.session.layout(21), desk.session.layout(11));
    assert_eq!(desk.set(21), [native("native.cvd")]);
    desk.add(11, native("native.ema"));
    assert_eq!(desk.set(21), [native("native.cvd")], "no longer Scalp's");
    assert_eq!(desk.set(11).len(), 2);
}

/// Scalp's tab holds an unsaved CVD on Force; Swing's tab shows two kinds
/// there. Put on Scalp, Swing's tab takes the CVD its tab shows: not the
/// stored recipe, not the fuller set it came with. The tab already there
/// keeps its set.
#[test]
fn a_tab_landing_on_a_held_workspace_takes_what_its_tabs_show() {
    let mut desk = Desk::open(&[10, 20]);
    desk.on("Scalp", &[10]);
    desk.on("Swing", &[20]);
    let shown = vec![native("native.cvd")];
    desk.add(11, native("native.cvd"));
    desk.add(21, script("force_bar.js"));
    desk.add(21, script("cvd.js"));
    desk.frames(2);
    let stored = desk.book.recipe("Scalp").cloned().unwrap();
    assert!(
        stored.panes[0].indicators.is_empty(),
        "Scalp's edit is held"
    );

    desk.book.set(20, "Scalp").unwrap();
    show_recipe(&mut desk, 20, &stored);
    assert_eq!(desk.session.layout(21), desk.session.layout(11));
    assert_eq!(desk.set(21), shown, "what Scalp's tab shows");
    desk.frames(2);
    assert_eq!(desk.set(11), shown, "the tab already there keeps it");
    assert_eq!(desk.set(21), shown);
    assert!(
        desk.modified(10) && desk.modified(20),
        "one held edit, on both"
    );
    assert_eq!(desk.book.recipe("Scalp"), Some(&stored), "as saved");

    // Its save writes what both show, and both read clean: one edit, once.
    let saved = desk.save(20);
    assert!(saved.changed);
    assert_eq!(
        desk.book.recipe("Scalp").unwrap().panes[0].indicators,
        shown
    );
    assert!(!desk.modified(10) && !desk.modified(20));
    assert!(!desk.save(10).changed, "nothing left to save");
}

/// The defect found reproducing the report: the second tab's save overwrote
/// the first tab's Trend pane. An add on tab 10's Trend pane is on tab 20's
/// too, both read held, and tab 20's save writes it.
#[test]
fn a_save_from_the_second_tab_writes_what_both_tabs_show() {
    let mut desk = Desk::open(&[10, 20]);
    desk.on("Scalp", &[10, 20]);
    desk.add(12, native("native.ema"));
    desk.frames(3);
    assert!(desk.modified(10) && desk.modified(20));
    let saved = desk.save(20);
    assert!(saved.changed);
    let recipe = desk.book.recipe("Scalp").unwrap();
    assert_eq!(recipe.context_panes()[0].indicators, [native("native.ema")]);
    assert_eq!(desk.set(12), [native("native.ema")], "tab 10's Trend pane");
    assert!(!desk.modified(10) && !desk.modified(20));
}

/// With autosave on, an edit two tabs show is one edit, written once.
#[test]
fn an_edit_two_tabs_show_is_written_once() {
    let mut desk = Desk::open(&[10, 20]);
    desk.on("Scalp", &[10, 20]);
    desk.book.set_autosave(true);
    desk.frames(4);
    desk.add(21, native("native.cvd"));
    let written = desk.frames(8);
    assert_eq!(written.len(), 1, "{written:?}");
    let recipe = desk.book.recipe("Scalp").unwrap();
    assert_eq!(recipe.panes[0].indicators, [native("native.cvd")]);
    assert!(desk.book.differing_tabs().is_empty());
}

/// Two tabs brought back on Scalp from a file where each held its own copy of
/// Force, with another set of as many kinds: both come back on the first
/// tab's in strip order, which is the stored recipe's, so the heal is no edit
/// and autosave writes nothing.
#[test]
fn tabs_restored_apart_tie_to_the_first_tab_and_the_heal_is_no_edit() {
    let first = vec![script("force_bar.js"), native("native.cvd")];
    let second = vec![script("force_bar.js"), script("cvd.js")];
    let stored = showing(first.clone(), Vec::new());
    let tabs = [(20, first.clone()), (10, second)];
    let mut desk = Desk::restored("Scalp", &stored, &tabs, true);
    assert_eq!(desk.session.layout(11), desk.session.layout(21));
    assert_eq!([11, 21].map(|pane| desk.set(pane)), [first.clone(), first]);
    assert!(desk.frames(8).is_empty(), "autosave wrote nothing");
    assert_eq!(desk.book.recipe("Scalp"), Some(&stored));
    assert!(!desk.modified(10) && !desk.modified(20));
    assert!(desk.book.differing_tabs().is_empty());
}

/// The fuller set wins over strip order.
#[test]
fn tabs_restored_apart_heal_to_the_fullest_set() {
    let fuller = vec![script("force_bar.js"), script("cvd.js")];
    let stored = showing(fuller.clone(), Vec::new());
    let tabs = [(20, vec![script("force_bar.js")]), (10, fuller.clone())];
    let desk = Desk::restored("Scalp", &stored, &tabs, false);
    assert_eq!(desk.session.layout(11), desk.session.layout(21));
    assert_eq!(
        [11, 21].map(|pane| desk.set(pane)),
        [fuller.clone(), fuller]
    );
    assert!(!desk.modified(10) && !desk.modified(20));
}

/// Two tabs onto one workspace in one pass, as a save and a switch with no
/// frame between them: the copies they bring are twins, and the fuller
/// stays, wherever its tab stands in the strip.
#[test]
fn tabs_arriving_together_keep_the_fuller_set() {
    let mut desk = Desk::open(&[10, 20]);
    desk.on("Scalp", &[10]);
    desk.on("Swing", &[20]);
    desk.add(21, native("native.cvd"));
    let live = desk.live_recipe(20).unwrap();
    desk.book.observe(20, &live).unwrap();
    desk.book.save_as(20, "Pair").unwrap();
    desk.book.set(10, "Pair").unwrap();
    desk.share();
    assert_eq!(desk.session.layout(11), desk.session.layout(21));
    assert_eq!(
        [11, 21].map(|pane| desk.set(pane)),
        [(); 2].map(|()| vec![native("native.cvd")])
    );
}

/// Scalp's tab holds an unsaved CVD and Swing's tab lands on Scalp, so both
/// show it, marked. The CVD outlives a discard on one tab while the other
/// still holds Scalp: switching away, or a close without saving. `on_scalp`
/// is how tab 10 leaves.
fn held_edit_outlives(leave: impl FnOnce(&mut Desk)) -> Desk {
    let mut desk = Desk::open(&[10, 20]);
    desk.on("Scalp", &[10]);
    desk.on("Swing", &[20]);
    desk.add(11, native("native.cvd"));
    desk.frames(2);
    let stored = desk.book.recipe("Scalp").cloned().unwrap();
    desk.book.set(20, "Scalp").unwrap();
    show_recipe(&mut desk, 20, &stored);
    desk.frames(2);
    assert!(desk.modified(10) && desk.modified(20));
    leave(&mut desk);
    desk.frames(2);
    assert_eq!(desk.set(21), [native("native.cvd")], "still shown");
    assert!(desk.modified(20), "and still held, on the tab left");
    desk
}

#[test]
fn a_held_edit_outlives_a_switch_away_from_one_tab() {
    held_edit_outlives(|desk| {
        let set = desk.book.set(10, "Swing").unwrap();
        assert!(!set.dropped_edits, "another tab still holds them");
    });
}

#[test]
fn a_held_edit_outlives_a_close_without_saving() {
    held_edit_outlives(|desk| desk.close(10));
}

/// The trader's report: two tabs on one workspace show an edited set, so both
/// read held at every close, and Close without saving on each left the edit:
/// each took the set the other still showed. A discard puts the saved set
/// back on both, whether the edit added or took out, a rename between or not,
/// and its undo brings the edit back on both.
#[test]
fn a_discard_puts_the_saved_set_back_on_every_tab_showing_the_edit() {
    let cvd = || native("native.cvd");
    let ema = || native("native.ema");
    for (row, edited, renamed) in [
        ("an indicator taken out", vec![ema()], false),
        ("one added", vec![ema(), cvd(), native("native.rsi")], false),
        ("one taken out, then a rename", vec![ema()], true),
    ] {
        let saved = vec![ema(), cvd()];
        let mut desk = Desk::open(&[10, 20]);
        desk.add(11, ema());
        desk.add(11, cvd());
        desk.on("Scalp", &[10, 20]);
        let copy = desk.session.layout(21);
        desk.session
            .indicators_mut(copy)
            .unwrap()
            .clone_from(&edited);
        desk.frames(3);
        if renamed {
            desk.book.rename("Scalp", "Pair").unwrap();
        }
        assert!(desk.modified(10) && desk.modified(20), "{row}: held");
        let shown = |desk: &Desk| [11, 21].map(|pane| desk.set(pane));

        for tab in [10, 20] {
            if desk.book.revert(tab).unwrap().changed {
                let recipe = desk.book.tab_copy(tab).cloned().unwrap();
                show_recipe_as(&mut desk, tab, &recipe, true);
            }
        }
        desk.frames(2);
        assert_eq!(shown(&desk), [saved.clone(), saved], "{row}: discarded");
        assert!(!desk.modified(10) && !desk.modified(20), "{row}: clean");

        assert!(desk.book.undo_revert(10).unwrap().changed, "{row}");
        let recipe = desk.book.tab_copy(10).cloned().unwrap();
        show_recipe_as(&mut desk, 10, &recipe, true);
        desk.frames(2);
        assert_eq!(shown(&desk), [edited.clone(), edited], "{row}: undone");
        assert!(desk.modified(10) && desk.modified(20), "{row}: held again");
    }
}

/// Only a discard or its undo says so: a save from another tab, or a tab that
/// joins, redraws around an edit no frame has read yet and leaves it on.
#[test]
fn a_save_or_a_switch_leaves_an_unread_edit_on_screen() {
    let edited = [native("native.ema"), native("native.cvd")];
    for (row, joins) in [("a save", false), ("a switch", true)] {
        let mut desk = Desk::open(&[10, 20]);
        desk.add(11, native("native.ema"));
        desk.on("Scalp", if joins { &[10] } else { &[10, 20] });
        desk.add(11, native("native.cvd"));
        if joins {
            desk.book.set(20, "Scalp").unwrap();
            let recipe = desk.book.tab_copy(20).cloned().unwrap();
            show_recipe(&mut desk, 20, &recipe);
        } else {
            let mut edit = desk.book.tab_copy(20).cloned().unwrap();
            edit.flow_collapsed = !edit.flow_collapsed;
            desk.book.observe(20, &edit).unwrap();
            desk.save(20);
        }
        desk.frames(2);
        assert_eq!(desk.set(11), edited, "{row}");
    }
}

/// Save as from the tab that holds an edit it shows writes what it shows.
#[test]
fn a_save_as_writes_the_held_edit_the_tab_shows() {
    let mut desk = held_edit_outlives(|desk| desk.close(10));
    desk.save_as(20, "Scalp 2");
    let recipe = desk.book.recipe("Scalp 2").unwrap();
    assert_eq!(recipe.panes[0].indicators, [native("native.cvd")]);
}

/// With autosave on, an edit a landing tab shows is still written once, by
/// the tab that made it, and nothing else is written.
#[test]
fn with_autosave_on_a_landing_writes_nothing_of_its_own() {
    let mut desk = Desk::open(&[10, 20]);
    desk.on("Scalp", &[10]);
    desk.on("Swing", &[20]);
    desk.book.set_autosave(true);
    desk.frames(4);
    desk.add(11, native("native.cvd"));
    let _ = desk.frame();
    let stored = desk.book.recipe("Scalp").cloned().unwrap();
    desk.book.set(20, "Scalp").unwrap();
    show_recipe(&mut desk, 20, &stored);
    let written = desk.frames(8);
    assert_eq!(written, [10], "the tab that made the edit, once");
    let recipe = desk.book.recipe("Scalp").unwrap();
    assert_eq!(recipe.panes[0].indicators, [native("native.cvd")]);
    assert!(!desk.modified(10) && !desk.modified(20));
    assert!(desk.book.differing_tabs().is_empty());
}

/// The review's file: `Pair` stores an EMA on Force; tab 10, first in the
/// strip, comes back clean; tab 20 comes back holding an unsaved CVD there.
/// Both show EMA and CVD, both read held, and a save from either writes it.
fn a_restore_keeps_a_held_add(autosave: bool) {
    let ema = vec![native("native.ema")];
    let both = vec![native("native.ema"), native("native.cvd")];
    let stored = showing(ema.clone(), Vec::new());
    let tabs = [(10, ema.clone()), (20, ema)];
    let kept = [(20, showing(both.clone(), Vec::new()))];
    let mut desk = Desk::restored_with("Pair", &stored, &tabs, &kept, autosave);
    assert!(desk.frames(6).is_empty(), "nothing written unasked");
    assert_eq!(
        [11, 21].map(|pane| desk.set(pane)),
        [(); 2].map(|()| both.clone())
    );
    assert!(
        desk.modified(10) && desk.modified(20),
        "one held edit, on both"
    );
    assert!(desk.save(20).changed);
    assert_eq!(desk.book.recipe("Pair").unwrap().panes[0].indicators, both);
    assert!(!desk.modified(10) && !desk.modified(20));
}

#[test]
fn a_restore_keeps_a_held_add_with_autosave_off() {
    a_restore_keeps_a_held_add(false);
}

#[test]
fn a_restore_keeps_a_held_add_with_autosave_on() {
    a_restore_keeps_a_held_add(true);
}

/// The mirror: the stored recipe holds more kinds than the copy tab 20 kept.
/// The fuller recipe's set stays, and no tab reads held.
#[test]
fn a_restore_keeps_the_fuller_recipe_over_a_kept_copy() {
    let ema = vec![native("native.ema")];
    let both = vec![native("native.ema"), native("native.cvd")];
    let stored = showing(both.clone(), Vec::new());
    let tabs = [(10, both.clone()), (20, both.clone())];
    let kept = [(20, showing(ema, Vec::new()))];
    let mut desk = Desk::restored_with("Pair", &stored, &tabs, &kept, false);
    desk.frames(4);
    assert_eq!(
        [11, 21].map(|pane| desk.set(pane)),
        [(); 2].map(|()| both.clone())
    );
    assert!(!desk.modified(10) && !desk.modified(20));
}

/// Deleted workspace edits stay on their tab and spare other Default instances.
#[test]
fn a_deleted_workspace_keeps_its_tabs_indicator_edits() {
    let mut desk = Desk::open(&[10, 20]);
    desk.on("Scalp", &[20]);
    desk.add(21, native("native.cvd"));
    desk.frames(2);
    assert!(desk.modified(20));
    let deleted = desk.book.delete("Scalp").unwrap();
    assert_eq!(deleted.kept_edits, [20]);
    desk.share();
    assert_ne!(desk.session.layout(21), desk.session.layout(11));
    assert_eq!(desk.set(21), vec![native("native.cvd")]);
    assert!(desk.set(11).is_empty());
}

/// Three tabs come back on Pair, tied: tab A clean on EMA, B and C each
/// holding a second kind. The first in strip order among the fullest wins,
/// whatever order they land in. `ids` are A, B, C's, so landing order, which
/// follows tab id, is theirs.
fn a_three_way_tie(ids: [u64; 3]) {
    let ema = vec![native("native.ema")];
    let cvd = vec![native("native.ema"), native("native.cvd")];
    let rsi = vec![native("native.ema"), native("native.rsi")];
    let stored = showing(ema.clone(), Vec::new());
    let [a, b, c] = ids;
    let tabs = [(a, ema.clone()), (b, ema.clone()), (c, ema)];
    let kept = [
        (b, showing(cvd.clone(), Vec::new())),
        (c, showing(rsi, Vec::new())),
    ];
    let mut desk = Desk::restored_with("Pair", &stored, &tabs, &kept, false);
    desk.frames(4);
    assert_eq!(
        ids.map(|tab| desk.set(tab + 1)),
        [(); 3].map(|()| cvd.clone())
    );
}

#[test]
fn a_three_way_tie_goes_to_the_first_in_the_strip_landing_in_strip_order() {
    a_three_way_tie([10, 20, 30]);
}

#[test]
fn a_three_way_tie_goes_to_the_first_in_the_strip_landing_in_reverse() {
    a_three_way_tie([30, 20, 10]);
}

/// Scalp's tab shows a healed set (no edit) and holds a footprint edit of its
/// own. Swing's tab lands on Scalp and shows the healed set: that heal marks
/// no tab, as no indicator edit is held.
#[test]
fn a_heal_beside_an_edit_of_another_kind_marks_no_landing_tab() {
    let mut desk = Desk::open(&[10, 20]);
    desk.on("Scalp", &[10]);
    desk.on("Swing", &[20]);
    desk.add(11, native("native.cvd"));
    let live = desk.live_recipe(10).unwrap();
    let signal = desk.recipe_signal(10);
    desk.sync.reread(10, live, signal);
    let mut copy = desk.book.tab_copy(10).cloned().unwrap();
    copy.set_setting(0, "footprint_style", None, "mine".into());
    desk.book.observe(10, &copy).unwrap();
    let stored = desk.book.recipe("Scalp").cloned().unwrap();
    desk.book.set(20, "Scalp").unwrap();
    show_recipe(&mut desk, 20, &stored);
    desk.frames(2);
    assert_eq!(desk.set(21), [native("native.cvd")], "the healed set");
    assert!(desk.modified(10), "its footprint edit");
    assert!(!desk.modified(20), "a heal marks no tab");
}

/// The review's case: workspace W saved from tab 10, whose flow pane is on the
/// strip layout tab 20 shows everywhere and whose context pane is on its own
/// layout on purpose. Tab 20 lands W healed, and autosave on rewrites nothing:
/// W stays as saved and tab 10's own-layout pane keeps its own set.
#[test]
fn a_heal_on_one_tab_never_reaches_another_tabs_own_layout_pane() {
    let mut desk = Desk::open_with(&[10, 20], &[], |tab| tab == 20);
    desk.add(11, native("native.ema"));
    desk.add(11, native("native.cvd"));
    desk.on("W", &[10]);
    desk.book.set_autosave(true);
    desk.frames(4);
    let stored = desk.book.recipe("W").cloned().unwrap();
    assert_eq!(stored.panes[0].indicators.len(), 2);
    assert!(
        stored.context_panes()[0].indicators.is_empty(),
        "Trend holds none"
    );
    assert!(desk.set(22).is_empty());

    desk.book.set(20, "W").unwrap();
    show_recipe(&mut desk, 20, &stored);
    // Frames until the three panes' sets stop moving, writes gathered on the way.
    let (mut written, mut last) = (Vec::new(), None);
    for _ in 0..30 {
        written.extend(desk.frames(1));
        let now = [12, 21, 22].map(|pane| desk.set(pane));
        if last.as_ref() == Some(&now) {
            break;
        }
        last = Some(now);
    }
    assert_eq!(
        [21, 22].map(|pane| desk.set(pane).len()),
        [2, 2],
        "tab 20 healed"
    );
    assert!(
        written.is_empty(),
        "nothing of the landing to write: {written:?}"
    );
    assert!(!desk.modified(20), "no edit");
    assert_eq!(desk.book.recipe("W"), Some(&stored), "W as saved");
    assert!(desk.set(12).is_empty(), "tab 10's own-layout pane");
    assert_ne!(desk.session.layout(12), desk.session.layout(22));
}

/// Tab 10 lands `Pair`, saved with CVD on one pane and EMA on the other, with
/// both panes on one layout: both show CVD and the tab reads clean.
fn pair_on_one_layout() -> (Desk, WorkspaceRecipe) {
    let mut desk = Desk::open_with(&[10], &[], |_| true);
    let stored = showing(vec![native("native.cvd")], vec![native("native.ema")]);
    desk.book.open_tab(99);
    desk.book.observe(99, &stored).unwrap();
    desk.book.save_as(99, "Pair").unwrap();
    desk.book.close_tab(99);
    desk.book.set(10, "Pair").unwrap();
    show_recipe(&mut desk, 10, &stored);
    desk.frames(2);
    assert_eq!(desk.set(12), [native("native.cvd")], "one set per layout");
    assert!(!desk.modified(10));
    (desk, stored)
}

/// The sets `name` holds in the file, by pane.
fn filed(desk: &Desk, name: &str) -> Vec<Vec<SavedIndicator>> {
    let file = toml::to_string(&desk.book).unwrap();
    let reopened = crate::workspace_book::parse_book(&file).unwrap();
    let panes = reopened.recipe(name).unwrap().panes.iter();
    panes.map(|pane| pane.indicators.clone()).collect()
}

/// A save of a folded pane leaves each pane the set it was saved with, however
/// the fold reached the book, under the same name or a new one.
#[test]
fn a_save_of_another_edit_keeps_each_panes_own_set() {
    for (row, read_off_the_tab, name) in [
        ("a command's edit", false, "Pair"),
        ("an edit read off the tab", true, "Pair"),
        ("saved under a new name", true, "Pair 2"),
    ] {
        let (mut desk, stored) = pair_on_one_layout();
        let copy = desk.book.tab_copy(10).cloned().unwrap();
        let mut edit = copy.clone();
        if read_off_the_tab {
            let mut live = desk.live_recipe(10).unwrap();
            live.flow_collapsed = true;
            edit = desk.sync.observe(10, live, &copy).unwrap();
        }
        edit.flow_collapsed = true;
        desk.book.observe(10, &edit).unwrap();
        if name == "Pair" {
            assert!(desk.save(10).changed, "{row}");
        } else {
            desk.save_as(10, name);
        }
        assert!(desk.book.recipe(name).unwrap().flow_collapsed, "{row}");
        let own = [0, 1].map(|pane| stored.panes[pane].indicators.clone());
        assert_eq!(filed(&desk, name), own, "{row}");
        assert!(!desk.modified(10), "{row}");
    }
}

/// Once the trader edits the set the panes share, each save writes what they
/// show: the set one pane was saved with never comes back.
#[test]
fn a_save_after_an_indicator_edit_writes_what_the_panes_show() {
    let (cvd, ema, rsi) = (
        native("native.cvd"),
        native("native.ema"),
        native("native.rsi"),
    );
    let rows: [(&str, &[Vec<SavedIndicator>]); 4] = [
        ("one added", &[vec![cvd.clone(), rsi.clone()]]),
        ("the one shown removed", &[vec![]]),
        ("swapped for the other pane's", &[vec![ema]]),
        (
            "one added, then removed after a save",
            &[vec![cvd.clone(), rsi], vec![cvd]],
        ),
    ];
    for (row, edits) in rows {
        let (mut desk, _) = pair_on_one_layout();
        for edited in edits {
            let copy = desk.session.layout(11);
            let shared = desk.session.indicators_mut(copy).unwrap();
            shared.clone_from(edited);
            desk.frames(2);
            assert!(desk.modified(10), "{row}");
            desk.save(10);
            assert_eq!(
                filed(&desk, "Pair"),
                [edited.clone(), edited.clone()],
                "{row}"
            );
        }
        assert_eq!(desk.session.layout(11), desk.session.layout(12), "{row}");
    }
}

/// Tab 10 holds an edit on its Trend pane. Tab 20 lands on the workspace with
/// both panes on Force, so its second pane shows Force's set: that is neither
/// tab's edit, and a save from tab 20 leaves the pane's set in the file.
#[test]
fn a_tab_landing_beside_a_held_edit_keeps_the_set_it_does_not_show() {
    let mut desk = Desk::open_with(&[10, 20], &[], |tab| tab == 20);
    desk.add(11, native("native.cvd"));
    desk.add(12, native("native.ema"));
    desk.on("Pair", &[10]);
    desk.add(12, native("native.rsi"));
    desk.frames(3);
    assert!(desk.modified(10));
    desk.book.set(20, "Pair").unwrap();
    let recipe = desk.book.tab_copy(20).cloned().unwrap();
    show_recipe(&mut desk, 20, &recipe);
    desk.frames(2);
    assert_eq!(desk.set(22), [native("native.cvd")], "Force's set");
    assert!(!desk.modified(20), "it holds no edit of its own");
    let mut edit = desk.book.tab_copy(20).cloned().unwrap();
    edit.flow_collapsed = true;
    desk.book.observe(20, &edit).unwrap();
    desk.save(20);
    assert_eq!(
        filed(&desk, "Pair"),
        [vec![native("native.cvd")], vec![native("native.ema")]]
    );
    assert_eq!(desk.set(12).len(), 2, "tab 10 still holds its edit");
}

/// A tab switched onto the factory Default shows the strip layout's set, never
/// a bare canvas, and reads clean.
#[test]
fn switching_onto_the_factory_default_shows_the_strip_layouts_set() {
    let strip = vec![native("native.ema")];
    let mut desk = Desk::open_with(&[10], &strip, |_| false);
    desk.on("Scalp", &[10]);
    desk.add(11, native("native.cvd"));
    desk.frames(2);
    assert_eq!(desk.set(11).len(), 2, "Scalp's tab holds an edit");
    desk.book.set(10, "Default").unwrap();
    let recipe = desk.book.tab_copy(10).cloned().unwrap();
    show_recipe(&mut desk, 10, &recipe);
    desk.frames(3);
    assert_eq!(desk.set(11), strip);
    assert!(
        !desk.modified(10),
        "the arrangement it landed on is no edit"
    );
}
