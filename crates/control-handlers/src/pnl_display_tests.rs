//! The P&L display call through a fake window: a read changes nothing, a
//! set reaches the account, persists once and is journaled, and the answer
//! names both figures' units and the point value's source.

use quantick_control_host::authority::spec_descriptor;
use std::path::PathBuf;
use std::sync::Arc;

use quantick_paper::instruments::InstrumentCatalog;
use quantick_paper::pnl::PnlSettings;
use serde_json::{Value, json};

use super::*;
use crate::test_support::{FakeAccess, FakeWindow, NoDesk, PaperDesk};
use crate::trade::{PaperOwner, TradeDesk};
use quantick_paper::report::session_edit::{
    JournalEdit, JournalEditOutcome, JournalScope, SessionEditError,
};

const CATALOG: &str = r#"
version = 1
[instruments."WIN*"]
currency = "BRL"
point_value = "0.20"
size_step = "1"
"#;

/// A window whose active tab holds `desk`, and how often it persisted.
struct FakeDesk {
    desk: Option<PaperDesk>,
    persisted: usize,
}

impl FakeDesk {
    fn on(symbol: &str) -> Self {
        let mut account = PaperAccount::with_trades_dir(PathBuf::from("no-such-trades-folder"));
        account.set_symbol(symbol);
        account.set_pnl_settings(PnlSettings {
            catalog: Arc::new(InstrumentCatalog::parse(CATALOG).expect("fixture catalog")),
            chosen: None,
            ..PnlSettings::default()
        });
        Self {
            desk: Some(PaperDesk::new(account)),
            persisted: 0,
        }
    }
}

impl crate::lend::WorkspaceLender for FakeDesk {
    type Calls<'a> = &'a mut Self;
    fn calls(&mut self) -> &mut Self {
        self
    }
}

impl PaperOwner for FakeDesk {
    fn active_desk(&self) -> Option<&dyn TradeDesk> {
        self.desk.as_ref().map(|desk| desk as &dyn TradeDesk)
    }
    fn active_desk_mut(&mut self) -> Option<&mut dyn TradeDesk> {
        self.desk.as_mut().map(|desk| desk as &mut dyn TradeDesk)
    }
    /// The P&L mode is a risk setting: the ticket persists it with the
    /// risk per trade, and so must the call.
    fn persist(&mut self, change: SharedChange) {
        assert_eq!(change, SharedChange::RiskSettings);
        self.persisted += 1;
    }
    fn journal_scope(&self) -> JournalScope {
        NoDesk.journal_scope()
    }
    fn journal_timezone(&self) -> quantick_engine::civil::TzOffset {
        NoDesk.journal_timezone()
    }
    fn edit_journal(&mut self, edit: &JournalEdit) -> Result<JournalEditOutcome, SessionEditError> {
        NoDesk.edit_journal(edit)
    }
}

fn call(desk: &mut FakeDesk, access: &mut FakeAccess, input: Value) -> Result<Value, ControlError> {
    let run = crate::call::handler::<SetPnlDisplayInput, FakeDesk, FakeAccess>();
    run(desk, access, &FakeWindow::assistant(), &input)
}

#[test]
fn a_read_names_both_figures_and_changes_nothing() {
    let mut desk = FakeDesk::on("WINZ26");
    let mut access = FakeAccess::with_budget(0);
    let answer = call(&mut desk, &mut access, json!({})).expect("read");
    assert_eq!(
        answer["primary"], "money",
        "money leads where a point value is known"
    );
    assert_eq!(answer["chosen"], Value::Null);
    assert_eq!(answer["primary_unit"], "BRL");
    assert_eq!(answer["secondary_unit"], "pts per contract");
    assert_eq!(answer["point_value"], "0.2");
    assert_eq!(answer["money_source"], "config");
    assert_eq!(desk.persisted, 0, "a read persists nothing");
    assert!(access.events.is_empty(), "a read journals nothing");
}

#[test]
fn a_set_reaches_the_account_persists_once_and_is_journaled() {
    let mut desk = FakeDesk::on("WINZ26");
    let mut access = FakeAccess::with_budget(0);
    let answer = call(
        &mut desk,
        &mut access,
        json!({ "primary": "points_times_qty" }),
    )
    .expect("set");
    assert_eq!(answer["primary"], "points_times_qty");
    assert_eq!(answer["chosen"], "points_times_qty");
    assert_eq!(answer["primary_unit"], "pts times quantity");
    assert_eq!(answer["secondary_unit"], "BRL");
    assert_eq!(answer["changed"], true);
    assert_eq!(desk.persisted, 1);
    let [event] = access.events.as_slice() else {
        panic!("one event, not {}", access.events.len());
    };
    assert_eq!(
        event.payload,
        json!({ "asked": { "primary": "points_times_qty" }, "pnl_display": answer })
    );
    assert_eq!(
        desk.desk.as_ref().map(|desk| desk.account().pnl_primary()),
        Some(PnlPrimary::PointsTimesQty)
    );
}

