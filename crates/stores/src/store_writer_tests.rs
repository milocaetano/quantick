//! The frame's saves on a disk that answers when the test says so.
use super::*;
use crate::layouts;
use crate::market_settings::{self, DrawingKey, MarketSettings};
use crate::scratch::ScratchDir;
use crate::workspaces::WorkspaceBookStore;
use quantick_backpressure::worker::WorkerLife;
use quantick_workspace::layout_commit::LAYOUTS_SAVE_DEBOUNCE;
use quantick_workspace::layout_document::{LayoutBook, LayoutId, SavedDrawing};
use quantick_workspace::layout_store::LayoutStore;
use quantick_workspace::market_settings::DrawingScope;
use std::cell::RefCell;
use std::sync::mpsc::RecvError;
use std::time::Duration;

thread_local! {
    /// The writer's body, not yet running: a disk that does not answer.
    static STALLED: RefCell<Option<Job>> = const { RefCell::new(None) };
}

struct SlowDisk;
struct Started;

impl WorkerLife for Started {
    fn is_finished(&self) -> bool {
        false
    }
}

impl WorkerThreads for SlowDisk {
    fn try_start(_: &'static str, body: Job) -> std::io::Result<Box<dyn WorkerLife>> {
        STALLED.set(Some(body));
        Ok(Box::new(Started))
    }
    fn now() -> Instant {
        Instant::now()
    }
    fn recv_or_idle<M>(inbox: &Receiver<M>) -> Result<Option<M>, RecvError> {
        inbox.recv().map(Some)
    }
}

/// The disk answers from here on.
fn disk_answers() {
    std::thread::spawn(STALLED.take().expect("a writer is waiting"));
}

/// The writer dies with its writes undone.
fn writer_dies() {
    drop(STALLED.take());
}

fn level(price: f64) -> SavedDrawing {
    toml::from_str(&format!(
        "id = 1\nname = 'line-1'\ntool = 'horizontal-line'\n\
         points = [{{time_ms = 1000, price = {price}, bar = 0.0}}]\nband = {{axis = 'price'}}\n\
         color = [255, 200, 0, 255]\nwidth_px = 1.5\nfill_alpha = 0\nbars = 'time:5m'\n"
    ))
    .unwrap()
}

/// A desk whose identities are on disk, and a clock the test moves.
struct Desk {
    dir: ScratchDir,
    book: WorkspaceBookStore,
    store: LayoutStore,
    now: Instant,
}

impl Desk {
    fn new(name: &str) -> Self {
        let dir = ScratchDir::new(name);
        let path = dir.join(layouts::LAYOUTS_FILE);
        layouts::save(&path, &LayoutBook::default()).unwrap();
        let mut store = LayoutStore::new(LayoutBook::default(), path, false);
        let book = WorkspaceBookStore::open_beside(store.path())
            .with_writer(StoreWriter::start::<SlowDisk>());
        let now = Instant::now();
        book.persist_drawings(&mut store, now, true);
        Self {
            dir,
            book,
            store,
            now,
        }
    }

    fn key(&self, layout: LayoutId) -> DrawingKey {
        let workspace = self.book.book().workspace_id("Default").unwrap();
        DrawingKey::of_pane("binance", "BTCUSDT".to_owned(), Some("time:5m".to_owned()))
            .in_scope(DrawingScope { workspace, layout })
    }

    fn own(&self) -> DrawingKey {
        self.key(self.store.book().active_id())
    }

    fn draw(&mut self, key: &DrawingKey, price: f64) {
        let market = self.store.market_mut();
        market
            .settings_mut()
            .replace(key, vec![level(price)], |_| true);
        market.mark_changed(self.now);
    }

    /// The frame that finds the edits so far settled.
    fn settled_frame(&mut self) {
        self.now += LAYOUTS_SAVE_DEBOUNCE;
        self.frame();
    }

    fn frame(&mut self) {
        self.book.persist_drawings(&mut self.store, self.now, false);
    }

    /// Frames until `done`, which only the writer's thread can bring about.
    fn frames_until(&mut self, done: impl Fn(&LayoutStore) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(120);
        while !done(&self.store) {
            assert!(Instant::now() < deadline, "the writer never answered");
            std::thread::yield_now();
            self.settled_frame();
        }
    }

    fn on_disk(&self) -> MarketSettings {
        std::fs::read_to_string(self.store.market().path())
            .map(|text| market_settings::parse_settings(&text).unwrap())
            .unwrap_or_default()
    }
}

