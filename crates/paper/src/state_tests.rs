use super::*;

/// A store of its own per test, inside the thread's own directory so
/// the file goes with the thread.
fn scratch_path() -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    crate::scratch::thread_dir("paper-state")
        .join(format!("{}.toml", NEXT.fetch_add(1, Ordering::Relaxed)))
}

#[test]
fn the_choices_round_trip_through_disk() {
    let path = scratch_path();
    assert_eq!(
        load(&path),
        PaperState::default(),
        "missing file, no choices"
    );
    let state = PaperState {
        trades_dir: Some("D:/trading/journals".to_owned()),
        cmd_trading_enabled: Some(false),
        cmd_buy_modifier: Some("alt".to_owned()),
        cmd_sell_modifier: Some("ctrl".to_owned()),
        ruler_steps: [("WIN$N".to_owned(), "10".to_owned())]
            .into_iter()
            .collect(),
        order_strategies: Some(vec![crate::order_strategies::OrderStrategy {
            name: "halves".to_owned(),
            rows: vec![crate::order_strategies::StrategyRow {
                share_percent: rust_decimal::Decimal::ONE_HUNDRED,
                gain_ticks: Some(80),
                loss_ticks: Some(40),
                gain_points: None,
                loss_points: None,
            }],
        }]),
        selected_order_strategy: Some("halves".to_owned()),
        exit_plan_none: None,
        plans_unread: false,
        pnl_primary: Some("points_per_contract".to_owned()),
        report_merge_currency: Some("BRL".to_owned()),
        cmd_entry_kind: Some("limit".to_owned()),
        risk_per_trade_basis: Some("amount".to_owned()),
        risk_per_trade_amount: Some("100".to_owned()),
        risk_per_trade_currency: Some("BRL".to_owned()),
        risk_per_trade_percent: Some("2".to_owned()),
        risk_per_trade_lock: Some(false),
        paper_capital: [("BRL".to_owned(), "10000".to_owned())]
            .into_iter()
            .collect(),
        instrument_money: [(
            "WIN$N".to_owned(),
            crate::risk_sizing::InstrumentMoneyRecord {
                point_value: "0.20".to_owned(),
                size_step: "1".to_owned(),
                currency: "BRL".to_owned(),
                min_size: Some("1".to_owned()),
                max_size: None,
            },
        )]
        .into_iter()
        .collect(),
        lock_mark: Some(crate::trading_lock::MarkDisplay {
            lock_dashed: true,
            break_even: true,
            break_even_dashed: false,
            lock_tick: true,
            break_even_tick: false,
        }),
    };
    save(&path, &state);
    assert_eq!(load(&path), state);
    std::fs::remove_file(&path).ok();
}

#[test]
fn clearing_the_folder_keeps_the_other_choices() {
    let path = scratch_path();
    save(
        &path,
        &PaperState {
            trades_dir: Some("D:/trading/journals".to_owned()),
            cmd_trading_enabled: Some(false),
            ..PaperState::default()
        },
    );
    clear_trades_dir(&path);
    let state = load(&path);
    assert_eq!(state.trades_dir, None, "the pick is forgotten");
    assert_eq!(
        state.cmd_trading_enabled,
        Some(false),
        "an unrelated choice survives"
    );
    std::fs::remove_file(&path).ok();
}

#[test]
fn a_legacy_file_with_only_the_folder_still_loads() {
    let path = scratch_path();
    std::fs::write(&path, "version = 1\ntrades_dir = \"D:/journals\"\n").unwrap();
    let state = load(&path);
    assert_eq!(state.trades_dir.as_deref(), Some("D:/journals"));
    assert_eq!(state.cmd_trading_enabled, None, "absent keys stay None");
    std::fs::remove_file(&path).ok();
}

#[test]
fn a_file_from_a_newer_build_is_never_written_over() {
    for (row, body) in [
        ("the same shape", "trades_dir = \"D:/journals\"\n"),
        ("a shape this build does not know", "trades_dir = [1, 2]\n"),
    ] {
        let path = scratch_path();
        let newer = format!("version = {}\n{body}", FORMAT_VERSION + 1);
        std::fs::write(&path, &newer).unwrap();
        let mut state = load(&path);
        assert_eq!(state, PaperState::default(), "{row}: opens on defaults");
        state.cmd_trading_enabled = Some(false);
        save(&path, &state);
        clear_trades_dir(&path);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), newer, "{row}");
    }
}

#[test]
fn unknown_versions_and_garbage_degrade_to_no_choice() {
    let path = scratch_path();
    std::fs::write(&path, "version = 99\ntrades_dir = \"x\"\n").unwrap();
    assert_eq!(load(&path), PaperState::default(), "unknown version");
    std::fs::write(&path, "not even toml [").unwrap();
    assert_eq!(load(&path), PaperState::default(), "garbage");
    std::fs::write(&path, "version = 1\ntrades_dir = \"  \"\n").unwrap();
    assert_eq!(load(&path).trades_dir, None, "a blank choice is no choice");
    std::fs::remove_file(&path).ok();
}

#[test]
fn a_saved_mark_choice_keeps_its_look_and_a_new_one_is_a_tag() {
    use crate::trading_lock::MarkDisplay;
    let saved = r#"{"lock_dashed":false,"break_even":true,"break_even_dashed":true}"#;
    let saved: MarkDisplay = serde_json::from_str(saved).expect("an older choice reads");
    assert!(saved.lock_tick && !saved.lock_dashed, "a tick stays a tick");
    assert!(
        saved.break_even_tick && saved.break_even_dashed,
        "a line stays"
    );
    let new = MarkDisplay::default();
    assert!(!new.lock_tick && !new.break_even_tick && !new.lock_dashed);
}
