//! The named call's money edits: a refusal changes nothing, a change lands
//! on the account exactly as the ticket's fields would land it.

use std::path::PathBuf;

use quantick_trading::{Currency, InstrumentMoney, MoneySource};
use rust_decimal::Decimal;

use super::*;

fn account(symbol: &str) -> PaperAccount {
    let mut account = PaperAccount::with_trades_dir(PathBuf::from("no-such-trades-folder"));
    account.set_symbol(symbol);
    account
}

fn dec(text: &str) -> Decimal {
    Decimal::from_str_exact(text).expect("fixture decimal")
}

/// A declaration's point value, size step and currency, as typed.
type MoneyText<'a> = [Option<&'a str>; 3];

/// The trader's `trade.set_instrument_money` of these fields.
fn declare(
    account: &mut PaperAccount,
    symbol: Option<&str>,
    money: MoneyText<'_>,
) -> Result<(), PaperError> {
    let [point_value, size_step, currency] = money;
    let edit = account.money_edit(symbol, point_value, size_step, currency)?;
    account.apply_money_edit(edit, crate::route::Actor::Trader)
}

fn text(basis: &str) -> RiskEditText<'_> {
    RiskEditText {
        basis,
        ..RiskEditText::default()
    }
}

#[test]
fn a_risk_edit_refuses_what_the_ticket_refuses() {
    let refused = |text: RiskEditText<'_>| RiskEdit::parse(text).expect_err("refused").to_string();
    assert_eq!(
        refused(text("sometimes")),
        "basis must be `off`, `amount` or `percent`"
    );
    assert_eq!(
        refused(RiskEditText {
            amount: Some("ten"),
            ..text("amount")
        }),
        "amount must be a decimal"
    );
    assert_eq!(
        refused(RiskEditText {
            percent: Some("0"),
            ..text("percent")
        }),
        "percent must be above zero"
    );
    assert!(
        refused(RiskEditText {
            capital: Some("1000"),
            ..text("off")
        })
        .starts_with("capital and currency go together")
    );
    assert_eq!(
        refused(RiskEditText {
            capital: Some("1000"),
            currency: Some("  "),
            ..text("off")
        }),
        "currency must not be blank"
    );
}

#[test]
fn a_risk_edit_stamps_its_amount_and_declares_its_capital() {
    let mut account = account("BTCUSDT");
    let edit = RiskEdit::parse(RiskEditText {
        amount: Some(" 50 "),
        capital: Some("1000"),
        currency: Some("brl"),
        lock: Some(false),
        ..text("amount")
    })
    .expect("valid edit");
    account
        .apply_risk_edit(edit, crate::route::Actor::Trader)
        .expect("the trader's");
    let risk = account.risk_settings();
    assert_eq!(risk.basis, RiskBasis::Amount);
    assert_eq!(risk.amount, dec("50"));
    assert_eq!(risk.amount_currency, Currency::new("BRL"));
    assert!(!risk.lock);
    assert_eq!(account.capital().get("BRL"), Some(&dec("1000")));

    let clear = RiskEdit::parse(RiskEditText {
        capital: Some("0"),
        currency: Some("BRL"),
        ..text("off")
    })
    .expect("valid edit");
    account
        .apply_risk_edit(clear, crate::route::Actor::Trader)
        .expect("the trader's");
    assert!(account.capital().is_empty(), "a zero capital clears it");
    assert_eq!(account.risk_settings().amount, dec("50"), "kept");
}

