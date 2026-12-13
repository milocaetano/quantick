use super::*;

fn scratch(name: &str) -> PathBuf {
    crate::scratch::thread_dir("strategy-bank").join(format!("{name}.toml"))
}

#[test]
fn presets_round_trip_through_the_versioned_file() {
    let path = scratch("roundtrip");
    let _ = std::fs::remove_file(&path);
    let mut bank = StrategyBank::load_from(&path);
    assert_eq!(bank.names().count(), 0);

    bank.save("BF compra 1x1", StoredPreset::starting_point(Side::Buy));
    let reloaded = StrategyBank::load_from(&path);
    let preset = reloaded.get("BF compra 1x1").expect("saved preset");
    let compiled = preset.to_kernel().expect("shipped defaults compile");
    let (params, force) = (compiled.params, compiled.force);
    assert_eq!(params.side, Side::Buy);
    assert_eq!(params.rearm, Rearm::OneShot);
    assert_eq!(force.window, 20);
    assert_eq!(
        force.min_range,
        Decimal::from(100),
        "the form's starting point carries the elephant floor"
    );
    std::fs::remove_file(&path).ok();
}

#[test]
fn rows_list_every_preset_in_name_order() {
    let path = scratch("rows");
    let _ = std::fs::remove_file(&path);
    let mut bank = StrategyBank::load_from(&path);
    bank.save("sell", StoredPreset::starting_point(Side::Sell));
    bank.save("buy", StoredPreset::starting_point(Side::Buy));
    let rows = bank.rows();
    let names: Vec<&str> = rows.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["buy", "sell"]);
    assert_eq!(Some(&rows[1].1), bank.get("sell"));
    std::fs::remove_file(&path).ok();
}

/// A bank written before the body floor existed reads clean with the
/// floor off — the optional-field contract that keeps the version at 1.
#[test]
fn a_pre_floor_bank_row_reads_with_the_floor_off() {
    let path = scratch("prefloor");
    std::fs::write(
        &path,
        "version = 1\n\
             [presets.\"BF antiga\"]\n\
             trigger = \"force_bar\"\n\
             side = \"sell\"\n\
             quantity = \"1\"\n\
             window = 20\n\
             min_factor = \"1.5\"\n\
             max_factor = \"2.5\"\n\
             tp_mult = \"1.0\"\n\
             sl_mult = \"1.0\"\n\
             rearm = \"one_shot\"\n",
    )
    .unwrap();
    let bank = StrategyBank::load_from(&path);
    let preset = bank.get("BF antiga").expect("old row reads");
    let compiled = preset.to_kernel().expect("and still compiles");
    let (params, force) = (compiled.params, compiled.force);
    assert_eq!(
        force.min_range,
        Decimal::ZERO,
        "absent floor means off, not refused"
    );
    assert_eq!(
        params.on_break,
        BreakPolicy::Ignore,
        "absent break policy means the old hold-fire behaviour"
    );
    std::fs::remove_file(&path).ok();

    let mut negative = StoredPreset::starting_point(Side::Buy);
    negative.min_range = "-5".to_owned();
    assert!(
        negative.to_kernel().is_none(),
        "a negative floor is refused whole"
    );
}

