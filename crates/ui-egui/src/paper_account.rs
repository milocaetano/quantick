//! The paper account's launch hooks and its construction.
//!
//! The account host itself - the report state, the import folder picker, the
//! export writer and the journal follow-up - is
//! `quantick_shell_runtime::paper_account::PaperAccount`. What stays here is
//! what only the composition root may do: read the captured `QUANTICK_PAPER_*`
//! hooks and *tell* them to the headless account, which decides.

use quantick_shell_runtime::paper_account::PaperAccount;

/// `=1` runs a fixed sequence of ordinary sim commands driven by print
/// count, so a screenshot or demo run shows every trading surface without
/// a click. The trades are as real as any simulated trade (journaled,
/// listed, painted); point `QUANTICK_TRADES_DIR` somewhere scratch to keep
/// a demo out of your journal.
#[cfg(any(feature = "scenario-harness", test))]
const PAPER_DEMO_ENV: &str = "QUANTICK_PAPER_DEMO";

/// The risk per trade standing up on the first frame, so the derived size,
/// the line under it and the refusal the lock produces are all reachable
/// without a hand. Declared here because the risk is the account's.
#[cfg(any(feature = "scenario-harness", test))]
const PAPER_RISK_ENV: &str = "QUANTICK_PAPER_RISK";

#[cfg(any(feature = "scenario-harness", test))]
crate::hooks::declare_hooks!["QUANTICK_PAPER_DEMO", "QUANTICK_PAPER_RISK"];

/// An account journaling to `dir`, already resolved from config and
/// environment, with this run's launch hooks applied.
#[must_use]
pub(crate) fn with_trades_dir(dir: std::path::PathBuf) -> PaperAccount {
    let core = quantick_paper::PaperAccount::with_trades_dir(dir);
    #[cfg(any(feature = "scenario-harness", test))]
    let core = apply_launch_hooks(core);
    PaperAccount::new(core)
}

/// The account's capture hooks - the risk standing up and the scripted demo -
/// read here and told to the account, which decides; a refused risk spec is
/// logged. Compiled only with the scenario harness (or under test).
#[cfg(any(feature = "scenario-harness", test))]
fn apply_launch_hooks(core: quantick_paper::PaperAccount) -> quantick_paper::PaperAccount {
    let risk = crate::hooks::captured::var(PAPER_RISK_ENV);
    let demo = crate::hooks::captured::var(PAPER_DEMO_ENV).is_some_and(|value| value == "1");
    let (core, rejected) = core.with_launch_hooks(risk.as_deref(), demo);
    if let Some(rejected) = rejected {
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "PAPER_RISK_HOOK_REJECTED",
            value = %rejected.value,
            action = "risk_left_off",
            "{}",
            quantick_paper::risk_sizing::HookRejected::GRAMMAR
        );
    }
    core
}
