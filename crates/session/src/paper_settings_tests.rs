//! The ticket settings every tab shares: restored from the sidecar, read off
//! one tab, told to another and recorded back.

use std::path::PathBuf;

use quantick_paper::PaperAccount;
use quantick_paper::account::ExitChoice;
use quantick_paper::desk::{CmdEntryKind, CmdModifier};
use quantick_paper::order_strategies::{OrderStrategy, StrategyRow};
use quantick_paper::risk_sizing::RiskBasis;
use quantick_paper::state::PaperState;
use quantick_paper::trading_lock::MarkDisplay;
use rust_decimal::Decimal;

use quantick_engine::{Side, Trade};
use quantick_trading::{Bracket, Command};

use crate::paper::{
    SharedChange, SharedSettings, TabPaper, journal_scope, record_trades_dir, rereads_journal,
    share_pending,
};
use crate::scratch::{ScratchDir, ScratchFile};

fn tab() -> TabPaper {
    TabPaper::new(PaperAccount::with_trades_dir(PathBuf::new()))
}

fn stored() -> PaperState {
    PaperState {
        cmd_trading_enabled: Some(false),
        cmd_buy_modifier: Some(CmdModifier::Ctrl.as_str().to_owned()),
        cmd_entry_kind: Some(CmdEntryKind::Auto.as_str().to_owned()),
        risk_per_trade_basis: Some(RiskBasis::Amount.token().to_owned()),
        risk_per_trade_amount: Some("250".to_owned()),
        risk_per_trade_currency: Some("BRL".to_owned()),
        selected_order_strategy: Some("gone".to_owned()),
        ruler_steps: [("WIN", "5"), ("BAD", "five")]
            .map(|(symbol, step)| (symbol.to_owned(), step.to_owned()))
            .into(),
        ..PaperState::default()
    }
}

#[test]
fn a_restored_tab_records_what_the_sidecar_said() {
    let mut paper = tab();
    paper.restore_settings(&stored());
    assert!(!paper.cmd_trading().enabled);
    assert_eq!(paper.cmd_trading().buy, CmdModifier::Ctrl);
    assert_eq!(paper.account().risk_settings().basis, RiskBasis::Amount);
    assert_eq!(paper.account().selected_order_strategy(), None);
    let steps: Vec<_> = paper.ruler_steps().iter().collect();
    assert_eq!(steps, [(&"WIN".to_owned(), &Decimal::from(5))]);

    let mut written = PaperState::default();
    for change in [
        SharedChange::CmdTrading,
        SharedChange::RiskSettings,
        SharedChange::OrderStrategies,
    ] {
        SharedSettings::of(&paper, change).record(&mut written);
    }
    assert_eq!(written.cmd_trading_enabled, Some(false));
    assert_eq!(written.cmd_buy_modifier.as_deref(), Some("ctrl"));
    assert_eq!(written.risk_per_trade_basis, stored().risk_per_trade_basis);
    assert_eq!(written.risk_per_trade_amount.as_deref(), Some("250"));
    assert_eq!(written.risk_per_trade_currency.as_deref(), Some("BRL"));
    let mut restored = tab();
    restored.restore_settings(&written);
    let stamp = restored.account().risk_settings().amount_currency.clone();
    assert_eq!(
        stamp.as_ref().map(|code| code.code()),
        Some("BRL"),
        "a restart keeps the stamp"
    );
    assert_eq!(written.selected_order_strategy, None);
    assert_eq!(
        written.ruler_steps.get("WIN").map(String::as_str),
        Some("5")
    );
    assert!(!written.ruler_steps.contains_key("BAD"));
}

#[test]
fn one_tab_s_setting_reaches_another_and_only_that_setting() {
    let mut source = tab();
    source.restore_settings(&stored());
    let mut other = tab();
    SharedSettings::of(&source, SharedChange::CmdTrading).apply(&mut other);
    assert_eq!(other.cmd_trading(), source.cmd_trading());
    assert_eq!(other.account().risk_settings().basis, RiskBasis::Off);
    assert!(other.ruler_steps().is_empty());

    SharedSettings::of(&source, SharedChange::RiskSettings).apply(&mut other);
    assert_eq!(
        other.account().risk_settings(),
        source.account().risk_settings()
    );
    SharedSettings::of(&source, SharedChange::OrderStrategies).apply(&mut other);
    assert_eq!(other.ruler_steps(), source.ruler_steps());
}

#[test]
fn a_new_tab_inherits_every_shared_setting_including_the_ruler_steps() {
    let mut source = tab();
    source.restore_settings(&PaperState {
        order_strategies: Some(vec![OrderStrategy {
            name: "scalp".to_owned(),
            rows: vec![StrategyRow {
                share_percent: Decimal::from(100),
                gain_ticks: Some(8),
                loss_ticks: Some(4),
                gain_points: None,
                loss_points: None,
            }],
        }]),
        selected_order_strategy: Some("scalp".to_owned()),
        lock_mark: Some(MarkDisplay {
            lock_dashed: true,
            break_even: true,
            break_even_dashed: true,
            ..MarkDisplay::default()
        }),
        ..stored()
    });
    let recorded = |paper: &TabPaper| {
        let mut state = PaperState::default();
        for change in SharedChange::ALL {
            SharedSettings::of(paper, change).record(&mut state);
        }
        state
    };
    let mut fresh = tab();
    assert_ne!(recorded(&fresh), recorded(&source));

    fresh.inherit_shared(&source);
    assert_eq!(recorded(&fresh), recorded(&source));
    assert_eq!(fresh.ruler_steps(), source.ruler_steps());
    assert_eq!(
        fresh
            .account()
            .selected_order_strategy()
            .map(|s| s.name.as_str()),
        Some("scalp")
    );
}

