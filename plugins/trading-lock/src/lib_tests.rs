use super::*;

/// A quiet simulator day of WIN with every rule off.
fn day() -> Day {
    let here = RouteToday {
        place: "SIM WIN".to_owned(),
        result: "0".to_owned(),
        loss: "0".to_owned(),
        loss_left: None,
        size_allowed: None,
        losing_streak: 0,
        pause_left_ms: None,
        locked: false,
        rule: None,
        why: None,
    };
    Day {
        replay: false,
        edited: false,
        edits_today: false,
        warns: false,
        loss_limit: None,
        loss_basis: "net result",
        stop_limit: None,
        pause: None,
        routes: vec![here.clone()],
        here,
    }
}

/// The lamp of a day changed by `change`.
fn shown(change: impl FnOnce(&mut Day)) -> Lamp {
    let mut day = day();
    change(&mut day);
    day.routes = vec![day.here.clone()];
    let facts = Facts { day: Some(day) };
    DayLamp.lamp(&facts).expect("a day shows")
}

/// The rule that stands and what is left of a pause.
fn stands(day: &mut Day, rule: &'static str, pause_left_ms: Option<i64>) {
    day.here.locked = true;
    day.here.rule = Some(rule);
    day.here.pause_left_ms = pause_left_ms;
}

#[test]
fn the_word_the_tone_and_each_routes_line_follow_the_rule_that_stands() {
    let warned = |day: &mut Day, rule| {
        day.warns = true;
        stands(day, rule, None);
    };
    type Change = Box<dyn FnOnce(&mut Day)>;
    let rows: [(Change, Tone, &str, &str); 8] = [
        (Box::new(|_| ()), Tone::Calm, "DAY", ""),
        (
            Box::new(|day| stands(day, "pause", Some(161_000))),
            Tone::Wait,
            "PAUSE 02:41",
            " - pause 02:41",
        ),
        // Rounded up, and past an hour.
        (
            Box::new(|day| stands(day, "pause", Some(3_600_001))),
            Tone::Wait,
            "PAUSE 1:00:01",
            " - pause 1:00:01",
        ),
        (
            Box::new(|day| stands(day, "daily_loss", Some(161_000))),
            Tone::Stop,
            "LOCKED",
            " - locked",
        ),
        (
            Box::new(move |day| warned(day, "cutoff")),
            Tone::Stop,
            "WARNING",
            " - locked",
        ),
        (
            Box::new(move |day| warned(day, "manual")),
            Tone::Stop,
            "LOCKED",
            " - locked",
        ),
        // The lock cannot answer.
        (
            Box::new(|day| day.here.locked = true),
            Tone::Stop,
            "LOCKED",
            " - locked",
        ),
        (
            Box::new(|day| {
                day.loss_limit = Some("100".to_owned());
                day.here.loss = "70".to_owned();
            }),
            Tone::Near,
            "DAY",
            "",
        ),
    ];
    for (change, tone, word, state) in rows {
        let lamp = shown(change);
        assert_eq!((lamp.tone, &*lamp.word), (tone, word));
        let lines = lamp.card.expect("a card").lines;
        assert_eq!(lines, [format!("SIM WIN  day 0{state}")], "{word}");
    }
}

#[test]
fn the_card_words_each_rule_on_and_what_a_breach_does_in_warn_mode() {
    let lamp = shown(|day| {
        day.warns = true;
        day.stop_limit = Some("500".to_owned());
        day.pause = Some((2, 10));
        day.here.pause_left_ms = Some(60_000);
        day.here.size_allowed = Some("3".to_owned());
        day.here.result = "120".to_owned();
    });
    assert_eq!((&*lamp.figures, lamp.fill), ("day +120", None));
    let rows = lamp.card.expect("a card").rows;
    let rows: Vec<_> = (rows.iter())
        .map(|row| (&*row.value, &*row.detail))
        .collect();
    assert_eq!(
        rows,
        [
            ("+120", "pts x contracts, today"),
            ("off", "this rule is off today"),
            (
                "up to 3 contracts",
                "open, working and in-flight orders count"
            ),
            (
                "required, at most 500 pts per contract",
                "an entry without one is warned"
            ),
            ("10 min after 2 losing positions", "01:00 left"),
            (
                "0 in a row",
                "losing closes in a row; a win or a pause starts it over"
            ),
            ("warn only", "a breach lets the order go and says so"),
        ]
    );
}

#[test]
fn without_a_day_there_is_no_lamp_and_every_button_sends_a_listed_call() {
    assert_eq!(DayLamp.lamp(&Facts::default()), None);
    let card = shown(|_| ()).card.expect("a card");
    let sent: Vec<&str> = card.acts.iter().map(|act| act.call).collect();
    assert_eq!(sent, PLUGIN.calls[..2]);
}
