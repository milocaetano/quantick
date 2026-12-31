//! The ticket settings every tab shares, and the sidecar record of them.
//!
//! A ticket setting is app-wide: a trader who arms cmd trading, sets a risk
//! ceiling or builds a ladder in one tab means it in all of them, and the
//! choice survives a restart in `paper-state.toml`. What is shared, how one
//! tab's copy reaches every other tab and which sidecar fields record it is
//! decided here, and so is the fan-out over every tab and the sidecar write
//! that follows it. The host resolves the sidecar's path and hands it in, and
//! hands over its tabs; this never resolves a path of its own.
//!
//! A tab's own surfaces (the ticket, the strategy editor, the axis menu, a
//! chart click on the P&L figure) never fan a change out themselves: they
//! queue it on the tab ([`TabPaper::share_later`]), and the host drains every
//! tab once a frame ([`share_pending`]). Every change queued in one frame is
//! kept, in order, each once.

use std::borrow::BorrowMut;
use std::collections::BTreeMap;
use std::path::Path;

use quantick_paper::PaperAccount;
use quantick_paper::account::ExitChoice;
use quantick_paper::desk::CmdTradingSettings;
use quantick_paper::order_strategies::{OrderStrategy, distinct_names};
use quantick_paper::pnl::PnlSettings;
use quantick_paper::report::session_edit::JournalScope;
use quantick_paper::risk_sizing::{
    Capital, InstrumentBook, RiskSettings, capital_from_records, records_from_book,
    records_from_capital, settings_from_sidecar,
};
use quantick_paper::state::PaperState;
use quantick_paper::trading_lock::MarkDisplay;
use rust_decimal::Decimal;

use super::TabPaper;
use crate::exit_plan_store;

/// One change the ticket, the dock or a capability made to a setting that
/// every tab shares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SharedChange {
    /// The cmd-trading modifiers and entry kind.
    CmdTrading,
    /// The risk per trade, the declared capital, the instrument money and
    /// the figure P&L readouts lead with.
    RiskSettings,
    /// The named exit strategies, the ticket's selection and the wheel's
    /// per-instrument step.
    OrderStrategies,
    /// How the trading lock's price-axis marks draw.
    LockMark,
}

impl SharedChange {
    /// Every shared setting, in the order a new tab inherits them.
    pub const ALL: [Self; 4] = [
        Self::CmdTrading,
        Self::RiskSettings,
        Self::OrderStrategies,
        Self::LockMark,
    ];
}

/// One shared setting as one tab holds it: what every tab is told, and what
/// the sidecar records.
#[derive(Debug, Clone)]
pub enum SharedSettings {
    /// The cmd-trading settings.
    CmdTrading(CmdTradingSettings),
    /// The risk per trade and the money it is measured in.
    Risk {
        risk: RiskSettings,
        capital: Capital,
        book: InstrumentBook,
        pnl: PnlSettings,
    },
    /// The named ladders, the ticket's pick and the wheel's steps, which
    /// ride with them: both are configured once and meant everywhere.
    Strategies {
        strategies: Vec<OrderStrategy>,
        selected: Option<String>,
        /// The selector says None rather than Manual.
        no_exits: bool,
        /// The plans' own file could not be read.
        unread: bool,
        steps: BTreeMap<String, Decimal>,
    },
    /// How the trading lock's marks draw.
    LockMark(MarkDisplay),
}

impl SharedSettings {
    /// The setting `change` names, as `paper` holds it.
    #[must_use]
    pub fn of<A: BorrowMut<PaperAccount>>(paper: &TabPaper<A>, change: SharedChange) -> Self {
        let account: &PaperAccount = paper.account.borrow();
        match change {
            SharedChange::CmdTrading => Self::CmdTrading(paper.cmd_trading()),
            SharedChange::RiskSettings => Self::Risk {
                risk: account.risk_settings().clone(),
                capital: account.capital().clone(),
                book: account.instrument_money().clone(),
                pnl: account.pnl_settings().clone(),
            },
            SharedChange::OrderStrategies => {
                let mut strategies = account.order_strategies().to_vec();
                distinct_names(&mut strategies);
                let pick = account.selected_strategy();
                Self::Strategies {
                    selected: pick.map(|index| strategies[index].name.clone()),
                    strategies,
                    no_exits: account.exit_choice() == ExitChoice::None,
                    unread: account.plans_unread(),
                    steps: (paper.ruler_steps().iter())
                        .map(|(symbol, step)| (symbol.clone(), step.normalize()))
                        .collect(),
                }
            }
            SharedChange::LockMark => Self::LockMark(account.lock_mark()),
        }
    }