#[test]
fn an_unpriced_symbol_says_money_is_unset_rather_than_guessing() {
    let mut desk = FakeDesk::on("XYZ");
    let answer = call(&mut desk, &mut FakeAccess::with_budget(0), json!({})).expect("read");
    assert_eq!(answer["primary"], "points_per_contract");
    assert_eq!(
        answer["secondary_unit"],
        "money unset - declare a point value"
    );
    assert_eq!(answer["currency"], Value::Null);
}

#[test]
fn invalid_modes_are_refused_without_effects() {
    for primary in [json!("dollars"), json!(" money "), json!(42), json!(true)] {
        let mut desk = FakeDesk::on("WINZ26");
        let mut access = FakeAccess::with_budget(0);
        let refused =
            call(&mut desk, &mut access, json!({ "primary": primary })).expect_err("invalid mode");
        assert_eq!(
            refused.code.as_str(),
            "control.invalid_request",
            "{primary}"
        );
        assert_eq!(
            refused.context.details,
            Some(json!({
                "code": "invalid_input",
                "allowed_primary": ["money", "points_per_contract", "points_times_qty"],
            })),
            "{primary}: the refusal lists the modes a caller may ask for"
        );
        assert_eq!(desk.persisted, 0, "{primary}");
        assert!(access.events.is_empty(), "{primary}");
        assert_eq!(
            desk.desk.as_ref().unwrap().account().pnl_settings().chosen,
            None,
            "{primary}"
        );
    }
}

#[test]
fn reads_and_sets_without_a_chart_are_refused() {
    for input in [json!({}), json!({ "primary": "money" })] {
        let mut empty = FakeDesk {
            desk: None,
            persisted: 0,
        };
        let mut access = FakeAccess::with_budget(0);
        let refused = call(&mut empty, &mut access, input.clone()).expect_err("missing chart");
        assert_eq!(refused.code, no_chart_open().code, "{input}");
        assert_eq!(empty.persisted, 0, "{input}");
        assert!(access.events.is_empty(), "{input}");
    }
}

#[test]
fn a_repeated_set_is_idempotent() {
    for (token, primary) in [
        ("money", PnlPrimary::Money),
        ("points_per_contract", PnlPrimary::PointsPerContract),
        ("points_times_qty", PnlPrimary::PointsTimesQty),
    ] {
        let mut desk = FakeDesk::on("WINZ26");
        let mut access = FakeAccess::with_budget(0);
        let ask = json!({ "primary": token });
        let mut first = call(&mut desk, &mut access, ask.clone()).expect(token);
        let second = call(&mut desk, &mut access, ask).expect(token);
        assert_eq!(first["primary"], token, "{token}");
        assert_eq!(first["chosen"], token, "{token}");
        assert_eq!(first["changed"], true, "{token}");
        assert_eq!(second["changed"], false, "{token}: repeat moved nothing");
        first["changed"] = json!(false);
        assert_eq!(first, second, "{token}: same display either way");
        let read = call(&mut desk, &mut access, json!({})).expect(token);
        assert_eq!(read, second, "{token}: reading preserves the display");
        assert_eq!(desk.persisted, 1, "{token}: repeat and read save nothing");
        assert_eq!(
            access.events.len(),
            1,
            "{token}: repeat and read journal nothing"
        );
        assert_eq!(
            desk.desk.as_ref().map(|desk| desk.account().pnl_primary()),
            Some(primary),
            "{token}"
        );
    }
}

#[test]
fn the_capability_is_a_cockpit_display_preference() {
    let descriptor = spec_descriptor::<SetPnlDisplayInput, PnlDisplayResult>(&PNL_DISPLAY);
    assert_eq!(descriptor.id.as_str(), "session.pnl_display.set");
    assert_eq!(descriptor.module.as_str(), "session");
    let permissions: Vec<&str> = descriptor
        .required_permissions
        .iter()
        .map(|permission| permission.as_str())
        .collect();
    assert_eq!(
        permissions,
        ["cockpit"],
        "a grant a trader can tick reaches it"
    );
}
