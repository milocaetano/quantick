use super::*;

/// The risk lock refuses an oversized entry, and says so through the
/// outbox rather than by reaching for a toast lane it does not own.
#[test]
fn the_lock_refuses_through_the_outbox() {
    let dir = ScratchDir::new("account-risk-refusal");
    let mut account = account(&dir, "WIN$N");
    account.seed(&print(0, 100));

    // The lock measures money, so the instrument's has to be declared -
    // WIN$N's, twenty centavos a point.
    let mut book = InstrumentBook::new();
    book.insert(
        "WIN$N".to_owned(),
        InstrumentMoney {
            point_value: Decimal::new(20, 2),
            size_step: Decimal::ONE,
            min_size: Decimal::ONE,
            max_size: None,
            currency: Currency::new("BRL").expect("BRL"),
            source: MoneySource::Declared,
        },
    );
    account.set_instrument_money(book);
    let mut risk = account.risk_settings().clone();
    risk.basis = RiskBasis::Amount;
    risk.amount = Decimal::from(1);
    account.set_risk_settings(risk);

    // 99 points of stop x 0.20 x 1000 contracts is far past a 1 BRL budget.
    let intent = OrderIntent::market(Side::Buy, Decimal::from(1000))
        .with_bracket(Bracket::whole(Some(Decimal::from(1)), None));
    let events = account.place_intent(intent);

    assert!(events.is_empty(), "nothing reached the venue");
    assert!(
        account.peek_toast().is_some(),
        "and the refusal is waiting in the outbox, not on a lane"
    );
}

/// The refusal sentence the trader reads carries no run of stray spaces.
///
/// A lost line continuation once left eighteen of them before "turn", and the
/// move out of `app` kept them byte for byte rather than change a sentence
/// mid-move. The whole wording is pinned here so they cannot come back.
#[test]
fn the_refusal_sentence_has_no_stray_spaces() {
    let brl = Currency::new("BRL").expect("BRL");
    let refusal = RiskRefusal::OverBudget {
        risk: Money::new(Decimal::new(1980, 2), brl.clone()),
        budget: Money::new(Decimal::ONE, brl),
    };

    assert_eq!(
        refusal.sentence(),
        "this order risks 19.8 BRL - over your 1 BRL risk per trade. Raise the risk, or set the trading lock to warn."
    );
    assert!(
        !refusal.sentence().contains("  "),
        "no run of two spaces survives: {}",
        refusal.sentence()
    );
}

/// No refusal sentence this crate hands a reader carries a run of spaces.
///
/// The same lost line continuation that left eighteen spaces in the risk
/// lock's sentence left a run in `BudgetRefusal::AmountInAnotherCurrency`
/// too, and both reach the same two readers - the ticket's toast and the
/// control plane's error. So the guard is per class and not per literal: it
/// walks every `BudgetRefusal` variant beside [`RiskRefusal::sentence`], and
/// a variant added later is covered by this test instead of needing a
/// hand-written literal beside it.
#[test]
fn no_refusal_sentence_carries_a_run_of_spaces() {
    let brl = Currency::new("BRL").expect("BRL");
    let usd = Currency::new("USD").expect("USD");

    let risk_refusal = RiskRefusal::OverBudget {
        risk: Money::new(Decimal::new(1980, 2), brl.clone()),
        budget: Money::new(Decimal::ONE, brl.clone()),
    };
    let mismatch_refusal = RiskRefusal::InAnotherCurrency {
        budget: Money::new(Decimal::from(100), brl.clone()),
        instrument: usd.clone(),
    };

    let mismatch = BudgetRefusal::AmountInAnotherCurrency {
        budget: Money::new(Decimal::from(100), brl.clone()),
        instrument: usd.clone(),
    };
    assert_eq!(
        mismatch.sentence(),
        "risk budget is 100 BRL; this instrument trades in USD - nothing here converts \
         between currencies. Set a risk in USD to size on it.",
        "the currency mismatch wording is pinned, tidied"
    );

    let budget_refusals = every_budget_refusal(&brl, &usd);
    let risk_refusals = [risk_refusal.sentence(), mismatch_refusal.sentence()];
    let sentences = (risk_refusals
        .into_iter()
        .map(|sentence| ("RiskRefusal", sentence)))
    .chain(
        budget_refusals
            .iter()
            .map(|refusal| ("BudgetRefusal", refusal.sentence())),
    );
    for (owner, sentence) in sentences {
        assert!(
            !sentence.contains("  "),
            "{owner} hands the reader a run of two spaces: {sentence}"
        );
    }
}