#[test]
fn a_declaration_lands_keeps_the_size_limits_and_clears_when_half_given() {
    let mut account = account("WINZ25");
    let mut seeded = account.instrument_money().clone();
    seeded.insert(
        "WINZ25".to_owned(),
        InstrumentMoney {
            point_value: dec("1"),
            size_step: dec("1"),
            min_size: dec("2"),
            max_size: Some(dec("9")),
            currency: Currency::new("BRL").expect("code"),
            source: MoneySource::Declared,
        },
    );
    account.set_instrument_money(seeded);
    declare(&mut account, None, [Some("0.20"), Some("1"), Some("brl")]).expect("declared");
    let money = &account.instrument_money()["WINZ25"];
    assert_eq!(money.point_value, dec("0.20"));
    assert_eq!(money.min_size, dec("2"));
    assert_eq!(money.max_size, Some(dec("9")));

    let before = account.instrument_money().clone();
    assert_eq!(
        declare(
            &mut account,
            Some("WINZ25"),
            [Some("0"), Some("1"), Some("BRL")]
        ),
        Err(PaperError::invalid(
            "point_value and size_step must both be above zero"
        ))
    );
    assert_eq!(
        account.instrument_money(),
        &before,
        "a refusal changes nothing"
    );

    declare(&mut account, Some(" WINZ25 "), [Some("0.20"), None, None]).expect("cleared");
    assert!(account.instrument_money().is_empty());
}

#[test]
fn a_declaration_needs_a_symbol() {
    let mut account = account("");
    assert_eq!(
        declare(&mut account, Some(" "), [None, None, None]),
        Err(PaperError::invalid(
            "no chart symbol to declare money for - name one"
        ))
    );
}