/// One setting fans out to every tab first and then lands in the sidecar,
/// beside the choices the file already held.
#[test]
fn a_fanned_out_setting_reaches_every_tab_and_then_the_sidecar() {
    let sidecar = ScratchFile::new("session-paper-fan-out", "paper-state.toml");
    record_trades_dir(sidecar.path(), std::path::Path::new("picked"));
    let mut source = tab();
    source.restore_settings(&stored());
    let shared = SharedSettings::of(&source, SharedChange::RiskSettings);
    let mut tabs = [tab(), tab()];
    shared.fan_out(tabs.iter_mut(), sidecar.path());
    for (index, paper) in tabs.iter().enumerate() {
        assert_eq!(
            paper.account().risk_settings().amount,
            Decimal::from(250),
            "tab {index} was told"
        );
    }
    let written = quantick_paper::state::load(sidecar.path());
    assert_eq!(written.risk_per_trade_amount.as_deref(), Some("250"));
    assert_eq!(
        written.trades_dir.as_deref(),
        Some("picked"),
        "the other choices stay"
    );
}

/// Two settings a tab queued in one frame both reach every tab and the
/// sidecar at the next drain, and the drain leaves nothing queued.
#[test]
fn two_changes_queued_in_one_frame_both_persist() {
    let sidecar = ScratchFile::new("session-paper-outbox", "paper-state.toml");
    let mut source = tab();
    source.restore_settings(&stored());
    source.share_later(SharedChange::CmdTrading);
    source.share_later(SharedChange::RiskSettings);
    let mut other = tab();
    share_pending(&mut [&mut source, &mut other], sidecar.path());
    assert!(!other.cmd_trading().enabled, "the first change is told");
    assert_eq!(
        other.account().risk_settings().amount,
        Decimal::from(250),
        "and so is the second"
    );
    let written = quantick_paper::state::load(sidecar.path());
    assert_eq!(written.cmd_trading_enabled, Some(false));
    assert_eq!(written.risk_per_trade_amount.as_deref(), Some("250"));
    assert!(source.take_shared().is_empty(), "drained once");
}

/// A P&L flip the desk recorded drains as the risk settings, once, even when
/// the ticket queued the same setting in that frame.
#[test]
fn a_pnl_flip_drains_as_risk_settings_once() {
    let mut paper = tab();
    paper.desk.note_pnl_pick();
    let taken = paper.take_shared();
    assert!(
        matches!(taken.as_slice(), [SharedSettings::Risk { .. }]),
        "{taken:?}"
    );
    assert!(paper.take_shared().is_empty(), "taken once");

    paper.share_later(SharedChange::RiskSettings);
    paper.desk.note_pnl_pick();
    paper.share_later(SharedChange::RiskSettings);
    assert_eq!(paper.take_shared().len(), 1, "one setting, told once");
}

fn print(agg_id: u64, price: i64) -> Trade {
    Trade {
        agg_id,
        timestamp_ms: i64::try_from(agg_id).expect("small test ids") * 1000,
        price: Decimal::from(price),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

/// A tab journaling to `dir` with one closed round trip, so a session file
/// is open.
fn journaled(dir: &ScratchDir) -> TabPaper {
    let mut paper = TabPaper::new(PaperAccount::with_trades_dir(dir.path().to_path_buf()));
    let account = paper.account_mut();
    account.set_symbol("SCOPE");
    account.seed(&print(0, 100));
    for (command, at) in [
        (
            Command::PlaceMarket {
                side: Side::Buy,
                quantity: Decimal::ONE,
                bracket: Bracket::whole(None, None),
            },
            1,
        ),
        (Command::ClosePosition, 2),
    ] {
        let events = account.dispatch(command);
        account.handle_events(events);
        account.on_trade(&print(at, 100));
    }
    paper
}

/// A session edit works in the active tab's folder and refuses every file
/// any tab is still writing, not only the active one's.
#[test]
fn the_journal_scope_is_the_active_folder_and_every_tab_s_live_file() {
    let [first, second] = [ScratchDir::new("scope-a"), ScratchDir::new("scope-b")];
    let tabs = [journaled(&first), journaled(&second)];
    let scope = journal_scope(&tabs[1], tabs.iter());
    assert_eq!(scope.dir, second.path());
    let live: Vec<_> = tabs
        .iter()
        .flat_map(|paper| paper.account().journal_paths().cloned().collect::<Vec<_>>())
        .collect();
    assert_eq!(live.len(), 2, "each tab has its session file open");
    assert_eq!(scope.live, live);
}

/// Who re-reads the ledger after a frame's journal writes.
#[test]
fn a_journal_write_has_every_tab_but_a_sole_writer_re_read() {
    let rows: [(&str, &[u8], u8, bool); 5] = [
        ("nobody wrote", &[], 0, false),
        ("the sole writer", &[0], 0, false),
        ("another tab than the writer", &[0], 1, true),
        ("a writer among two", &[0, 1], 0, true),
        ("a bystander to two", &[0, 1], 2, true),
    ];
    for (row, writers, tab, rereads) in rows {
        assert_eq!(rereads_journal(writers, &tab), rereads, "{row}");
    }
}

#[test]
fn the_none_exit_choice_survives_the_sidecar_and_a_new_tab() {
    let mut paper = tab();
    let state = PaperState {
        exit_plan_none: Some(true),
        ..PaperState::default()
    };
    paper.restore_settings(&state);
    let mut beside = tab();
    beside.inherit_shared(&paper);
    let mut written = PaperState::default();
    SharedSettings::of(&beside, SharedChange::OrderStrategies).record(&mut written);
    assert_eq!(written.exit_plan_none, Some(true));
    beside.restore_settings(&PaperState::default());
    assert_eq!(beside.account().exit_choice(), ExitChoice::Manual);
}
