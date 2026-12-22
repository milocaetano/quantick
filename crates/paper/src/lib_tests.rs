quantick_test_support::scratch!();

/// A lock that only warns, to hand an account: its mode decides the risk
/// per trade too.
pub(crate) fn warn_lock() -> crate::trading_lock::LockHandle {
    use crate::trading_lock::{LockHandle, LockMode, Preset, TradingLock};
    LockHandle::new(TradingLock::new(Preset::Off.rules(LockMode::Warn), None))
}