    /// Tell `paper` this setting.
    pub fn apply<A: BorrowMut<PaperAccount>>(&self, paper: &mut TabPaper<A>) {
        match self {
            Self::CmdTrading(settings) => paper.set_cmd_trading(*settings),
            Self::Risk {
                risk,
                capital,
                book,
                pnl,
            } => {
                let account: &mut PaperAccount = paper.account.borrow_mut();
                account.set_risk_settings(risk.clone());
                account.set_capital(capital.clone());
                account.set_instrument_money(book.clone());
                account.set_pnl_settings(pnl.clone());
            }
            Self::Strategies {
                strategies,
                selected,
                no_exits,
                unread,
                steps,
            } => {
                let account: &mut PaperAccount = paper.account.borrow_mut();
                account.set_plans_unread(*unread);
                account.set_order_strategies(strategies.clone(), selected.as_deref());
                if *no_exits {
                    account.choose_exit(ExitChoice::None);
                }
                paper.set_ruler_steps(steps.clone());
            }
            Self::LockMark(display) => {
                let account: &mut PaperAccount = paper.account.borrow_mut();
                account.set_lock_mark(*display);
            }
        }
    }

    /// Tell every tab this setting, then record it in the sidecar at
    /// `sidecar`: one gesture, one meaning, every tab, and the choice
    /// survives a restart. Read-modify-write, so the file's other choices
    /// stay.
    pub fn fan_out<'t, A: BorrowMut<PaperAccount> + 't>(
        &self,
        tabs: impl IntoIterator<Item = &'t mut TabPaper<A>>,
        sidecar: &Path,
    ) {
        for paper in tabs {
            self.apply(paper);
        }
        // Only a change to the plans reads or writes their own file.
        if matches!(self, Self::Strategies { .. }) {
            let mut state = exit_plan_store::load(sidecar);
            self.record(&mut state);
            exit_plan_store::save(sidecar, &state);
        } else {
            let mut state = quantick_paper::state::load(sidecar);
            self.record(&mut state);
            quantick_paper::state::save(sidecar, &state);
        }
    }

    /// Write this setting into the sidecar's fields, leaving the rest alone.
    pub fn record(&self, state: &mut PaperState) {
        match self {
            Self::CmdTrading(settings) => {
                state.cmd_trading_enabled = Some(settings.enabled);
                state.cmd_buy_modifier = Some(settings.buy.as_str().to_owned());
                state.cmd_entry_kind = Some(settings.kind.as_str().to_owned());
                state.cmd_sell_modifier = Some(settings.sell.as_str().to_owned());
            }
            Self::Risk {
                risk,
                capital,
                book,
                pnl,
            } => {
                state.risk_per_trade_basis = Some(risk.basis.token().to_owned());
                state.risk_per_trade_amount = Some(risk.amount.normalize().to_string());
                state.risk_per_trade_currency =
                    (risk.amount_currency.as_ref()).map(|code| code.code().to_owned());
                state.risk_per_trade_percent = Some(risk.percent.normalize().to_string());
                // Retired: read once into the trading lock's mode at boot.
                state.risk_per_trade_lock = None;
                state.paper_capital = records_from_capital(capital);
                state.instrument_money = records_from_book(book);
                state.pnl_primary = pnl.chosen.map(|primary| primary.token().to_owned());
                state.report_merge_currency = pnl
                    .merge_currency
                    .as_ref()
                    .map(|currency| currency.code().to_owned());
            }
            Self::Strategies {
                strategies,
                selected,
                no_exits,
                steps,
                ..
            } => {
                state.exit_plan_none = no_exits.then_some(true);
                state.order_strategies = Some(strategies.clone());
                state.selected_order_strategy.clone_from(selected);
                state.ruler_steps = (steps.iter())
                    .map(|(symbol, step)| (symbol.clone(), step.to_string()))
                    .collect();
            }
            Self::LockMark(display) => state.lock_mark = Some(*display),
        }
    }
}

impl<A: BorrowMut<PaperAccount>> TabPaper<A> {
    /// Take every shared setting `from` holds: a tab opened beside another
    /// starts with what the trader configured once and meant everywhere.
    pub fn inherit_shared<B: BorrowMut<PaperAccount>>(&mut self, from: &TabPaper<B>) {
        for change in SharedChange::ALL {
            SharedSettings::of(from, change).apply(self);
        }
    }

