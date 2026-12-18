//! The paper account's launch hooks and its construction.

use quantick_shell_runtime::paper_account::PaperAccount;

#[cfg(any(feature = "scenario-harness", test))]
quantick_feed::hooks::declare_hooks!["QUANTICK_PAPER_DEMO", "QUANTICK_PAPER_RISK"];

/// An account journaling to `dir`, already resolved from config and
/// environment, with this run's launch hooks applied.
#[must_use]
pub(crate) fn with_trades_dir(dir: std::path::PathBuf) -> PaperAccount {
    #[cfg(any(feature = "scenario-harness", test))]
    {
        let risk = quantick_feed::hooks::captured::var("QUANTICK_PAPER_RISK");
        let demo = quantick_feed::hooks::captured::var("QUANTICK_PAPER_DEMO")
            .is_some_and(|value| value == "1");
        PaperAccount::with_trades_dir_and_hooks(dir, risk.as_deref(), demo)
    }
    #[cfg(not(any(feature = "scenario-harness", test)))]
    {
        PaperAccount::new(quantick_paper::PaperAccount::with_trades_dir(dir))
    }
}