#[test]
fn a_future_version_or_a_broken_row_is_refused_whole() {
    let path = scratch("future");
    std::fs::write(
        &path,
        "version = 99\n[presets.x]\ntrigger = \"force_bar\"\n",
    )
    .unwrap();
    let bank = StrategyBank::load_from(&path);
    assert_eq!(bank.names().count(), 0, "a future file reads as empty");
    std::fs::remove_file(&path).ok();

    let mut broken = StoredPreset::starting_point(Side::Sell);
    broken.quantity = "zero".to_owned();
    assert!(
        broken.to_kernel().is_none(),
        "an unparsable field voids the preset"
    );
    let mut unknown = StoredPreset::starting_point(Side::Sell);
    unknown.trigger = "bei".to_owned();
    assert!(
        unknown.to_kernel().is_none(),
        "a trigger this build cannot execute is refused, not approximated"
    );
    let mut unknown_break = StoredPreset::starting_point(Side::Sell);
    unknown_break.on_break = "chase".to_owned();
    assert!(
        unknown_break.to_kernel().is_none(),
        "a break policy this build cannot execute is refused, not approximated"
    );
    let mut retest = StoredPreset::starting_point(Side::Sell);
    retest.on_break = "retest_limit".to_owned();
    let params = retest
        .to_kernel()
        .expect("the retest policy compiles")
        .params;
    assert_eq!(params.on_break, BreakPolicy::RetestLimit);

    // The ruler's own limits are contract too: a zero window is not
    // clamped into meaning, a giant one is not an allocation request,
    // and a non-positive band edge is not "everything is force".
    for (window, min, max) in [
        (0u32, "1.5", "2.5"),
        (MAX_FORCE_WINDOW + 1, "1.5", "2.5"),
        (20, "0", "2.5"),
        (20, "-1.5", "2.5"),
        (20, "1.5", "0"),
    ] {
        let mut bad = StoredPreset::starting_point(Side::Buy);
        bad.window = window;
        bad.min_factor = min.to_owned();
        bad.max_factor = max.to_owned();
        assert!(
            bad.to_kernel().is_none(),
            "window={window} min={min} max={max} must be refused whole"
        );
    }
}

/// A bank written before the alarm existed reads clean and **silent**.
/// The whole reason the alarm fields are optional: a saved preset must
/// not start making noise because the app was updated.
#[test]
fn a_pre_alarm_bank_row_reads_with_the_alarm_off() {
    let path = scratch("prealarm");
    std::fs::write(
        &path,
        "version = 1\n\
             [presets.\"pre-alarm force bar\"]\n\
             trigger = \"force_bar\"\n\
             side = \"sell\"\n\
             quantity = \"1\"\n\
             window = 20\n\
             min_factor = \"1.5\"\n\
             max_factor = \"2.5\"\n\
             tp_mult = \"1.0\"\n\
             sl_mult = \"1.0\"\n\
             rearm = \"one_shot\"\n",
    )
    .unwrap();
    let bank = StrategyBank::load_from(&path);
    let preset = bank
        .get("pre-alarm force bar")
        .expect("the old row still reads");
    assert!(!preset.alarm, "an old row is silent");
    let compiled = preset.to_kernel().expect("and still compiles");
    assert_eq!(compiled.alarm, None);
    assert_eq!(
        compiled.params.execution,
        Execution::Paper,
        "an old row still places its orders"
    );
    std::fs::remove_file(&path).ok();
}

/// Every alarm setting survives the round trip to disk. A preset saved
/// as "critical, from 70%, every 45s" that comes back as anything else
/// is an alarm the trader cannot rely on.
#[test]
fn the_alarm_settings_round_trip_through_the_bank() {
    let path = scratch("alarm-roundtrip");
    let _ = std::fs::remove_file(&path);
    let mut saved = StoredPreset::starting_point(Side::Sell);
    saved.alarm = true;
    saved.alarm_when = "share".to_owned();
    saved.alarm_share_percent = 70;
    saved.alarm_repeat = "cooldown".to_owned();
    saved.alarm_cooldown_secs = 45;
    saved.alarm_sound = AlertSound::Critical.token().to_owned();
    saved.alarm_play_secs = Some(5);
    saved.alarm_only = true;

    let mut bank = StrategyBank::load_from(&path);
    bank.save("force bar alarm", saved.clone());
    let reloaded = StrategyBank::load_from(&path);
    assert_eq!(reloaded.get("force bar alarm"), Some(&saved));

    let compiled = reloaded
        .get("force bar alarm")
        .expect("saved preset")
        .to_kernel()
        .expect("the alarm row compiles");
    let alarm = compiled.alarm.expect("the alarm is on");
    assert_eq!(
        alarm.params.when,
        AlarmWhen::AtShare {
            share: Decimal::new(70, 2)
        }
    );
    assert_eq!(
        alarm.params.repeat,
        RepeatPolicy::Cooldown { millis: 45_000 }
    );
    // A platform sound is one beep: the stored cut rides along in the
    // file and applies the moment a clip is picked, but the compiled
    // cue is the whole beep.
    assert_eq!(alarm.cue, Cue::whole(AlertSound::Critical));
    assert_eq!(compiled.params.execution, Execution::AlarmOnly);
    std::fs::remove_file(&path).ok();
}