#[test]
fn a_frame_does_not_wait_for_the_disk() {
    let mut desk = Desk::new("writer-frame");
    let own = desk.own();
    desk.draw(&own, 100.0);
    desk.settled_frame();
    assert!(desk.store.market().is_writing(), "the frame went on");
    assert!(desk.on_disk().drawings(&own).is_empty());

    disk_answers();
    desk.frames_until(|store| !store.market().owes_write());
    assert_eq!(desk.on_disk().drawings(&own), &[level(100.0)]);
}

#[test]
fn edits_made_during_a_write_go_out_after_it() {
    let mut desk = Desk::new("writer-order");
    let own = desk.own();
    for price in [100.0, 200.0, 300.0] {
        desk.draw(&own, price);
        desk.settled_frame();
    }
    assert!(desk.store.market().is_dirty(), "the later edits stay owed");
    disk_answers();
    desk.frames_until(|store| !store.market().owes_write());
    assert_eq!(desk.on_disk().drawings(&own), &[level(300.0)]);
}

#[test]
fn an_exit_waits_for_the_write_and_adds_what_is_owed() {
    let mut desk = Desk::new("writer-exit");
    let own = desk.own();
    desk.draw(&own, 100.0);
    desk.settled_frame();
    desk.draw(&own, 200.0);
    disk_answers();
    desk.book.persist_drawings(&mut desk.store, desk.now, true);
    assert_eq!(desk.on_disk().drawings(&own), &[level(200.0)]);
    assert!(!desk.store.market().is_writing() && !desk.store.market().is_dirty());
}

/// The new workspace's identity cannot be reserved, so the exit writes nothing
/// more; what was already handed over still lands.
#[test]
fn an_exit_that_can_write_nothing_new_still_waits() {
    let mut desk = Desk::new("writer-exit-refused");
    let own = desk.own();
    desk.draw(&own, 100.0);
    desk.settled_frame();
    let book = desk.book.book_mut();
    book.open_tab(1);
    book.create_coloured(1, "Second", None).unwrap();
    std::fs::create_dir(desk.dir.join("workspaces.toml.tmp")).unwrap();
    disk_answers();
    desk.book.persist_drawings(&mut desk.store, desk.now, true);
    assert!(!desk.store.market().is_writing());
    assert_eq!(desk.on_disk().drawings(&own), &[level(100.0)]);
}

#[test]
fn a_write_that_did_not_land_is_owed_again() {
    for writer_gone in [false, true] {
        let mut desk = Desk::new(&format!("writer-failure-{writer_gone}"));
        let own = desk.own();
        let obstacle = desk.dir.join("market-settings.toml.tmp");
        desk.draw(&own, 100.0);
        if writer_gone {
            desk.settled_frame();
            writer_dies();
        } else {
            std::fs::create_dir(&obstacle).unwrap();
            desk.settled_frame();
            disk_answers();
        }
        desk.now -= LAYOUTS_SAVE_DEBOUNCE;
        let deadline = Instant::now() + Duration::from_secs(120);
        while desk.store.market().is_writing() {
            assert!(Instant::now() < deadline, "the writer never answered");
            desk.frame();
        }
        assert!(desk.store.market().is_dirty() && desk.store.market().owes_write());
        assert!(desk.on_disk().drawings(&own).is_empty());

        let _ = std::fs::remove_dir(&obstacle);
        desk.now += LAYOUTS_SAVE_DEBOUNCE;
        desk.frames_until(|store| !store.market().owes_write());
        assert_eq!(desk.on_disk().drawings(&own), &[level(100.0)]);
    }
}

#[test]
fn drawings_wait_for_their_layouts_identity_to_land() {
    let mut desk = Desk::new("writer-identity");
    let layout = desk.store.session_mut().create(Some("Research")).unwrap();
    desk.store.mark_changed(desk.now);
    let own = desk.key(layout);
    desk.draw(&own, 100.0);
    desk.settled_frame();
    desk.settled_frame();
    assert!(desk.store.is_writing() && !desk.store.identities_reserved());
    assert!(!desk.store.market().is_writing(), "layouts.toml is first");

    disk_answers();
    desk.frames_until(|store| store.identities_reserved() && !store.market().owes_write());
    assert_eq!(desk.on_disk().drawings(&own), &[level(100.0)]);
}

#[test]
fn a_write_the_trader_asked_for_follows_the_one_under_way() {
    let mut desk = Desk::new("writer-commit");
    let own = desk.own();
    desk.draw(&own, 100.0);
    desk.settled_frame();
    desk.draw(&own, 200.0);
    disk_answers();
    let keys = std::slice::from_ref(&own);
    assert!(market_settings::commit(desk.store.market_mut(), keys).unwrap());
    assert_eq!(desk.on_disk().drawings(&own), &[level(200.0)]);
}
