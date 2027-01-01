// The account's own tests: a round trip with no ticket in sight, the risk
// lock's refusal, the symbol switch, and the journal golden - the money
// path's byte-for-byte record, moved here from `app` with the account.

use quantick_trading::{CloseAmount, Currency, InstrumentMoney, Money, MoneySource, TradeOrigin};

use super::*;
use crate::report::HistoryRow;
use crate::risk_sizing::{BudgetRefusal, RiskBasis};
use crate::scratch::ScratchDir;

mod journal_and_export;
mod orders_and_ticket;
mod risk_lock_and_brackets;
mod trading_and_symbols;

/// A form with a quantity typed and no protective offsets — the state a
/// ticket is in when the trader has touched nothing but the size box.
fn plain_form() -> TicketForm {
    TicketForm {
        quantity: Ok(Decimal::ONE),
        offsets: Some((None, None)),
    }
}

pub(super) fn plain_env() -> AccountEnv {
    AccountEnv {
        ruler_levels: None,
        form: plain_form(),
    }
}

pub(super) fn print(agg_id: u64, price: i64) -> Trade {
    Trade {
        agg_id,
        timestamp_ms: i64::try_from(agg_id).expect("small test ids") * 1000,
        price: Decimal::from(price),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

/// An account with nothing but a scratch folder and a symbol: no ticket,
/// no window, no drawing type. That this compiles and trades at all is
/// the point of the split, and this module is where it is proved.
pub(super) fn account(dir: &ScratchDir, symbol: &str) -> PaperAccount {
    let mut account = PaperAccount::with_trades_dir(dir.path().to_path_buf());
    account.set_symbol(symbol);
    account
}

/// One of every [`BudgetRefusal`], so a sentence walk covers the class.
///
/// Listed by hand and then checked: the `match` below stops compiling the
/// moment a variant is added, so the list cannot quietly fall behind the
/// enum it claims to cover.
fn every_budget_refusal(amount: &Currency, instrument: &Currency) -> Vec<BudgetRefusal> {
    let all = vec![
        BudgetRefusal::NotSet,
        BudgetRefusal::AmountNotPositive,
        BudgetRefusal::PercentNotPositive,
        BudgetRefusal::NoCapital(amount.clone()),
        BudgetRefusal::AmountInAnotherCurrency {
            budget: Money::new(Decimal::ONE, amount.clone()),
            instrument: instrument.clone(),
        },
    ];
    for refusal in &all {
        match refusal {
            BudgetRefusal::NotSet
            | BudgetRefusal::AmountNotPositive
            | BudgetRefusal::PercentNotPositive
            | BudgetRefusal::NoCapital(_)
            | BudgetRefusal::AmountInAnotherCurrency { .. } => {}
        }
    }
    all
}

/// The file name [`the_journal_bytes_are_fixed`] must produce: named
/// from the first close's own timestamp.
const JOURNAL_GOLDEN_FILE: &str = "19700101-000002.csv";

/// Every byte [`the_journal_bytes_are_fixed`] must write. Recorded from
/// a run against `app`'s ticket *before* the policy half moved out of it,
/// and not touched since - not when the account left the ticket, and not
/// when it left `app` for this crate. Version 3 of the journal appended one
/// column, `fees_points`, zero on every row of this free fill model; every
/// byte before it on each line is the version-2 record
/// (`ab74859479f2f1e471dfb5a1556a15d2891d440c7c119db49c0e2ad64be094d6`).
///
/// SHA-256 of these bytes:
/// `9dbdeb77b506e3b49313ffae632df8a72f5b0a9c107dc734dbb998cc9491a877`.
/// The hash is written down so that the "before" and the "after" of the
/// extraction can be compared by someone who is reading neither this
/// file's history nor the diff — a reviewer, or the trader.
const JOURNAL_GOLDEN: &str = concat!(
    "# quantick-trades 4\n",
    "# symbol=GOLDEN\n",
    "# source=live\n",
    "opened_ms,closed_ms,side,quantity,entry_price,exit_price,pnl_points,",
    "exit_reason,entry_agg_id,exit_agg_id,mae_points,mfe_points,fees_points,origin\n",
    // A long taken at the market and closed by hand: 100 to 105.
    "1000,2000,long,1,100,105,5,manual,1,2,0,5,0,trader\n",
    // A short, the same way: 105 down to 103.
    "3000,4000,short,1,105,103,2,manual,3,4,0,2,0,trader\n",
    // A long stopped out. The entry is 103 and the ticket's stop offset
    // is 2, so the stop sits at 101 and the tape reaches it.
    "5000,6000,long,1,103,101,-2,stop_loss,5,6,2,0,0,trader\n",
    // A long taken at its target: entry 101, offset 6, filled at 107.
    "7000,8000,long,1,101,107,6,take_profit,7,8,0,6,0,trader\n",
);

/// A market entry the way the ticket places one: priced against the
/// mark, protected by the form's offsets around it, and handed the form
/// itself so the account can size it. No ruler is wound, which is the
/// ticket's own state when nobody has touched the wheel.
fn ticket_market(account: &mut PaperAccount, side: Side, form: &TicketForm) {
    let reference = account.mark_price().unwrap_or_default();
    let env = AccountEnv {
        ruler_levels: None,
        form: form.clone(),
    };
    account.market(side, reference, form.bracket(side, reference), &env);
}

/// Rest a buy limit at `price` under a market marked at 100.
fn rest_limit(account: &mut PaperAccount, price: i64) -> quantick_trading::OrderId {
    let events = account
        .try_place_intent(OrderIntent::limit(
            Side::Buy,
            Decimal::ONE,
            Decimal::from(price),
        ))
        .expect("the lock lets a one-lot limit through");
    match events.as_slice() {
        [VenueEvent::Placed(order)] => order.id,
        other => panic!("expected one placement, got {other:?}"),
    }
}

/// One take-profit close at fixed venue times.
fn take_profit_close() -> quantick_trading::ClosedTrade {
    quantick_trading::ClosedTrade {
        exit_reason: quantick_trading::ExitReason::TakeProfit,
        ..quantick_trading::ClosedTrade::new(
            Side::Buy,
            Decimal::ONE,
            Decimal::from(100),
            Decimal::from(103),
            1_773_666_000_000,
            1_773_666_060_000,
        )
    }
}

/// Every feed id a tab could carry, and none.
const TAB_FEEDS: [&str; 4] = ["metatrader-b3", "binance", "acme", ""];

fn shipped_settings() -> crate::pnl::PnlSettings {
    crate::pnl::PnlSettings::load(
        include_str!("../../../ui-egui/config/instruments.toml"),
        None,
        None,
    )
}

/// An account with a scratch folder and no symbol named: the state a host
/// is in before its tab says which market it shows.
fn unnamed(dir: &ScratchDir) -> PaperAccount {
    PaperAccount::with_trades_dir(dir.path().to_path_buf())
}

fn decimal_print(agg_id: u64, price: Decimal) -> Trade {
    Trade {
        price,
        ..print(agg_id, 0)
    }
}

#[test]
fn only_a_finished_replay_lets_a_simulated_position_be_left_behind() {
    let dir = ScratchDir::new("account-holds-recording");
    let mut simulated = account(&dir, "SYN");
    simulated.on_trade(&print(1, 100));
    assert!(!simulated.holds_recording(false), "flat holds nothing");
    ticket_market(&mut simulated, Side::Buy, &plain_form());
    simulated.on_trade(&print(2, 100));
    assert!(simulated.holds_recording(false), "the replay still runs");
    assert!(!simulated.holds_recording(true), "no print can close it");

    let mut routed = account(&dir, "SYN");
    let (venue, _script) = crate::fake_broker::broker(quantick_trading::TradeMode::Demo);
    routed.attach_broker(venue);
    routed.seed(&print(1, 100));
    let bracket = quantick_trading::Bracket::none();
    assert!(routed.market(Side::Buy, Decimal::from(100), bracket, &plain_env()));
    assert!(routed.holds_recording(true), "a broker's order is real");
}
