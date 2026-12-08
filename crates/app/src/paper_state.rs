//! The paper-trading sidecar: in-app choices that must survive a restart.
//!
//! One value set, one home: the shipped base stays in the config
//! (`[paper] trades_dir`), environment variables stay the explicit
//! per-run overrides, and this sidecar records what the user changed
//! *in-app* — the added-symbols pattern: an in-app edit must survive a
//! restart without the app rewriting the user's hand-commented
//! `quantick.toml` (a TOML writer would strip its comments, which is
//! exactly what the config rules forbid). Today that is the journal
//! folder picked with the panel's button and the cmd-trading settings.
//!
//! Same store discipline as the chart layers: a versioned TOML next to the
//! config (override with `QUANTICK_PAPER_STATE`), read once at startup,
//! written when a choice changes, temp-file-and-rename so a crash
//! mid-write cannot leave half a file behind. Anything unreadable is
//! ignored entirely.

pub(crate) use quantick_paper::state::*;

/// The instrument catalog this build ships.
const INSTRUMENTS: &str = include_str!("../config/instruments.toml");

/// The declared instrument money, the catalog and the stored P&L display an
/// account opens with. A scratch run reads only the shipped catalog and
/// fetches no rates: no trader's file may leak in.
pub(crate) fn restore_money(account: &mut quantick_paper::PaperAccount, state: &PaperState) {
    account.set_instrument_money(crate::risk_sizing::book_from_records(
        &state.instrument_money,
    ));
    let trader = crate::store_home::SCRATCH
        .is_none()
        .then(|| crate::store_home::resolve(INSTRUMENTS_FILE));
    let pnl = quantick_paper::pnl::PnlSettings::restored(INSTRUMENTS, trader.as_deref(), state);
    if crate::store_home::SCRATCH.is_none() {
        let rates = quantick_paper::rates::store_path(account.trades_dir());
        quantick_feed::rates::refresh_in_background(rates, pnl.catalog.currencies().pairs());
    }
    account.set_pnl_settings(pnl);
}

/// The trading lock every tab's account answers to, from the trader's rules
/// and the day it saved last.
pub(crate) fn open_trading_lock() -> quantick_paper::trading_lock::store::HostedLock {
    use quantick_paper::trading_lock::store;
    let path = |file| {
        crate::store_home::SCRATCH.map_or_else(|| crate::store_home::resolve(file), |s| s(file))
    };
    let [rules, day] = [store::RULES_FILE, store::DAY_FILE].map(path);
    store::HostedLock::open(rules, day)
}

#[cfg(test)]
/// A store of its own per call, for tests: tests must not restore one
/// another's paper state, nor rewrite the repo's copy.
pub(crate) fn scratch_path() -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    // Inside the thread's own directory rather than beside it: the file is
    // then removed with the directory when the test's thread ends, and the
    // counter only has to separate this thread's files from each other.
    crate::scratch::thread_dir("paper-state")
        .join(format!("{}.toml", NEXT.fetch_add(1, Ordering::Relaxed)))
}