    /// Queue `change` for every tab and the sidecar: the host fans it out at
    /// its next drain ([`share_pending`]). A change already queued keeps its
    /// place, so it is told once.
    pub fn share_later(&mut self, change: SharedChange) {
        if !self.shared.contains(&change) {
            self.shared.push(change);
        }
    }

    /// Every shared setting this tab changed since the last take, as it holds
    /// it now, oldest first; taken once. A P&L flip the desk recorded (a
    /// chart click or the report's switch) is a risk-settings change.
    pub fn take_shared(&mut self) -> Vec<SharedSettings> {
        if self.desk.take_pnl_flip() {
            self.share_later(SharedChange::RiskSettings);
        }
        std::mem::take(&mut self.shared)
            .into_iter()
            .map(|change| SharedSettings::of(self, change))
            .collect()
    }

    /// Open with the ticket settings the sidecar remembers: cmd trading, the
    /// named ladders and the one the ticket was set to, the wheel's steps,
    /// how the trading lock's marks draw, and the risk per trade with its
    /// capital unless a launch hook set the risk for this run (an explicit
    /// one-run request outranks the store).
    ///
    /// A selection naming a strategy the file no longer carries selects
    /// nothing; a step this build cannot parse is dropped, so the instrument
    /// follows its derived default rather than a silently broken zero.
    pub fn restore_settings(&mut self, state: &PaperState) {
        self.set_cmd_trading(CmdTradingSettings::from_state(state));
        let account: &mut PaperAccount = self.account.borrow_mut();
        account.set_order_strategies(
            state.order_strategies.clone().unwrap_or_default(),
            state.selected_order_strategy.as_deref(),
        );
        account.set_plans_unread(state.plans_unread);
        if state.exit_plan_none == Some(true) && account.selected_strategy().is_none() {
            account.choose_exit(ExitChoice::None);
        }
        self.set_ruler_steps(
            (state.ruler_steps.iter())
                .filter_map(|(symbol, step)| Some((symbol.clone(), step.parse().ok()?)))
                .collect(),
        );
        let account: &mut PaperAccount = self.account.borrow_mut();
        account.set_lock_mark(state.lock_mark.unwrap_or_default());
        if !account.risk_from_hook() {
            account.set_risk_settings(settings_from_sidecar(
                state.risk_per_trade_basis.as_deref(),
                state.risk_per_trade_amount.as_deref(),
                state.risk_per_trade_currency.as_deref(),
                state.risk_per_trade_percent.as_deref(),
            ));
            account.set_capital(capital_from_records(&state.paper_capital));
        }
    }
}

/// Drain every tab's queued shared settings and fan each out to every tab and
/// the sidecar at `sidecar`, in tab order and then queue order. A frame with
/// nothing queued writes nothing, so the host calls this every frame.
pub fn share_pending<A: BorrowMut<PaperAccount>>(tabs: &mut [&mut TabPaper<A>], sidecar: &Path) {
    let pending: Vec<SharedSettings> = tabs
        .iter_mut()
        .flat_map(|paper| paper.take_shared())
        .collect();
    for shared in &pending {
        shared.fan_out(tabs.iter_mut().map(|paper| &mut **paper), sidecar);
    }
}

/// Remember `dir` as the journal folder the trader picked, in the sidecar at
/// `sidecar`, leaving its other choices alone.
pub fn record_trades_dir(sidecar: &Path, dir: &Path) {
    let mut state = quantick_paper::state::load(sidecar);
    state.trades_dir = Some(dir.display().to_string());
    quantick_paper::state::save(sidecar, &state);
}

/// The journal folder a session edit works in, the active tab's, and every
/// file any tab is still writing, which an edit must refuse.
pub fn journal_scope<'t, A: BorrowMut<PaperAccount> + 't>(
    active: &TabPaper<A>,
    tabs: impl IntoIterator<Item = &'t TabPaper<A>>,
) -> JournalScope {
    let active: &PaperAccount = active.account.borrow();
    JournalScope {
        dir: active.trades_dir().to_path_buf(),
        live: (tabs.into_iter())
            .flat_map(|paper| {
                let account: &PaperAccount = paper.account.borrow();
                account.journal_paths()
            })
            .cloned()
            .collect(),
    }
}

/// Whether `tab` re-reads its ledger after this frame's journal `writers`:
/// nobody wrote, nobody re-reads; a sole writer already re-read its own
/// close; with two or more writers every tab saw a close it did not make.
pub fn rereads_journal<Id: PartialEq>(writers: &[Id], tab: &Id) -> bool {
    match writers {
        [] => false,
        [writer] => writer != tab,
        _ => true,
    }
}
