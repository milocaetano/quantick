//! Two charts, one lock and one broker desk, driven frame by frame: for the
//! tests that put a real broker venue behind the desk.

use std::collections::BTreeMap;
use std::path::Path;

use quantick_engine::civil::CivilDate;
use quantick_engine::{Side, Trade};
use quantick_trading::BrokerVenue;
use rust_decimal::Decimal;

use crate::PaperAccount;
use crate::route::{AccountsPort, BrokerDesk, HOLD_TO_ARM_MS, SourceFacts};
use crate::trading_lock::{ClockTime, LockHandle, LockRules, TradingLock};

/// A chart whose source routes to the broker.
const LIVE: SourceFacts = SourceFacts {
    broker_enabled: true,
    source_routes: true,
    replay: false,
};

/// How far apart two frames are.
const FRAME_MS: i64 = 500;

/// The accounts of the tabs, keyed 1 and up, the first one active.
pub struct Tabs {
    pub active: u64,
    pub accounts: BTreeMap<u64, PaperAccount>,
}

impl AccountsPort for Tabs {
    fn active_tab(&self) -> u64 {
        self.active
    }
    fn account(&self, key: u64) -> Option<&PaperAccount> {
        self.accounts.get(&key)
    }
    fn account_mut(&mut self, key: u64) -> Option<&mut PaperAccount> {
        self.accounts.get_mut(&key)
    }
    fn tabs(&self) -> Vec<u64> {
        self.accounts.keys().copied().collect()
    }
}

/// The charts, the desk between them and the lock over them.
pub struct Charts {
    pub tabs: Tabs,
    pub desk: BrokerDesk,
    pub now_ms: i64,
    lock: LockHandle,
    prints: u64,
}

impl Charts {
    /// A chart per symbol, journaling under `dir`, with a daily loss limit;
    /// `venue` is the broker's.
    #[must_use]
    pub fn new(dir: &Path, symbols: &[&str], venue: Box<dyn BrokerVenue>) -> Self {
        let mut rules = LockRules::default();
        rules.daily_loss.enabled = true;
        let lock = LockHandle::new(TradingLock::new(rules, None));
        lock.tell(0, CivilDate::from_ymd(2026, 12, 3), ClockTime::hm(9, 0));
        let mut accounts = BTreeMap::new();
        for (key, symbol) in (1..).zip(symbols) {
            let mut account = PaperAccount::with_trades_dir(dir.to_path_buf());
            let _ = account.set_symbol(symbol);
            account.set_trading_lock(lock.clone());
            accounts.insert(key, account);
        }
        let mut desk = BrokerDesk::new();
        desk.install(venue);
        Self {
            tabs: Tabs {
                active: 1,
                accounts,
            },
            desk,
            now_ms: 0,
            lock,
            prints: 0,
        }
    }

    /// Hold the REAL row until the active chart is armed; whether it was
    /// available.
    pub fn arm_real(&mut self) -> bool {
        let started = self.desk.hold_start(&self.tabs, LIVE, self.now_ms).is_ok();
        self.now_ms += HOLD_TO_ARM_MS;
        self.desk.hold_still(&mut self.tabs, LIVE, self.now_ms);
        started
    }

    /// One frame of the host, half a second after the last.
    pub fn frame(&mut self) {
        self.frame_after(FRAME_MS);
    }

    /// One frame, `ms` after the last.
    pub fn frame_after(&mut self, ms: i64) {
        self.now_ms += ms;
        for account in self.tabs.accounts.values_mut() {
            account.tell_broker_time(self.now_ms);
        }
        self.desk.frame(&mut self.tabs, LIVE, self.now_ms);
    }

    /// The tape of the chart under `key` prints `price`.
    pub fn print(&mut self, key: u64, price: i64) {
        self.prints += 1;
        let trade = Trade {
            agg_id: self.prints,
            timestamp_ms: self.now_ms,
            price: Decimal::from(price),
            quantity: Decimal::ONE,
            side: Side::Buy,
        };
        if let Some(account) = self.tabs.accounts.get_mut(&key) {
            account.on_trade(&trade);
        }
    }

    /// What the day says of REAL, over its assets; `None` if it does not read.
    #[must_use]
    pub fn day(&self) -> Option<Decimal> {
        (self.lock.report().routes.iter())
            .filter(|row| row.route.eq_ignore_ascii_case("real"))
            .map(|row| row.result_points.parse::<Decimal>().ok())
            .sum()
    }
}
