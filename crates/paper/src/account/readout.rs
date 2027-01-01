//! What the account's P&L reads as on the chrome: the ticket, the status
//! cell and the mode switch all ask here, so they cannot disagree.
//!
//! The figures and their wording are [`crate::pnl`]'s; this file only knows
//! which symbol and which trades the account holds. The report's borrowed view
//! of the session ([`ReportEnv`]) is gathered here too, from the same getters.

use crate::report::sessions::SessionKey;
use quantick_engine::display::display_decimal;
use quantick_trading::ClosedTrade;
use quantick_trading::Positions;
use rust_decimal::Decimal;

use super::PaperAccount;
use crate::format::position_word;
use crate::pnl::{PnlPrimary, PnlReader, PnlTotal, SymbolPnl};
use crate::report::snapshot::{OpenRow, ReportEnv};

impl PaperAccount {
    /// Every P&L readout's lookups: the declared book, catalog and display choice.
    #[must_use]
    pub fn pnl_reader(&self) -> PnlReader<'_> {
        PnlReader {
            book: self.pnl_book(),
            settings: &self.pnl,
        }
    }

    /// The figure this chart's readouts lead with.
    #[must_use]
    pub fn pnl_primary(&self) -> PnlPrimary {
        self.pnl_reader().primary(&self.symbol)
    }

    /// Pick the figure readouts lead with (app-wide once the host fans it out).
    pub fn set_pnl_primary(&mut self, primary: PnlPrimary) {
        self.pnl.chosen = Some(primary);
    }

    /// Apply a surface's P&L pick: the leading figure or the merge currency.
    pub fn pick_pnl(&mut self, pick: crate::pnl::PnlPick) {
        self.pnl.pick(pick);
    }

    /// Lead with the other figure: money gives way to points per contract,
    /// either points figure to money. A click on a chart leg asks for this.
    pub fn flip_pnl_primary(&mut self) {
        self.set_pnl_primary(match self.pnl_primary() {
            PnlPrimary::Money => PnlPrimary::PointsPerContract,
            PnlPrimary::PointsPerContract | PnlPrimary::PointsTimesQty => PnlPrimary::Money,
        });
    }

    /// The switch's choices, labelled for this chart's instrument: money
    /// reads as its currency code.
    #[must_use]
    pub fn pnl_modes(&self) -> [(PnlPrimary, String); 3] {
        self.pnl_reader().modes(&self.symbol)
    }

    /// One closed trade of this chart's symbol, as a row reads it.
    #[must_use]
    pub fn trade_pnl_text(&self, trade: &ClosedTrade) -> String {
        self.pnl_reader()
            .trade(&self.symbol, trade.net_points(), trade.quantity)
    }

    /// The reader bound to this chart's symbol.
    #[must_use]
    pub fn symbol_pnl(&self) -> SymbolPnl<'_> {
        self.pnl_reader().of(&self.symbol)
    }

    /// The shown venue's closes, each with the file session it is journaled
    /// in: a rewound tape repeats opening times without repeating a position.
    fn session_exits(&self) -> impl Iterator<Item = (Option<&SessionKey>, &ClosedTrade)> {
        // The file slots follow the simulator's closes, not the broker's.
        let slots: &[_] = if self.broker_shown() {
            &[]
        } else {
            &self.session_trade_at
        };
        let closed = self.venue.closed_trades().iter().enumerate();
        closed.map(|(index, trade)| {
            let at = slots.get(index).and_then(Option::as_ref);
            (at.map(|at| &at.session), trade)
        })
    }

    /// How many positions this session's closes hold.
    #[must_use]
    pub fn session_position_count(&self) -> usize {
        Positions::count_in_book(self.session_exits())
    }

    fn realized_total(&self) -> PnlTotal {
        let symbol = self.symbol.as_str();
        // One figure a position, as the ledger sums them.
        let positions = Positions::group(self.session_exits());
        self.pnl_reader().sum(
            positions
                .all()
                .iter()
                .map(|position| (symbol, &position.total)),
        )
    }

    /// This session's realized trades, totalled.
    #[must_use]
    pub fn realized_pnl_text(&self) -> String {
        self.pnl_reader().word(&self.realized_total())
    }

    /// The Trading panel's day result: [`Self::realized_pnl_text`], except
    /// that an empty day led by money whose currency is known says so.
    #[must_use]
    pub fn realized_pnl_headline(&self) -> String {
        let total = self.realized_total();
        let empty = total == PnlTotal::default() && self.pnl_primary() == PnlPrimary::Money;
        match self.symbol_money().filter(|_| empty) {
            Some(money) => format!("0 {}", money.currency.code()),
            None => self.pnl_reader().word(&total),
        }
    }

    /// The sign of [`Self::realized_pnl_text`]'s leading figure, for its tint.
    #[must_use]
    pub fn realized_pnl_tint(&self) -> Decimal {
        self.pnl_reader().tint(&self.realized_total())
    }

    /// One figure of this chart's symbol in the mode the ticket leads with,
    /// alone: the HUD and the chart's position tag.
    #[must_use]
    pub fn pnl_compact(&self, pnl_points: Decimal, quantity: Decimal) -> String {
        self.pnl_reader()
            .compact(&self.symbol, pnl_points, quantity)
    }

    /// The open position's profit at the last print, `None` while flat or
    /// before a print.
    #[must_use]
    pub fn open_pnl_text(&self) -> Option<String> {
        let position = self.venue.position()?;
        let open = position.open_points(self.venue.mark_price()?);
        Some(
            self.pnl_reader()
                .trade(&self.symbol, open, position.quantity),
        )
    }

    /// The open position's stop and target, each with what the position
    /// would read at that level; `None` for a leg not set, or while flat.
    #[must_use]
    pub fn bracket_pnl(&self) -> [Option<(Decimal, String)>; 2] {
        let Some(position) = self.venue.position() else {
            return [None, None];
        };
        [position.stop_loss, position.take_profit].map(|level| {
            level.map(|level| {
                let at = position.open_points(level);
                let text = self.pnl_reader().trade(&self.symbol, at, position.quantity);
                (level, text)
            })
        })
    }

    /// The status-bar cell: `SIM LONG 1 · +2 pts × 1 · — set pt value` (side,
    /// size, open profit) while a position is open, `SIM flat · +7 pts/ct · —
    /// set pt value` (the session's realized total) otherwise, `REAL POSITION
    /// UNKNOWN` while the broker's line does not read; `None` while the
    /// simulator has never been touched.
    #[must_use]
    pub fn status_cell(&self) -> Option<(String, std::cmp::Ordering)> {
        if let Some(position) = self.venue.position() {
            let open = self
                .venue
                .mark_price()
                .map(|mark| position.open_points(mark))
                .unwrap_or_default();
            let text = self
                .pnl_reader()
                .trade(&self.symbol, open, position.quantity);
            let account = self
                .broker_shown()
                .then(|| self.broker().and_then(|broker| broker.account()))
                .flatten()
                .map(|facts| format!(" · {}", facts.short_name()))
                .unwrap_or_default();
            let old = if self.last_read() { " (last read)" } else { "" };
            return Some((
                format!(
                    "{} {} {}{account}{old} · {text}",
                    self.route_kind().word(),
                    position_word(position.side),
                    display_decimal(position.quantity),
                ),
                open.cmp(&Decimal::ZERO),
            ));
        }
        if let Some(chip) = self.position_chip() {
            return Some((chip, std::cmp::Ordering::Equal));
        }
        let untouched = self.venue.closed_trades().is_empty()
            && self.venue.working_orders().is_empty()
            && self.venue.in_flight() == 0;
        if untouched {
            return None;
        }
        Some((
            format!(
                "{} flat · {}",
                self.route_kind().word(),
                self.realized_pnl_text()
            ),
            self.realized_pnl_tint().cmp(&Decimal::ZERO),
        ))
    }
}

impl PaperAccount {
    /// What the report and the ledger read about this session, borrowed for
    /// one call: the symbol, the journal folder, this session's closes and
    /// the open position.
    #[must_use]
    pub fn report_env(&self) -> ReportEnv<'_> {
        ReportEnv {
            symbol: self.symbol(),
            dir: self.trades_dir(),
            session_journal_paths: self.session_journal_paths(),
            session_trades: self.simulator_trades(),
            session_trade_at: self.session_trade_at(),
            session_trade_sources: self.session_trade_sources(),
            open: self.open_row(),
            pnl: self.pnl_reader(),
        }
    }

    /// The open position as the ledger's top row needs it, or `None` while
    /// flat. Three venue reads gathered into one value so the reader can
    /// never be handed two of the three.
    #[must_use]
    pub fn open_row(&self) -> Option<OpenRow> {
        let summary = self.position_summary()?;
        let venue = self.venue();
        let held_ms = venue
            .mark_timestamp_ms()
            .zip(venue.position().map(|position| position.opened_ms))
            .map(|(mark, opened)| mark.saturating_sub(opened));
        Some(OpenRow {
            summary,
            mark_price: venue.mark_price(),
            held_ms,
            source: self.execution_source(),
            prices: self.prices(),
        })
    }
}
