//! The paper account's launch hooks and its construction.

use quantick_shell_runtime::paper_account::PaperAccount;

#[cfg(any(feature = "harness", test))]
quantick_feed::hooks::declare_hooks![
    /// `=1`: scripted deterministic trade sequence — real journaled trades for every paper surface;
    /// pair with `QUANTICK_TRADES_DIR` at scratch
    "QUANTICK_PAPER_DEMO",
    /// `=<amount>[:<point value>:<size step>:<currency>]`: the **risk per trade** standing up on
    /// the first frame, so the derived `Qty`, the discreet line under it and the refusal the lock
    /// produces are all reachable without a hand. `100` alone photographs the *undeclared*
    /// instrument - the state a trader sees before filling the two fields in - while
    /// `100:0.20:1:BRL` declares WIN$N's money so a size is on screen. `2%@10000:0.20:1:BRL` takes
    /// the percentage path instead. "Over budget and still placeable" is the trading lock in warn
    /// mode: a scratch `trading-lock.toml` with `mode = "warn"`. Pair with
    /// `QUANTICK_PAPER_RULER_TICKS` (the stop the size is measured from) and `QUANTICK_CMD_PREVIEW`
    /// (the aim it measures from); the clamped state wants a coarse `Step` in the ticket, because
    /// the ruler itself stops at 200 notches. **`QUANTICK_PAPER_STATE` at a scratch path is
    /// mandatory**: the money and the risk are sidecar writes, and an unhooked run rewrites the
    /// trader's own. A spec that does not parse is logged `PAPER_RISK_HOOK_REJECTED` and ignored,
    /// never defaulted.
    "QUANTICK_PAPER_RISK"
];

/// An account journaling to `dir`, already resolved from config and
/// environment, with this run's launch hooks applied.
#[must_use]
pub(crate) fn with_trades_dir(dir: std::path::PathBuf) -> PaperAccount {
    #[cfg(any(feature = "harness", test))]
    {
        let risk = quantick_feed::hooks::captured::var("QUANTICK_PAPER_RISK");
        let demo = quantick_feed::hooks::captured::var("QUANTICK_PAPER_DEMO")
            .is_some_and(|value| value == "1");
        PaperAccount::with_trades_dir_and_hooks(dir, risk.as_deref(), demo)
    }
    #[cfg(not(any(feature = "harness", test)))]
    {
        PaperAccount::new(quantick_paper::PaperAccount::with_trades_dir(dir))
    }
}