/// A launch hook's risk stands from construction and says so, and the
/// money it declared lands on the first symbol the host names.
#[test]
fn a_risk_hook_is_told_rather_than_read() {
    let dir = ScratchDir::new("account-risk-hook");
    let hook = crate::risk_sizing::parse_hook("100:0.20:1:BRL").expect("a valid hook spec");
    let mut account = PaperAccount::with_trades_dir(dir.path().to_path_buf()).with_risk_hook(hook);
    assert!(
        account.risk_from_hook(),
        "the host must not restore over it"
    );
    assert_eq!(account.risk_settings().amount, Decimal::from(100));
    assert!(
        account.instrument_money().is_empty(),
        "no symbol to key it by yet"
    );
    account.set_symbol("WIN$N");
    assert_eq!(
        account
            .instrument_money()
            .get("WIN$N")
            .map(|money| money.point_value),
        Some(Decimal::new(20, 2)),
        "the hook's money landed on the first symbol"
    );
    account.set_symbol("WDO$N");
    assert!(
        !account.instrument_money().contains_key("WDO$N"),
        "and only on the first"
    );
}

/// The launch hooks a host reads and tells: a parsed spec stands the risk
/// up, a spec that does not parse leaves it off and comes back refused, and
/// the demo flag is independent of both.
#[test]
fn launch_hooks_apply_or_refuse_the_risk_and_set_the_demo() {
    /// Row, risk spec, demo flag, risk standing, refused spec.
    type Row = (
        &'static str,
        Option<&'static str>,
        bool,
        bool,
        Option<&'static str>,
    );
    let rows: [Row; 5] = [
        ("no hooks", None, false, false, None),
        ("valid risk", Some("100"), false, true, None),
        ("rejected risk", Some("lots"), false, false, Some("lots")),
        ("demo only", None, true, false, None),
        ("rejected risk with demo", Some("0"), true, false, Some("0")),
    ];
    for (row, risk, demo, risk_on, refused) in rows {
        let dir = ScratchDir::new("account-launch-hooks");
        let (account, rejected) =
            PaperAccount::with_trades_dir(dir.path().to_path_buf()).with_launch_hooks(risk, demo);
        assert_eq!(account.risk_from_hook(), risk_on, "{row}: risk standing");
        assert_eq!(
            rejected.map(|rejected| rejected.value),
            refused.map(str::to_owned),
            "{row}: refusal"
        );
        assert_eq!(account.demo.is_some(), demo, "{row}: demo");
    }
}

/// A bot or the backtest branches on a refusal without reading English:
/// `try_place_intent` answers with the typed refusal and posts nothing,
/// while `place_intent` posts the same sentence the refusal carries.
#[test]
fn a_refusal_is_typed_for_a_caller_and_worded_for_the_trader() {
    let dir = ScratchDir::new("account-typed-refusal");
    let mut account = account(&dir, "WIN$N");
    account.seed(&print(0, 100));
    let mut book = InstrumentBook::new();
    book.insert(
        "WIN$N".to_owned(),
        InstrumentMoney {
            point_value: Decimal::new(20, 2),
            size_step: Decimal::ONE,
            min_size: Decimal::ONE,
            max_size: None,
            currency: Currency::new("BRL").expect("BRL"),
            source: MoneySource::Declared,
        },
    );
    account.set_instrument_money(book);
    let mut risk = account.risk_settings().clone();
    risk.basis = RiskBasis::Amount;
    risk.amount = Decimal::from(1);
    account.set_risk_settings(risk);
    let intent = || {
        OrderIntent::market(Side::Buy, Decimal::from(1000))
            .with_bracket(Bracket::whole(Some(Decimal::from(1)), None))
    };

    let Err(EntryRefusal::Risk(refusal)) = account.try_place_intent(intent()) else {
        panic!("99 points x 0.20 x 1000 is past a 1 BRL budget");
    };
    let RiskRefusal::OverBudget { risk, budget } = &refusal else {
        panic!("one currency: over the budget, {refusal:?}");
    };
    assert_eq!(budget.amount, Decimal::from(1));
    assert_eq!(risk.amount, Decimal::from(19_800));
    assert_eq!(risk.currency.code(), "BRL");
    assert!(
        account.peek_toast().is_none(),
        "a typed refusal posts nothing"
    );
    assert!(account.is_flat(), "and nothing reached the venue");
    assert!(
        account.try_place_intent(intent()).is_err(),
        "asking twice is safe: still refused, still nothing placed"
    );

    assert!(account.place_intent(intent()).is_empty());
    assert_eq!(
        account.peek_toast().map(String::as_str),
        Some(format!("SIM: {}", refusal.sentence()).as_str()),
        "the toast is the refusal's own sentence"
    );
}