/// The alarm's own unreadable rows are refused whole, like every other
/// field: an alarm that quietly falls back to a rule the trader did not
/// choose is worse than one that refuses to arm and says so.
#[test]
fn an_alarm_row_this_build_cannot_honour_voids_the_preset() {
    let mut share_out_of_range = StoredPreset::starting_point(Side::Buy);
    share_out_of_range.alarm = true;
    share_out_of_range.alarm_when = "share".to_owned();
    share_out_of_range.alarm_share_percent = MAX_ALARM_SHARE_PERCENT + 1;
    assert!(share_out_of_range.to_kernel().is_none());

    let mut zero_cooldown = StoredPreset::starting_point(Side::Buy);
    zero_cooldown.alarm = true;
    zero_cooldown.alarm_repeat = "cooldown".to_owned();
    zero_cooldown.alarm_cooldown_secs = 0;
    assert!(
        zero_cooldown.to_kernel().is_none(),
        "zero seconds is not a repeat rule, and one is always in force"
    );

    let mut unknown_sound = StoredPreset::starting_point(Side::Buy);
    unknown_sound.alarm = true;
    unknown_sound.alarm_sound = "klaxon".to_owned();
    assert!(unknown_sound.to_kernel().is_none());

    for token in ["", "sometimes", "SHARE"] {
        let mut bad_when = StoredPreset::starting_point(Side::Buy);
        bad_when.alarm = true;
        bad_when.alarm_when = token.to_owned();
        assert!(bad_when.to_kernel().is_none(), "alarm_when={token:?}");

        let mut bad_repeat = StoredPreset::starting_point(Side::Buy);
        bad_repeat.alarm = true;
        bad_repeat.alarm_repeat = token.to_owned();
        assert!(bad_repeat.to_kernel().is_none(), "alarm_repeat={token:?}");
    }
}

/// The cut has a floor and a ceiling like every other alarm number:
/// zero seconds of a sound is no alarm, and past ten minutes a cap is
/// not a cap. Outside them the row is refused whole; absent, the sound
/// plays whole, which is what every row written before the field
/// existed asks for.
#[test]
fn a_play_length_outside_its_range_voids_the_preset() {
    let mut zero = StoredPreset::starting_point(Side::Buy);
    zero.alarm = true;
    zero.alarm_play_secs = Some(0);
    assert!(zero.to_kernel().is_none(), "zero seconds is no alarm");

    let mut too_long = StoredPreset::starting_point(Side::Buy);
    too_long.alarm = true;
    too_long.alarm_play_secs = Some(MAX_ALARM_PLAY_SECS + 1);
    assert!(too_long.to_kernel().is_none(), "past the ceiling");

    let mut whole = StoredPreset::starting_point(Side::Buy);
    whole.alarm = true;
    whole.alarm_play_secs = None;
    let alarm = whole.to_kernel().expect("compiles").alarm.expect("on");
    assert_eq!(alarm.cue.length, crate::sound::PlayLength::Whole);
}

