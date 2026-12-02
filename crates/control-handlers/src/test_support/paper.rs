#![cfg(test)]

use super::FakeWindow;
use crate::lend::WorkspaceLender;
use crate::trade::{PaperHost, PaperOwner, TradeDesk};
use quantick_engine::civil::TzOffset;
use quantick_paper::PaperAccount;
use quantick_paper::format::PositionSummary;
use quantick_paper::report::ledger_state::{LedgerView, LedgerViewChange};
use quantick_paper::report::session_edit::{
    JournalEdit, JournalEditOutcome, JournalScope, SessionEditError,
};
use quantick_paper::risk_sizing::RiskState;
use quantick_session::paper::{SharedChange, TabPaper, TradeCommand, TradeOutcome};
use quantick_trading::Order;
use rust_decimal::Decimal;

/// The fake window keeps no paper desk: every trade action finds no
/// chart open.
impl PaperHost for FakeWindow {
    fn paper(&mut self) -> Box<dyn PaperOwner + '_> {
        Box::new(NoDesk)
    }
}

/// A paper owner with no chart open and an empty journal it never writes.
pub(crate) struct NoDesk;

impl PaperOwner for NoDesk {
    fn active_desk(&self) -> Option<&dyn TradeDesk> {
        None
    }
    fn active_desk_mut(&mut self) -> Option<&mut dyn TradeDesk> {
        None
    }
    fn persist(&mut self, _change: SharedChange) {}
    fn journal_scope(&self) -> JournalScope {
        JournalScope {
            dir: std::path::PathBuf::from("no-such-trades-folder"),
            live: Vec::new(),
        }
    }
    fn journal_timezone(&self) -> TzOffset {
        TzOffset::new(0)
    }
    fn edit_journal(
        &mut self,
        _edit: &JournalEdit,
    ) -> Result<JournalEditOutcome, SessionEditError> {
        Err(SessionEditError::Io("the fake keeps no journal".to_owned()))
    }
}

/// A test owner lent as itself: what a test window's
/// [`WorkspaceLender`] calls convert into, as the app's calls convert in its
/// paper wiring, so handler tests reach the owner through the real
/// [`PaperHost`] blanket.
impl<'a, T: PaperOwner + 'a> From<&'a mut T> for Box<dyn PaperOwner + 'a> {
    fn from(owner: &'a mut T) -> Self {
        Box::new(owner)
    }
}

impl<T: PaperOwner + ?Sized> PaperOwner for &mut T {
    fn active_desk(&self) -> Option<&dyn TradeDesk> {
        (**self).active_desk()
    }
    fn active_desk_mut(&mut self) -> Option<&mut dyn TradeDesk> {
        (**self).active_desk_mut()
    }
    fn persist(&mut self, change: SharedChange) {
        (**self).persist(change);
    }
    fn journal_scope(&self) -> JournalScope {
        (**self).journal_scope()
    }
    fn journal_timezone(&self) -> TzOffset {
        (**self).journal_timezone()
    }
    fn edit_journal(&mut self, edit: &JournalEdit) -> Result<JournalEditOutcome, SessionEditError> {
        (**self).edit_journal(edit)
    }
    fn route_call(&mut self) -> Option<quantick_paper::route::RouteCall<'_>> {
        (**self).route_call()
    }
    fn account_route(&mut self) -> Option<crate::trade_account::AccountRouteResult> {
        (**self).account_route()
    }
    fn request_route(
        &mut self,
        request: quantick_paper::route::RouteRequest,
    ) -> Result<(), quantick_paper::route::Refusal> {
        (**self).request_route(request)
    }
    fn broker_write_block(
        &mut self,
        actor: quantick_paper::route::Actor,
    ) -> Option<quantick_paper::route::Refusal> {
        (**self).broker_write_block(actor)
    }
}

/// One paper desk, as a window hands the active tab's over: the tab's own
/// paper (an account and the desk's ruler and ticket around it) and the
/// Trades ledger's view.
pub(crate) struct PaperDesk {
    pub reports: Vec<quantick_paper::report::scope::ReportReceipt>,
    /// The days the last `ReportChange::Days` set, read back as applied.
    pub report_days: quantick_paper::report::calendar::DaySet,
    /// The symbols the last `ReportChange::Symbols` chose.
    pub report_symbols: Vec<String>,
    /// The merge the last `ReportChange::Merge` asked for; BRL and USD are
    /// on offer, and a merge reads back one USDT→BRL rate.
    pub report_merge: Option<quantick_paper::rates::Currency>,
    pub paper: TabPaper,
    pub view: LedgerView,
}

impl PaperDesk {
    pub fn new(account: PaperAccount) -> Self {
        Self {
            reports: Vec::new(),
            report_days: Default::default(),
            report_symbols: Vec::new(),
            report_merge: None,
            paper: TabPaper::new(account),
            view: LedgerView::default(),
        }
    }
}

