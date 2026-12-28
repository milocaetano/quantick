use super::*;

/// The presets of one bank file's text, migrated as the bank loads them.
fn load(text: &str) -> BTreeMap<String, StoredPreset> {
    #[derive(Deserialize)]
    struct Bank {
        presets: BTreeMap<String, StoredPreset>,
    }
    let mut presets = toml::from_str::<Bank>(text).expect("parses").presets;
    adopt_vintage_floors(&mut presets);
    presets
}

fn round_trip(preset: &StoredPreset) -> StoredPreset {
    toml::from_str(&toml::to_string(preset).expect("serialises")).expect("parses")
}

#[test]
fn the_starting_point_compiles_with_the_elephant_floor() {
    let compiled = StoredPreset::starting_point(Side::Buy)
        .to_kernel()
        .expect("shipped defaults compile");
    let (params, force) = (compiled.params, compiled.force);
    assert_eq!(params.side, Side::Buy);
    assert_eq!(params.rearm, Rearm::OneShot);
    assert_eq!(force.window, 20);
    assert_eq!(
        force.min_range,
        Decimal::from(100),
        "the form's starting point carries the elephant floor"
    );
}

/// A bank written before the body floor existed reads clean with the
/// floor off — the optional-field contract that keeps the version at 1.
#[test]
fn a_pre_floor_bank_row_reads_with_the_floor_off() {
    let bank = load(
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
    );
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

    let mut negative = StoredPreset::starting_point(Side::Buy);
    negative.min_range = "-5".to_owned();
    assert!(
        negative.to_kernel().is_none(),
        "a negative floor is refused whole"
    );
}

#[test]
fn a_trigger_this_build_cannot_execute_is_refused() {
    let mut unknown = StoredPreset::starting_point(Side::Sell);
    unknown.trigger = "bei".to_owned();
    assert!(
        unknown.to_kernel().is_none(),
        "a trigger this build cannot execute is refused, not approximated"
    );
}

/// A bank written before the alarm existed reads clean and **silent**.
/// The whole reason the alarm fields are optional: a saved preset must
/// not start making noise because the app was updated.
#[test]
fn a_pre_alarm_bank_row_reads_with_the_alarm_off() {
    let bank = load(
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
    );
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
}

/// Every alarm setting survives the round trip to disk. A preset saved
/// as "critical, from 70%, every 45s" that comes back as anything else
/// is an alarm the trader cannot rely on.
#[test]
fn the_alarm_settings_round_trip_through_the_bank() {
    let mut saved = StoredPreset::starting_point(Side::Sell);
    saved.alarm = true;
    saved.alarm_when = "share".to_owned();
    saved.alarm_share_percent = 70;
    saved.alarm_repeat = "cooldown".to_owned();
    saved.alarm_cooldown_secs = 45;
    saved.alarm_sound = AlertSound::Critical.token().to_owned();
    saved.alarm_play_secs = Some(5);
    saved.alarm_only = true;

    let reloaded = round_trip(&saved);
    assert_eq!(reloaded, saved);

    let compiled = reloaded.to_kernel().expect("the alarm row compiles");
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
}

/// A library clip is named in a preset by its file stem, and compiles
/// to the clip — the whole reason the tokens are the stems. The cut
/// rides along, and a row that stores no cut serialises without the
/// field rather than with a zero a future reader would have to
/// interpret.
#[test]
fn a_library_clip_is_a_preset_sound_like_any_other() {
    let mut saved = StoredPreset::starting_point(Side::Sell);
    saved.alarm = true;
    saved.alarm_sound = "rainforest".to_owned();
    saved.alarm_play_secs = Some(8);
    assert_eq!(round_trip(&saved), saved);
    let alarm = saved.to_kernel().expect("compiles").alarm.expect("on");
    let expected = AlertSound::from_token("rainforest").expect("the clip is shipped");
    assert!(expected.can_be_cut());
    assert_eq!(alarm.cue, Cue::cut_after(expected, 8));

    let mut uncut = StoredPreset::starting_point(Side::Sell);
    uncut.alarm = true;
    uncut.alarm_sound = "short-beep".to_owned();
    uncut.alarm_play_secs = None;
    let text = toml::to_string(&uncut).expect("serialises");
    assert!(
        !text.contains("alarm_play_secs"),
        "no cut, no field: {text}"
    );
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

    // And ticking the one checkbox gives the defaults, not a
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
    let clip = AlertSound::from_token("short-beep").expect("shipped");
    assert_eq!(alarm.cue, Cue::cut_after(clip, 2));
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
    let bank = load(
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
    );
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
    let bank = load(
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
    );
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
    let bank = load(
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
    );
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
}

/// A preset this build wrote carries only the current key, so the
/// vintage field never grows into the file it was added to read.
#[test]
fn a_freshly_saved_preset_writes_only_the_current_floor_key() {
    let written = toml::to_string(&StoredPreset::starting_point(Side::Sell)).expect("serialises");
    assert!(written.contains("min_range = \"100\""));
    assert!(
        !written.contains("min_body"),
        "the vintage key is read, never written: {written}"
    );
}