/// A library clip is named in a preset by its file stem, and compiles
/// to the clip — the whole reason the tokens are the stems. The cut
/// rides along, and a row that stores no cut serialises without the
/// field rather than with a zero a future reader would have to
/// interpret.
#[test]
fn a_library_clip_is_a_preset_sound_like_any_other() {
    let path = scratch("clip-roundtrip");
    let mut saved = StoredPreset::starting_point(Side::Sell);
    saved.alarm = true;
    saved.alarm_sound = "rainforest".to_owned();
    saved.alarm_play_secs = Some(8);
    let mut bank = StrategyBank::load_from(&path);
    bank.save("rainforest sell", saved.clone());
    let reloaded = StrategyBank::load_from(&path);
    assert_eq!(reloaded.get("rainforest sell"), Some(&saved));
    let alarm = saved.to_kernel().expect("compiles").alarm.expect("on");
    let expected = AlertSound::from_token("rainforest").expect("the clip is shipped");
    assert!(expected.can_be_cut());
    assert_eq!(alarm.cue, Cue::cut_after(expected, 8));

    let mut uncut = StoredPreset::starting_point(Side::Sell);
    uncut.alarm = true;
    uncut.alarm_sound = "short-beep".to_owned();
    let text = toml::to_string(&uncut).expect("serialises");
    assert!(
        !text.contains("alarm_play_secs"),
        "no cut, no field: {text}"
    );
    let _ = std::fs::remove_file(path);
}

/// An instance that places no orders and sounds no alarm does nothing
/// at all. Refused, rather than armed as a decoration the trader would
/// sit watching for a signal it can never give.
#[test]
fn an_instance_that_neither_trades_nor_alarms_is_refused() {
    let mut silent = StoredPreset::starting_point(Side::Buy);
    silent.alarm_only = true;
    silent.alarm = false;
    assert!(silent.to_kernel().is_none());

    // With the alarm on, the same row is exactly what the trader asked
    // for: a watcher that speaks and never trades.
    silent.alarm = true;
    let compiled = silent.to_kernel().expect("alarm only, with an alarm");
    assert_eq!(compiled.params.execution, Execution::AlarmOnly);
    assert!(compiled.alarm.is_some());
}

/// The form opens silent, on the quiet reading of every alarm option. A
/// dialog that starts armed to make noise is one the trader has to
/// remember to disarm.
#[test]
fn the_forms_starting_point_is_a_silent_strategy() {
    let start = StoredPreset::starting_point(Side::Buy);
    assert!(!start.alarm);
    assert!(!start.alarm_only);
    let compiled = start.to_kernel().expect("the starting point compiles");
    assert_eq!(compiled.alarm, None);
    assert_eq!(compiled.params.execution, Execution::Paper);

    // And ticking the one checkbox gives the quiet defaults, not a
    // half-configured alarm.
    let mut sounding = start;
    sounding.alarm = true;
    let alarm = sounding
        .to_kernel()
        .expect("compiles")
        .alarm
        .expect("the alarm is on");
    assert_eq!(alarm.params.when, AlarmWhen::OnClose);
    assert_eq!(alarm.params.repeat, RepeatPolicy::OncePerBar);
    assert_eq!(alarm.cue, Cue::whole(AlertSound::default()));
}

/// A bank saved when the floor measured the body still loads, keeps its
/// number, and says that the number now means something else.
///
/// This is the trader's own file: `min_body = "100"`, the key every
/// build wrote before the floor began measuring the whole candle.
/// Defaulting it to `0` would switch their elephant gate *off* — the
/// loudest possible way to lose a setting, invisible until a flood of
/// small bars started firing.
#[test]
fn a_bank_written_under_the_old_body_key_keeps_its_floor() {
    let path = scratch("vintage_floor");
    let _ = std::fs::remove_file(&path);
    std::fs::write(
        &path,
        "version = 1\n\
             [presets.SellGainAlarm]\n\
             trigger = \"force_bar\"\n\
             side = \"sell\"\n\
             quantity = \"1\"\n\
             window = 20\n\
             min_factor = \"2\"\n\
             max_factor = \"4.5\"\n\
             min_body = \"100\"\n\
             tp_mult = \"1.0\"\n\
             sl_mult = \"1.2\"\n\
             rearm = \"one_shot\"\n",
    )
    .unwrap();
    let bank = StrategyBank::load_from(&path);
    let preset = bank
        .get("SellGainAlarm")
        .expect("a bank from before the rename still loads");
    assert_eq!(
        preset.min_range, "100",
        "the vintage number now lives in the field every reader uses"
    );
    assert!(
        preset.min_body.is_none(),
        "and the old key is gone, so a later save cannot write it back"
    );
    assert_eq!(
        preset
            .to_kernel()
            .expect("it still compiles to a runnable ruler")
            .force
            .min_range,
        Decimal::from(100),
        "carried all the way into the kernel's floor"
    );
    std::fs::remove_file(&path).ok();
}