/// A reprice the venue refuses leaves the order where it was.
#[test]
fn a_refused_reprice_leaves_the_order_resting() {
    let dir = ScratchDir::new("account-amend-refused");
    let mut account = account(&dir, "AMNRX");
    account.seed(&print(0, 100));
    let id = rest_limit(&mut account, 95);

    // A buy limit above the market would fill at once, so it is not a
    // resting price.
    let events = account.amend_order_price(id, Decimal::from(105));

    assert!(
        matches!(events.as_slice(), [VenueEvent::Rejected(_)]),
        "the venue refuses: {events:?}"
    );
    assert_eq!(
        account.working_orders()[0].price,
        Some(Decimal::from(95)),
        "and the order stays at its price"
    );
}

/// A reverse opens a position, so the risk lock measures the leg it opens
/// like any entry: refused with the entry's own sentence while the lock
/// stands, nothing reaching the venue, and let through once it is lifted.
#[test]
fn the_risk_lock_refuses_a_reverse_it_would_refuse_as_an_entry() {
    let dir = ScratchDir::new("account-reverse-lock");
    let mut account = account(&dir, "WIN$N");
    account.seed(&print(0, 100));
    account.place_intent(OrderIntent::market(Side::Buy, Decimal::from(1000)));
    account.on_trade(&print(1, 100));
    assert_eq!(account.venue().position().map(|p| p.side), Some(Side::Buy));
    let mut book = InstrumentBook::new();
    book.insert(
        "WIN$N".to_owned(),
        InstrumentMoney {
            point_value: Decimal::new(20, 2),
            size_step: Decimal::ONE,
            min_size: Decimal::ONE,
            max_size: None,
            currency: Currency::new("BRL").expect("BRL"),
            source: MoneySource::Declared,
        },
    );
    account.set_instrument_money(book);
    let mut risk = account.risk_settings().clone();
    risk.basis = RiskBasis::Amount;
    risk.amount = Decimal::from(1);
    account.set_risk_settings(risk);
    // A short of 1000 stopped 99 points above is far past a 1 BRL budget.
    let stop = Bracket::whole(Some(Decimal::from(199)), None);

    account.reverse_position(stop);
    account.on_trade(&print(2, 100));
    let position = account.venue().position().expect("still open");
    assert_eq!(
        (position.side, position.quantity),
        (Side::Buy, Decimal::from(1000)),
        "the refused flip never reached the venue"
    );
    let toast = account.peek_toast().expect("the refusal is said");
    assert!(toast.starts_with("SIM: "), "{toast}");

    account.set_trading_lock(crate::scratch::warn_lock());
    account.reverse_position(stop);
    account.on_trade(&print(3, 100));
    let position = account.venue().position().expect("flipped");
    assert_eq!(
        (position.side, position.quantity),
        (Side::Sell, Decimal::from(1000)),
        "in warn mode, the same flip goes through"
    );
}

/// The position card's stop and target read what the position would at
/// each level, in the same words as the open P&L beside them.
#[test]
fn the_brackets_read_what_the_position_would_at_each_level() {
    let dir = ScratchDir::new("account-bracket-pnl");
    let mut account = account(&dir, "WINZ26");
    account.seed(&print(0, 100));
    assert_eq!(account.bracket_pnl(), [None, None], "flat: no legs");
    let mut book = InstrumentBook::new();
    book.insert(
        "WINZ26".to_owned(),
        InstrumentMoney {
            point_value: Decimal::new(20, 2),
            size_step: Decimal::ONE,
            min_size: Decimal::ONE,
            max_size: None,
            currency: Currency::new("BRL").expect("BRL"),
            source: MoneySource::Declared,
        },
    );
    account.set_instrument_money(book);
    let intent = OrderIntent::market(Side::Buy, Decimal::from(2)).with_bracket(Bracket::whole(
        Some(Decimal::from(90)),
        Some(Decimal::from(120)),
    ));
    let events = account.place_intent(intent);
    account.handle_events(events);
    account.on_trade(&print(1, 100));
    let [stop, target] = account.bracket_pnl();
    assert_eq!(
        stop,
        Some((Decimal::from(90), "-4.00 BRL · -10 pts × 2".to_owned())),
        "ten points against two contracts at 0.20 a point"
    );
    assert_eq!(
        target,
        Some((Decimal::from(120), "+8.00 BRL · +20 pts × 2".to_owned()))
    );
}