#[test]
fn an_agent_may_tighten_the_risk_per_trade_but_never_loosen_it() {
    use crate::route::Actor;
    // Each row starts from a risk of 50 or 1% (by `basis`), the lock on and
    // 1000 BRL declared, then makes `edit`: `None` goes for anyone, a
    // sentence is what an agent is refused with; the trader's goes always.
    let cases: [(&str, &str, RiskEditText<'_>, Option<&str>); 15] = [
        (
            "the lock left on",
            "amount",
            RiskEditText {
                lock: Some(true),
                ..text("amount")
            },
            None,
        ),
        (
            "the lock off",
            "amount",
            RiskEditText {
                lock: Some(false),
                ..text("amount")
            },
            Some("an agent may not take the risk lock down - only the trader can"),
        ),
        (
            "a lower amount",
            "amount",
            RiskEditText {
                amount: Some("40"),
                ..text("amount")
            },
            None,
        ),
        (
            "a raised amount",
            "amount",
            RiskEditText {
                amount: Some("60"),
                ..text("amount")
            },
            Some("an agent may not raise the risk per trade above 50"),
        ),
        (
            "a lower percent",
            "percent",
            RiskEditText {
                percent: Some("0.5"),
                ..text("percent")
            },
            None,
        ),
        (
            "a raised percent",
            "percent",
            RiskEditText {
                percent: Some("2"),
                ..text("percent")
            },
            Some("an agent may not raise the risk per trade above 1%"),
        ),
        (
            "a raised percent not in force",
            "amount",
            RiskEditText {
                percent: Some("2"),
                ..text("amount")
            },
            None,
        ),
        (
            "a risk where there was none",
            "off",
            RiskEditText {
                amount: Some("90"),
                ..text("amount")
            },
            None,
        ),
        (
            "the risk off",
            "amount",
            text("off"),
            Some("an agent may not change the risk per trade from amount - only the trader can"),
        ),
        (
            "an amount for a percent",
            "percent",
            RiskEditText {
                amount: Some("1"),
                ..text("amount")
            },
            Some("an agent may not change the risk per trade from percent - only the trader can"),
        ),
        (
            "the same amount in another currency",
            "amount",
            RiskEditText {
                amount: Some("50"),
                capital: Some("1"),
                currency: Some("JPY"),
                ..text("amount")
            },
            Some(
                "an agent may not move the risk per trade to another currency - only the trader can",
            ),
        ),
        (
            "a lower amount in its own currency",
            "amount",
            RiskEditText {
                amount: Some("40"),
                capital: Some("1"),
                currency: Some("BRL"),
                ..text("amount")
            },
            None,
        ),
        (
            "a lower capital",
            "percent",
            RiskEditText {
                capital: Some("800"),
                currency: Some("BRL"),
                ..text("percent")
            },
            None,
        ),
        (
            "a raised capital",
            "percent",
            RiskEditText {
                capital: Some("2000"),
                currency: Some("BRL"),
                ..text("percent")
            },
            Some("an agent may not raise or clear the BRL capital a percent risk is sized on"),
        ),
        (
            "a cleared capital",
            "percent",
            RiskEditText {
                capital: Some("0"),
                currency: Some("BRL"),
                ..text("percent")
            },
            Some("an agent may not raise or clear the BRL capital a percent risk is sized on"),
        ),
    ];
    for (name, basis, edit, refusal) in cases {
        for actor in [Actor::Agent, Actor::Trader] {
            let mut account = account("WINZ25");
            declare(&mut account, None, [Some("0.2"), Some("1"), Some("BRL")]).expect("declared");
            let start = RiskEdit::parse(RiskEditText {
                amount: Some("50"),
                percent: Some("1"),
                capital: Some("1000"),
                currency: Some("BRL"),
                lock: Some(true),
                ..text(basis)
            })
            .expect("valid start");
            account
                .apply_risk_edit(start, Actor::Trader)
                .expect("the trader's");
            let before = (account.risk_settings().clone(), account.capital().clone());
            let edit = RiskEdit::parse(edit).expect("valid edit");
            let refused = refusal.filter(|_| actor == Actor::Agent);
            let answer = account.apply_risk_edit(edit, actor);
            assert_eq!(
                answer,
                refused.map_or(Ok(()), |sentence| Err(PaperError::refused(sentence))),
                "{name} {actor:?}"
            );
            let after = (account.risk_settings().clone(), account.capital().clone());
            if refused.is_some() {
                assert_eq!(after, before, "{name}: a refusal changes nothing");
            }
        }
    }
    // An amount saved with no currency sizes every instrument: stamping it
    // with the chart's own is a move too.
    let mut account = account("WINZ25");
    declare(&mut account, None, [Some("0.2"), Some("1"), Some("BRL")]).expect("declared");
    account.set_risk_settings(RiskSettings {
        basis: RiskBasis::Amount,
        amount: dec("50"),
        ..RiskSettings::default()
    });
    let lower = RiskEdit::parse(RiskEditText {
        amount: Some("40"),
        ..text("amount")
    })
    .expect("valid edit");
    assert_eq!(
        account.apply_risk_edit(lower, Actor::Agent),
        Err(PaperError::refused(
            "an agent may not move the risk per trade to another currency - only the trader can"
        ))
    );
}
/// `WINZ25` on `feed`, under a catalog pricing the WIN series at 0.2 BRL
/// with a minimum of 2 on every feed, and `WINZ25` at 0.5 BRL with a
/// minimum of 5 on feed `b`.
fn catalog_account(feed: &str) -> PaperAccount {
    let catalog = crate::instruments::InstrumentCatalog::parse(
        r#"
version = 1
[instruments.WIN]
series = "b3"
currency = "BRL"
point_value = "0.2"
size_step = "1"
min_size = "2"
[instruments.WINZ25]
feeds = ["b"]
currency = "BRL"
point_value = "0.5"
size_step = "1"
min_size = "5"
"#,
    )
    .expect("fixture catalog");
    let mut account = account("WINZ25");
    account.set_pnl_settings(crate::pnl::PnlSettings {
        catalog: std::sync::Arc::new(catalog),
        ..crate::pnl::PnlSettings::default()
    });
    account.set_feed(feed);
    account
}

#[test]
fn an_agent_may_raise_what_a_point_is_worth_but_never_shrink_the_risk_it_measures() {
    use crate::route::Actor;
    // Each row opens WINZ25 with no catalog (`feed` `None`) or on that feed
    // of [`catalog_account`], has the trader declare `declared` BRL a point
    // when named, then declares `money`: `None` goes for anyone, a sentence
    // is what an agent is refused with; the trader's goes always.
    type Row<'a> = (
        &'a str,
        Option<&'a str>,
        Option<&'a str>,
        MoneyText<'a>,
        Option<&'a str>,
    );
    let cases: [Row<'_>; 11] = [
        (
            "a higher point value",
            None,
            Some("0.2"),
            [Some("0.4"), Some("1"), Some("BRL")],
            None,
        ),
        (
            "another size step",
            None,
            Some("0.2"),
            [Some("0.2"), Some("5"), Some("BRL")],
            None,
        ),
        (
            "a lower point value",
            None,
            Some("0.2"),
            [Some("0.1"), Some("1"), Some("BRL")],
            Some("an agent may not lower what a point of WINZ25 is worth below 0.2 BRL"),
        ),
        (
            "another currency",
            None,
            Some("0.2"),
            [Some("0.2"), Some("1"), Some("USD")],
            Some(
                "an agent may not move WINZ25's point value to another currency - only the trader can",
            ),
        ),
        (
            "a cleared declaration",
            None,
            Some("0.2"),
            [None, None, None],
            Some("an agent may not clear what a point of WINZ25 is worth - only the trader can"),
        ),
        (
            "a raise on this feed that lowers feed b's catalog money",
            Some("a"),
            None,
            [Some("0.3"), Some("1"), Some("BRL")],
            Some("on feed b: an agent may not lower what a point of WINZ25 is worth below 0.5 BRL"),
        ),
        (
            "a first declaration from a feed with a looser catalog minimum",
            Some("a"),
            None,
            [Some("0.5"), Some("1"), Some("BRL")],
            None,
        ),
        (
            "a first declaration no feed's catalog is above",
            Some("b"),
            None,
            [Some("0.5"), Some("1"), Some("BRL")],
            None,
        ),
        (
            "a clear onto this feed's looser catalog minimum",
            Some("a"),
            Some("0.2"),
            [None, None, None],
            Some("an agent may not relax WINZ25's size limits - only the trader can"),
        ),
        (
            "a clear onto this feed's cheaper catalog money",
            Some("a"),
            Some("0.4"),
            [None, None, None],
            Some("an agent may not lower what a point of WINZ25 is worth below 0.4 BRL"),
        ),
        (
            "a clear only another feed's catalog money is below",
            Some("b"),
            Some("0.4"),
            [None, None, None],
            Some(
                "on a feed no catalog entry names: an agent may not lower what a point of WINZ25 is worth below 0.4 BRL",
            ),
        ),
    ];
    for (name, feed, declared, money, refusal) in cases {
        for actor in [Actor::Agent, Actor::Trader] {
            let mut account = feed.map_or_else(|| account("WINZ25"), catalog_account);
            if let Some(point_value) = declared {
                declare(
                    &mut account,
                    None,
                    [Some(point_value), Some("1"), Some("BRL")],
                )
                .expect("declared");
            }
            let before = account.instrument_money().clone();
            let [point_value, size_step, currency] = money;
            let edit = (account.money_edit(None, point_value, size_step, currency))
                .expect("a valid declaration");
            let refused = refusal.filter(|_| actor == Actor::Agent);
            assert_eq!(
                account.apply_money_edit(edit, actor),
                refused.map_or(Ok(()), |sentence| Err(PaperError::refused(sentence))),
                "{name} {actor:?}"
            );
            if refused.is_some() {
                assert_eq!(
                    account.instrument_money(),
                    &before,
                    "{name}: a refusal changes nothing"
                );
            }
        }
    }
    // A clear onto catalog money with no maximum lifts the trader's cap.
    let mut capped_account = catalog_account("a");
    declare(
        &mut capped_account,
        None,
        [Some("0.2"), Some("1"), Some("BRL")],
    )
    .expect("declared");
    let mut capped = capped_account.instrument_money().clone();
    capped.get_mut("WINZ25").expect("declared").max_size = Some(dec("10"));
    capped_account.set_instrument_money(capped);
    let clear = (capped_account.money_edit(None, None, None, None)).expect("a valid clear");
    assert_eq!(
        capped_account.apply_money_edit(clear, Actor::Agent),
        Err(PaperError::refused(
            "an agent may not relax WINZ25's size limits - only the trader can"
        ))
    );
    // A first declaration gives the risk something to measure: it tightens.
    let mut account = account("WINZ25");
    let edit = (account.money_edit(None, Some("0.2"), Some("1"), Some("BRL")))
        .expect("a valid declaration");
    account
        .apply_money_edit(edit, Actor::Agent)
        .expect("an agent's first declaration");
}