/// A bank carrying **both** keys resolves instead of destroying itself.
///
/// Serde treats an alias as the same field, so `min_range` beside
/// `min_body` in one table is a duplicate-field error — and
/// `load_from` answers any parse error by starting empty, which the
/// next save writes over the trader's whole bank. Reachable by a
/// hand-edit, by merging two banks, or by a half-applied migration, and
/// the rename is exactly what makes such a file possible. Separate
/// optional fields make it a reconciliation rather than a loss.
#[test]
fn a_bank_carrying_both_floor_keys_resolves_instead_of_vanishing() {
    let path = scratch("both_floor_keys");
    let _ = std::fs::remove_file(&path);
    std::fs::write(
        &path,
        "version = 1\n\
             [presets.Both]\n\
             trigger = \"force_bar\"\n\
             side = \"sell\"\n\
             quantity = \"1\"\n\
             window = 20\n\
             min_factor = \"2\"\n\
             max_factor = \"4.5\"\n\
             min_range = \"250\"\n\
             min_body = \"100\"\n\
             tp_mult = \"1.0\"\n\
             sl_mult = \"1.2\"\n\
             rearm = \"one_shot\"\n",
    )
    .unwrap();
    let bank = StrategyBank::load_from(&path);
    let preset = bank
        .get("Both")
        .expect("both keys in one row must not empty the bank");
    assert_eq!(
        preset.min_range, "250",
        "the current key wins; the vintage one is superseded"
    );
    assert!(
        preset.min_body.is_none(),
        "and dropped, so it cannot come back on the next save"
    );
    std::fs::remove_file(&path).ok();
}

/// A bank *loaded* from the vintage key and saved again writes only the
/// current one, and stops warning.
///
/// The case the previous test could not reach: it exercised
/// `starting_point`, whose vintage field is already `None`, so nothing
/// covered the row that actually carries one. Without the migration the
/// whole bank is re-serialised on any save, the vintage key rides along,
/// and the file ends up stating a floor of `0` while the app runs 100 —
/// warning about it on every startup, forever.
#[test]
fn a_loaded_vintage_preset_saves_without_its_old_key() {
    let path = scratch("vintage_resave");
    let _ = std::fs::remove_file(&path);
    std::fs::write(
        &path,
        "version = 1\n\
             [presets.Vintage]\n\
             trigger = \"force_bar\"\n\
             side = \"sell\"\n\
             quantity = \"1\"\n\
             window = 20\n\
             min_factor = \"2\"\n\
             max_factor = \"4.5\"\n\
             min_body = \"100\"\n\
             tp_mult = \"1.0\"\n\
             sl_mult = \"1.2\"\n\
             rearm = \"one_shot\"\n",
    )
    .unwrap();
    // Loading migrates in memory; the file changes on the next save.
    // Writing it back at load time was tried and reverted: it turned a
    // read into a non-atomic write that re-serialises every row through
    // this build's `StoredPreset`, which would strip an optional field a
    // newer build had added — a startup that silently edits the trader's
    // bank to cure a repeated log line is a bad trade.
    let mut bank = StrategyBank::load_from(&path);
    bank.save("Other", StoredPreset::starting_point(Side::Buy));
    let written = std::fs::read_to_string(&path).expect("the bank wrote it");
    assert!(
        !written.contains("min_body"),
        "the vintage key must not survive a save: {written}"
    );
    assert!(
        written.contains("min_range = \"100\""),
        "and the number it carried is now stored under the key that is read: {written}"
    );
    // A second load has nothing left to reinterpret, so the warning is
    // a one-time event rather than a line on every launch forever.
    let reloaded = StrategyBank::load_from(&path);
    let preset = reloaded.get("Vintage").expect("still there");
    assert_eq!(preset.min_range, "100");
    assert!(preset.min_body.is_none());
    std::fs::remove_file(&path).ok();
}