impl std::ops::Deref for PaperDesk {
    type Target = TabPaper;
    fn deref(&self) -> &TabPaper {
        &self.paper
    }
}

impl std::ops::DerefMut for PaperDesk {
    fn deref_mut(&mut self) -> &mut TabPaper {
        &mut self.paper
    }
}

impl TradeDesk for PaperDesk {
    fn report_change(
        &mut self,
        change: Option<quantick_paper::report::snapshot::ReportChange>,
        _: TzOffset,
    ) -> quantick_paper::report::snapshot::ReportReadout {
        use quantick_paper::report::snapshot::ReportChange;
        let sources = match change {
            Some(ReportChange::Sources(sources)) => Some(sources),
            Some(ReportChange::Days(days)) => {
                self.report_days = days;
                None
            }
            Some(ReportChange::Symbols(symbols)) => {
                self.report_symbols = symbols.into_iter().collect();
                None
            }
            Some(ReportChange::Merge(currency)) => {
                self.report_merge = currency;
                None
            }
            _ => None,
        };
        let code = |text| quantick_paper::rates::Currency::new(text).expect("fixture code");
        let day = quantick_engine::civil::CivilDate::from_ymd(2026, 11, 20);
        let merge = quantick_paper::report::merge::MergeView {
            request: self.report_merge.clone(),
            readout: self.report_merge.clone().map(|currency| {
                use quantick_paper::report::merge::{MergeReadout, RateUsed};
                MergeReadout {
                    currency,
                    assets: vec![("BTCUSDT".to_owned(), code("USDT"))],
                    rates: vec![RateUsed {
                        day,
                        from: code("USDT"),
                        to: code("BRL"),
                        rate: Decimal::new(58, 1),
                    }],
                    unconverted: Vec::new(),
                    net: Decimal::new(58, 0),
                }
            }),
            currencies: vec![code("BRL"), code("USD")],
            ..Default::default()
        };
        quantick_paper::report::snapshot::ReportReadout {
            days: self.report_days.clone(),
            open: sources.is_some(),
            loaded: false,
            source: sources.unwrap_or_default(),
            symbol: None,
            symbols: self.report_symbols.clone(),
            merge,
            window: "everything saved".to_owned(),
            scope: None,
            trade_count: 0,
            unreadable_files: 0,
            skipped_rows: 0,
            net_points: Decimal::ZERO,
        }
    }
    fn reset_report(&mut self) {
        self.reports.clear();
    }
    fn show_report(&mut self, report: quantick_paper::report::scope::PreparedReport) {
        self.reports.push(report.receipt);
    }
    fn account(&self) -> &PaperAccount {
        &self.account
    }
    fn account_mut(&mut self) -> &mut PaperAccount {
        &mut self.paper.account
    }
    fn ruler_ticks(&self) -> u32 {
        self.desk.ruler.notches
    }
    fn set_ruler_ticks(&mut self, ticks: u32) {
        self.paper.desk.ruler.set_ticks(ticks);
    }
    fn execute(&mut self, command: TradeCommand) -> TradeOutcome {
        self.paper.execute(command)
    }
    fn working_orders(&self) -> &[Order] {
        self.account.working_orders()
    }
    fn risk_report(&self) -> (RiskState, bool) {
        self.desk.risk_report(&self.account)
    }
    fn position_summary(&self) -> Option<PositionSummary> {
        self.account.position_summary()
    }
    fn selected_trade_index(&self) -> Option<usize> {
        None
    }
    fn ledger_view(&mut self, change: &LedgerViewChange) -> (LedgerView, bool) {
        let moved = self.view.apply(change);
        (self.view.clone(), moved)
    }
}

/// A window whose active tab holds `desk`, and every shared setting a call
/// asked it to persist.
pub(crate) struct DeskWindow {
    pub desk: PaperDesk,
    pub persisted: Vec<SharedChange>,
}

impl DeskWindow {
    pub fn new(account: PaperAccount) -> Self {
        Self {
            desk: PaperDesk::new(account),
            persisted: Vec::new(),
        }
    }
}

/// The trade tests' window: it lends itself, as the app's window lends its
/// calls.
impl WorkspaceLender for DeskWindow {
    type Calls<'a> = &'a mut Self;
    fn calls(&mut self) -> &mut Self {
        self
    }
}

impl PaperOwner for DeskWindow {
    fn active_desk(&self) -> Option<&dyn TradeDesk> {
        Some(&self.desk)
    }
    fn active_desk_mut(&mut self) -> Option<&mut dyn TradeDesk> {
        Some(&mut self.desk)
    }
    fn persist(&mut self, change: SharedChange) {
        self.persisted.push(change);
    }
    fn journal_scope(&self) -> JournalScope {
        NoDesk.journal_scope()
    }
    fn journal_timezone(&self) -> TzOffset {
        NoDesk.journal_timezone()
    }
    fn edit_journal(&mut self, edit: &JournalEdit) -> Result<JournalEditOutcome, SessionEditError> {
        NoDesk.edit_journal(edit)
    }
}