#[test]
fn a_first_declaration_keeps_the_strictest_catalog_minimum_of_any_feed() {
    let mut account = catalog_account("a");
    let edit = (account.money_edit(None, Some("0.5"), Some("1"), Some("BRL")))
        .expect("a valid declaration");
    account
        .apply_money_edit(edit, crate::route::Actor::Agent)
        .expect("no feed's catalog money is above it");
    let money = &account.instrument_money()["WINZ25"];
    assert_eq!(
        (money.min_size, money.max_size),
        (dec("5"), None),
        "feed b's catalog minimum stands, not feed a's nor the size step"
    );
}

/// An amount typed on the ticket's draft is stamped with the currency of the
/// instrument it was typed on; with the lock on, an entry on an instrument
/// in another currency is then refused, not sized as if the amount were in
/// that currency.
#[test]
fn an_amount_typed_on_a_brl_instrument_is_stamped_brl_and_refused_on_usd() {
    let mut account = account("WINZ25");
    declare(&mut account, None, [Some("0.2"), Some("1"), Some("BRL")]).expect("declared");
    declare(
        &mut account,
        Some("ESZ5"),
        [Some("50"), Some("1"), Some("USD")],
    )
    .expect("declared");
    let mut draft = account.risk_draft();
    draft.settings.basis = RiskBasis::Amount;
    draft.settings.amount = dec("100");
    account.apply_risk_draft(draft);
    let risk = account.risk_settings();
    assert_eq!(risk.amount_currency, Currency::new("BRL"));
    assert!(risk.lock, "the lock stands by default");

    account.set_symbol("ESZ5");
    account.seed(&quantick_engine::Trade {
        agg_id: 0,
        timestamp_ms: 0,
        price: dec("100"),
        quantity: Decimal::ONE,
        side: quantick_engine::Side::Buy,
    });
    let intent = quantick_trading::OrderIntent::market(quantick_engine::Side::Buy, Decimal::ONE)
        .with_bracket(quantick_trading::Bracket::whole(Some(dec("99")), None));
    assert_eq!(
        account.risk_refusal_for(&intent).as_deref(),
        Some(
            "risk budget is 100 BRL; this instrument trades in USD - nothing here converts \
             between currencies. Set a risk in USD, or turn the lock off."
        )
    );
}

/// A declaration typed on the ticket's draft over this feed's catalog money
/// keeps the strictest minimum any feed reads the symbol with.
#[test]
fn the_tickets_declaration_keeps_the_strictest_minimum_of_another_feed() {
    let mut account = catalog_account("a");
    let mut draft = account.risk_draft();
    let seeded = draft.seeded.clone();
    assert_eq!(seeded.as_ref().map(|money| money.min_size), Some(dec("2")));
    let typed = InstrumentMoney::declared(("BRL", dec("0.2"), dec("1")), seeded.as_ref());
    draft
        .book
        .insert("WINZ25".to_owned(), typed.expect("whole"));
    account.apply_risk_draft(draft);
    let money = &account.instrument_money()["WINZ25"];
    assert_eq!(
        (money.min_size, money.max_size),
        (dec("5"), None),
        "feed b's minimum of 5 stands on feed a's tab"
    );
}