/// The ticket's offsets become a bracket around the reference, mirrored
/// for a sell, and one unreadable box stands the whole armed bracket down
/// rather than projecting the other leg alone.
#[test]
fn one_unreadable_offset_stands_the_whole_bracket_down() {
    let dir = ScratchDir::new("account-offsets");
    let mut account = unnamed(&dir);
    account.seed(&print(0, 100));
    let reference = Decimal::from(100);
    let mut ticket = crate::desk::Ticket {
        stop_offset_text: "2".to_owned(),
        profit_offset_text: "5".to_owned(),
        ..crate::desk::Ticket::default()
    };
    let sell = ticket.parse_bracket(Side::Sell, reference).expect("read");
    assert_eq!(sell.stop_loss(), Some(Decimal::from(102)));
    assert_eq!(sell.take_profit(), Some(Decimal::from(95)));
    let env = |ticket: &crate::desk::Ticket| AccountEnv {
        ruler_levels: None,
        form: ticket.form(),
    };
    let both = account.armed_bracket(Side::Buy, reference, Decimal::ONE, &env(&ticket));
    assert_eq!(both.stop_loss(), Some(Decimal::from(98)));
    assert_eq!(both.take_profit(), Some(Decimal::from(105)));

    ticket.stop_offset_text = "abc".to_owned();
    let spoiled = account.armed_bracket(Side::Buy, reference, Decimal::ONE, &env(&ticket));
    assert_eq!(spoiled.stop_loss(), None);
    assert_eq!(spoiled.take_profit(), None, "the readable target goes too");
}

/// With the lock on, a fixed amount in one currency refuses an entry on an
/// instrument trading in another - on the ticket's hand path and on a named
/// order alike - rather than let it by unjudged. A percent of the capital
/// declared in the instrument's currency, and the lock off, change nothing.
#[test]
fn the_lock_refuses_an_entry_against_an_amount_in_another_currency() {
    let dir = ScratchDir::new("account-risk-other-currency");
    let mut account = account(&dir, "ESZ5");
    account.seed(&print(0, 100));
    let usd = Currency::new("USD").expect("USD");
    let mut book = InstrumentBook::new();
    book.insert(
        "ESZ5".to_owned(),
        InstrumentMoney {
            point_value: Decimal::from(50),
            size_step: Decimal::ONE,
            min_size: Decimal::ONE,
            max_size: None,
            currency: usd.clone(),
            source: MoneySource::Declared,
        },
    );
    account.set_instrument_money(book);
    let mut risk = account.risk_settings().clone();
    risk.basis = RiskBasis::Amount;
    risk.amount = Decimal::from(100);
    risk.amount_currency = Currency::new("BRL");
    assert_eq!(
        account.lock_mode(),
        crate::trading_lock::LockMode::Refuse,
        "refuse until warn is set"
    );
    account.set_risk_settings(risk.clone());
    let intent = || {
        OrderIntent::market(Side::Buy, Decimal::ONE)
            .with_bracket(Bracket::whole(Some(Decimal::from(99)), None))
    };

    let sentence = "risk budget is 100 BRL; this instrument trades in USD - nothing here \
                    converts between currencies. Set a risk in USD to size on it.";
    let (state, blocks) = account.risk_report(&plain_env());
    assert!(blocks, "the ticket's entry is refused");
    assert_eq!(state.sentence(), sentence);
    let ticket = Bracket::whole(Some(Decimal::from(99)), None);
    let sized = account.entry_size(Side::Buy, Decimal::from(100), ticket, &plain_env(), false);
    assert_eq!(sized, None, "a hand entry sends nothing");
    assert_eq!(
        account.peek_toast().map(String::as_str),
        Some(format!("SIM: {sentence}").as_str())
    );
    let Err(EntryRefusal::Risk(refusal)) = account.try_place_intent(intent()) else {
        panic!("a named order against a BRL budget on a USD instrument is refused");
    };
    assert_eq!(
        refusal,
        RiskRefusal::InAnotherCurrency {
            budget: Money::new(Decimal::from(100), Currency::new("BRL").expect("BRL")),
            instrument: usd.clone(),
        }
    );
    assert_eq!(
        refusal.sentence(),
        "risk budget is 100 BRL; this instrument trades in USD - nothing here converts \
         between currencies. Set a risk in USD, or set the trading lock to warn."
    );
    assert!(account.is_flat(), "nothing reached the venue");

    let mut percent = risk.clone();
    percent.basis = RiskBasis::PercentOfCapital;
    percent.percent = Decimal::ONE;
    account.set_risk_settings(percent);
    account.set_capital(crate::risk_sizing::Capital::from([(
        "USD".to_owned(),
        Decimal::from(10_000),
    )]));
    assert!(
        !account.risk_report(&plain_env()).1,
        "a percent risk is not affected"
    );
    assert_eq!(
        account.risk_refusal(&intent()),
        None,
        "50 USD inside 100 USD"
    );

    account.set_risk_settings(risk);
    account.set_trading_lock(crate::scratch::warn_lock());
    let (state, blocks) = account.risk_report(&plain_env());
    assert!(!blocks, "warn mode refuses nothing");
    assert_eq!(
        state.sentence(),
        sentence,
        "and still says why nothing is sized"
    );
    let events = (account.try_place_intent(intent())).expect("warn mode admits it");
    assert!(!events.is_empty(), "the entry reached the venue");
}
