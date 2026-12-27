//! `QUANTICK_DATA_DIR` holds every file a run keeps for the trader.
//!
//! Alone in its binary on purpose: the operator paths install once per
//! process, so no sibling test may read them first.

use std::path::Path;

use quantick_paper::trading_lock::store::{DAY_FILE, RULES_FILE};
use quantick_shell_runtime::operator_home::install;
use quantick_shell_runtime::{paper_home, replay_home, store_home};
use quantick_stores::launch_env::OperatorPaths;
use quantick_ui_model::store_home::cockpit_stores;

quantick_test_support::scratch!();

/// Every cockpit store, the lock and its day, the journal, deals, indicator
/// scripts and the replay folder resolve under the root, the journal even
/// with a configured and a stored folder elsewhere; the rescue writes nothing.
#[test]
fn a_data_root_holds_every_store_the_run_keeps() {
    let root = ScratchDir::new("data-root");
    install(OperatorPaths {
        data_dir: Some(root.path().into()),
        ..OperatorPaths::default()
    });
    let under = |path: &Path, what: &str| {
        assert!(
            path.starts_with(root.path()),
            "{what} at {}",
            path.display()
        );
    };
    let none = |_: &str| None;
    let stores = cockpit_stores(|file| store_home::path(file, None, |_| None));
    for store in &stores {
        under(&(store.path)(store.file), store.key);
    }
    for file in [
        RULES_FILE,
        DAY_FILE,
        quantick_paper::state::INSTRUMENTS_FILE,
        quantick_stores::strategy_bank::STRATEGIES_FILE,
        quantick_stores::watched_locks::FILE,
    ] {
        under(&store_home::resolve(file, none), file);
    }
    let (journal, imported) =
        store_home::journal_home(Some("configured"), Some("stored"), Path::new("x"), None);
    under(&journal, "journal");
    assert!(
        imported.is_none(),
        "nothing is consolidated into a data root"
    );
    let deals = quantick_replay::recorder::resolve_dir(None, None, store_home::home);
    under(&deals, "deals");
    under(&paper_home::indicators_dir(), "indicators");
    under(Path::new(&replay_home::resolve(None, None)), "replay");
    under(&paper_home::logs_dir().unwrap(), "logs");
    assert_eq!(paper_home::shelf_dir().as_deref(), Some(root.path()));

    store_home::consolidate_once(false, &stores, none);
    let written: Vec<_> = std::fs::read_dir(root.path()).unwrap().collect();
    assert!(written.is_empty(), "the rescue copied {written:?}");
}
