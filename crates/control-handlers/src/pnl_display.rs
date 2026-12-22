//! Which figure the paper P&L readouts lead with, as a named call.
//!
//! The ticket's mode switch and `session.pnl_display.set` make the same
//! change through the same account method, and both persist through the
//! host's one fan-out, so a call leaves the durable trace a click does. The
//! answer names both figures' units and where the point value came from:
//! a caller reading "+80.00 BRL" must be able to tell a declared value
//! from the shipped catalog's.
//!
//! A display preference with no trading side effect: it sits in the
//! cockpit tier beside the journal's ledger view, not in the `trade` tier.
//!
//! Rate class: a human or an agent changing a preference. Never per trade.

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, answer, dock_call};
use crate::journal_sessions::Ledger;
use crate::lend::Lend;
use crate::trade::no_chart_open;
use quantick_control::{error::ControlError, registry::RegistryError};
use quantick_control_host::journal::NewEvent;
use quantick_control_wire::pnl_display::{
    PNL_DISPLAY, PNL_DISPLAY_EVENT_KIND, PnlDisplayResult, SetPnlDisplayInput,
};
use quantick_control_wire::session::MODULE_ID;
use quantick_paper::account::PaperAccount;
use quantick_paper::pnl::PnlPrimary;
use serde_json::json;

use quantick_control_host::actions::ActionRegistry;
use quantick_session::paper::SharedChange;

/// Dock the capability.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: Lend<Ledger> + ?Sized,
    A: JournalAccess,
{
    dock_call::<SetPnlDisplayInput, H, A>(registry)
}

/// `session.pnl_display.set`. A display preference belongs to no tape, so a
/// replay's control trace never re-runs it. It journals itself: only a set
/// that moved the choice leaves a row.
impl<H: Lend<Ledger> + ?Sized> Call<H> for SetPnlDisplayInput {
    type Input = Self;
    type Answer = PnlDisplayResult;
    const SPEC: CallSpec = CallSpec::untraced(PNL_DISPLAY);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<PnlDisplayResult, ControlError> {
        let mut paper = host.lend();
        let account = paper
            .active_desk_mut()
            .ok_or_else(no_chart_open)?
            .account_mut();
        let moved = (input.primary).filter(|to| account.pnl_settings().chosen != Some(*to));
        let Some(primary) = moved else {
            // A read, or the same mode again: nothing is saved or journaled.
            return Ok(describe(account, false));
        };
        account.set_pnl_primary(primary);
        paper.persist(SharedChange::RiskSettings);
        let desk = paper.active_desk().ok_or_else(no_chart_open)?;
        let result = describe(desk.account(), true);
        let payload = json!({ "asked": answer(&input)?, "pnl_display": answer(&result)? });
        cx.access.record_event(NewEvent::by(
            MODULE_ID,
            PNL_DISPLAY_EVENT_KIND,
            cx.actor,
            payload,
        ));
        Ok(result)
    }

    fn undecoded(refusal: ControlError) -> ControlError {
        invalid_input(refusal)
    }
}

/// A refusal a caller can branch on, listing the modes `primary` takes.
fn invalid_input(mut refusal: ControlError) -> ControlError {
    refusal.context.details = Some(json!({
        "code": "invalid_input",
        "allowed_primary": PnlPrimary::ALL.map(PnlPrimary::token),
    }));
    refusal
}

/// The display in force on `account`, both figures named.
#[must_use]
pub fn describe(account: &PaperAccount, changed: bool) -> PnlDisplayResult {
    let symbol = account.symbol();
    let units = account.pnl_book().units(symbol);
    let suffix = units.unit_suffix();
    let money = units.money;
    let currency = money.map(|money| money.currency.code().to_owned());
    let money_unit = currency
        .clone()
        .unwrap_or_else(|| "money unset - declare a point value".to_owned());
    let per_contract = format!("{suffix} per contract");
    let primary = account.pnl_primary();
    let (primary_unit, secondary_unit) = match primary {
        PnlPrimary::Money => (money_unit, per_contract),
        PnlPrimary::PointsPerContract => (per_contract, money_unit),
        PnlPrimary::PointsTimesQty => (format!("{suffix} times quantity"), money_unit),
    };
    PnlDisplayResult {
        primary,
        chosen: account.pnl_settings().chosen,
        symbol: symbol.to_owned(),
        primary_unit,
        secondary_unit,
        currency,
        point_value: money.map(|money| money.point_value.normalize().to_string()),
        money_source: money.map(|money| money.source.token().to_owned()),
        changed,
    }
}

#[cfg(test)]
#[path = "pnl_display_tests.rs"]
mod pnl_display_tests;