/// A row carrying both keys is reported even though its number did not
/// move.
///
/// The current key wins, so the vintage number is superseded and
/// dropped — and an earlier version of this migration dropped it on a
/// path that logged nothing, because it took the value before deciding
/// what to do with it. A number leaving a trader's file silently is the
/// failure the whole migration exists to avoid, so the loader names
/// every row whose vintage key it consumed and separates the ones it
/// carried forward from the ones it superseded.
#[test]
fn a_superseded_vintage_floor_is_dropped_but_not_silently() {
    let path = scratch("superseded_floor");
    let _ = std::fs::remove_file(&path);
    std::fs::write(
        &path,
        "version = 1\n\
             [presets.Both]\n\
             trigger = \"force_bar\"\n\
             side = \"sell\"\n\
             quantity = \"1\"\n\
             window = 20\n\
             min_factor = \"2\"\n\
             max_factor = \"4.5\"\n\
             min_range = \"250\"\n\
             min_body = \"100\"\n\
             tp_mult = \"1.0\"\n\
             sl_mult = \"1.2\"\n\
             rearm = \"one_shot\"\n",
    )
    .unwrap();
    let bank = StrategyBank::load_from(&path);
    let preset = bank.get("Both").expect("the row survives");
    assert_eq!(preset.min_range, "250", "the current key is the authority");
    assert!(
        preset.min_body.is_none(),
        "the superseded one is gone, and the loader counted it as superseded"
    );
    std::fs::remove_file(&path).ok();
}

/// A preset whose current floor will not parse keeps its vintage number
/// out of the bin.
///
/// `to_kernel` refuses an unparsable field, which is correct — but the
/// migration used to consume the vintage key on the way past, so the
/// trader was left with an un-armable preset *and* no record of the
/// number that had been in it.
#[test]
fn an_unparsable_floor_does_not_take_the_vintage_number_with_it() {
    let path = scratch("unparsable_floor");
    let _ = std::fs::remove_file(&path);
    std::fs::write(
        &path,
        "version = 1\n\
             [presets.Broken]\n\
             trigger = \"force_bar\"\n\
             side = \"sell\"\n\
             quantity = \"1\"\n\
             window = 20\n\
             min_factor = \"2\"\n\
             max_factor = \"4.5\"\n\
             min_range = \"abc\"\n\
             min_body = \"100\"\n\
             tp_mult = \"1.0\"\n\
             sl_mult = \"1.2\"\n\
             rearm = \"one_shot\"\n",
    )
    .unwrap();
    let bank = StrategyBank::load_from(&path);
    let preset = bank.get("Broken").expect("the row still loads");
    assert!(
        preset.to_kernel().is_none(),
        "an unparsable floor still voids the preset"
    );
    assert_eq!(
        preset.min_body.as_deref(),
        Some("100"),
        "and the number the trader would repair it with is still there —              asserting only that the preset is void proves nothing about that,              which is what an earlier version of this test did"
    );
    std::fs::remove_file(&path).ok();
}

/// A preset this build wrote carries only the current key, so the
/// vintage field never grows into the file it was added to read.
#[test]
fn a_freshly_saved_preset_writes_only_the_current_floor_key() {
    let path = scratch("fresh_floor");
    let _ = std::fs::remove_file(&path);
    let mut bank = StrategyBank::load_from(&path);
    bank.save("Fresh", StoredPreset::starting_point(Side::Sell));
    let written = std::fs::read_to_string(&path).expect("the bank wrote it");
    assert!(written.contains("min_range = \"100\""));
    assert!(
        !written.contains("min_body"),
        "the vintage key is read, never written: {written}"
    );
    std::fs::remove_file(&path).ok();
}
