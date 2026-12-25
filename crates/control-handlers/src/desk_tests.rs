//! The desk and Settings calls through a fake window: each reaches its act
//! once, a write that failed journals nothing, a Settings row settles as its
//! click does, and Agent access never opens from a connection.

use quantick_engine::civil::TzOffset;
use serde_json::json;

use super::*;
use crate::appearance::{Appearance, AppearancePort};
use crate::deal_recorder::DealRecorder;
use crate::test_support::run_call;
use crate::test_support::{FakeAccess, FakeWindow};
use quantick_control_wire::settings_sections::SettingsReadings;

#[derive(Default)]
struct FakeHost {
    section: Option<SettingsSection>,
    saves: usize,
    /// The `saved_only` of each forget.
    forgets: Vec<bool>,
    exports: usize,
    imports: usize,
    reopen: bool,
    write_fails: bool,
    /// What the rows show; each settled act moves it as the window would.
    readings: SettingsReadings,
    settled: Vec<SettingsAct>,
}

/// The fake's desk, lent for one call.
struct Door<'a>(&'a mut FakeHost);

impl Lend<Desk> for FakeHost {
    fn lend(&mut self) -> Option<Box<dyn DeskOwner + '_>> {
        Some(Box::new(Door(self)))
    }
}

/// A host without a desk.
struct NoDesk;
impl Lend<Desk> for NoDesk {
    fn lend(&mut self) -> Option<Box<dyn DeskOwner + '_>> {
        None
    }
}
impl Lend<Appearance> for NoDesk {
    fn lend(&mut self) -> Box<dyn AppearancePort + '_> {
        panic!("only the published spec is read")
    }
}

impl DealRecordingPort for Door<'_> {
    fn deal_recorder(&mut self, _index: usize) -> Option<&mut dyn DealRecorder> {
        None
    }
}

impl SettingsOwner for Door<'_> {
    fn readings(&self) -> SettingsReadings {
        self.0.readings
    }
    fn settle(&mut self, act: SettingsAct) {
        let readings = &mut self.0.readings;
        match act {
            SettingsAct::Timezone(zone) => readings.timezone = zone,
            SettingsAct::PerfReadings(on) => readings.show_perf = on,
            SettingsAct::ProgressiveHistory(on) => readings.progressive_history = on,
            SettingsAct::VenueLeadIn(on) => readings.venue_lead_in = on,
            SettingsAct::RecordDeals(on) => readings.record_deals = on,
            SettingsAct::OpenAppearance => {}
        }
        self.0.settled.push(act);
    }
}

impl DeskOwner for Door<'_> {
    fn act(&mut self, act: DeskAct) -> bool {
        let host = &mut *self.0;
        match act {
            DeskAct::OpenSettings(section) => {
                host.section = Some(section);
                true
            }
            DeskAct::Save(_) => {
                host.saves += 1;
                !host.write_fails
            }
            DeskAct::Forget { saved_only } => {
                host.forgets.push(saved_only);
                !host.write_fails
            }
            DeskAct::PickExport => {
                host.exports += 1;
                host.exports == 1
            }
            DeskAct::PickImport => {
                host.imports += 1;
                true
            }
            DeskAct::SetReopen(reopen) => {
                host.reopen = if host.write_fails {
                    host.reopen
                } else {
                    reopen
                };
                !host.write_fails
            }
        }
    }
    fn reopens_on_launch(&self) -> bool {
        self.0.reopen
    }
}

fn parts() -> (FakeHost, FakeAccess, ActorContext) {
    let actor = FakeWindow::assistant();
    (FakeHost::default(), FakeAccess::with_budget(0), actor)
}

#[test]
fn settings_open_shows_the_asked_section_and_display_when_none_is_named() {
    let (mut host, mut access, actor) = parts();
    let answer =
        run_call::<SettingsOpenInput, _>(&mut host, &mut access, &actor, &json!({})).unwrap();
    assert_eq!(answer["section"], "display");
    assert_eq!(host.section, Some(SettingsSection::Display));
    for (token, section) in [
        ("data", SettingsSection::Data),
        ("recording", SettingsSection::Recording),
    ] {
        let value = json!({ "section": token });
        let answer =
            run_call::<SettingsOpenInput, _>(&mut host, &mut access, &actor, &value).unwrap();
        assert_eq!(answer["section"], token);
        assert_eq!(host.section, Some(section));
    }
}

#[test]
fn a_connection_cannot_open_the_switch_that_widens_its_own_authority() {
    let (mut host, mut access, actor) = parts();
    let value = json!({ "section": "agent_access" });
    let refusal =
        run_call::<SettingsOpenInput, _>(&mut host, &mut access, &actor, &value).unwrap_err();
    assert_eq!(refusal.code.as_str(), codes::PERMISSION_DENIED);
    assert_eq!(
        refusal.context.details.unwrap()["code"],
        AGENT_ACCESS_REFUSED_CODE
    );
    assert_eq!(host.section, None, "nothing came up");
}

#[test]
fn a_save_that_reached_the_disk_is_journaled_and_one_that_did_not_is_not() {
    let (mut host, mut access, actor) = parts();
    let answer = run_call::<Wrote<false>, _>(&mut host, &mut access, &actor, &json!({})).unwrap();
    assert_eq!(answer["written"], true);
    assert_eq!(access.events.len(), 1);
    assert_eq!(access.events[0].kind.as_str(), DESK_SAVED_EVENT_KIND);

    host.write_fails = true;
    let answer = run_call::<Wrote<false>, _>(&mut host, &mut access, &actor, &json!({})).unwrap();
    assert_eq!(answer["written"], false);
    assert_eq!(access.events.len(), 1, "no event claims the failed write");
    assert_eq!(host.saves, 2);
}

#[test]
fn forget_reaches_the_host_and_journals_what_it_wrote() {
    let (mut host, mut access, actor) = parts();
    let answer = run_call::<Wrote<true>, _>(&mut host, &mut access, &actor, &json!({})).unwrap();
    assert_eq!(answer["written"], true);
    assert_eq!(host.forgets, [true]);
    assert_eq!(access.events[0].kind.as_str(), DESK_FORGOTTEN_EVENT_KIND);

    host.write_fails = true;
    let answer = run_call::<Wrote<true>, _>(&mut host, &mut access, &actor, &json!({})).unwrap();
    assert_eq!(answer["written"], false, "nothing left to forget");
    assert_eq!(access.events.len(), 1, "nothing journaled");
}

/// The trader's own Reset also clears a file that holds no saved desk; no
/// other hand reaches that.
#[test]
fn only_the_traders_own_hand_forgets_past_a_saved_desk() {
    let (mut host, mut access, mut actor) = parts();
    for kind in [ActorKind::Agent, ActorKind::Automation, ActorKind::HumanUi] {
        actor.actor_kind = kind;
        run_call::<Wrote<true>, _>(&mut host, &mut access, &actor, &json!({})).unwrap();
    }
    assert_eq!(host.forgets, [true, true, false]);
}

#[test]
fn export_and_import_raise_the_dialog_and_name_which_one() {
    let (mut host, mut access, actor) = parts();
    let answer = run_call::<Picked<false>, _>(&mut host, &mut access, &actor, &json!({})).unwrap();
    assert_eq!(answer["opened"], true);
    let answer = run_call::<Picked<true>, _>(&mut host, &mut access, &actor, &json!({})).unwrap();
    assert_eq!(answer["opened"], true);
    assert_eq!((host.exports, host.imports), (1, 1));
    assert_eq!(access.events[0].payload["capability"], "desk.export");
    assert_eq!(access.events[1].payload["capability"], "desk.import");

    let answer = run_call::<Picked<false>, _>(&mut host, &mut access, &actor, &json!({})).unwrap();
    assert_eq!(answer["opened"], false, "a dialog is already up");
    assert_eq!(access.events.len(), 2);
}

#[test]
fn a_path_is_refused_before_any_dialog() {
    let (mut host, mut access, actor) = parts();
    let value = json!({ "path": "C:/elsewhere.toml" });
    assert!(run_call::<Picked<false>, _>(&mut host, &mut access, &actor, &value).is_err());
    assert!(run_call::<Picked<true>, _>(&mut host, &mut access, &actor, &value).is_err());
    assert_eq!((host.exports, host.imports), (0, 0));
}

#[test]
fn reopen_set_moves_the_choice_once_and_a_repeat_writes_nothing() {
    let (mut host, mut access, actor) = parts();
    let value = json!({ "reopen": true });
    let answer = run_call::<DeskReopenInput, _>(&mut host, &mut access, &actor, &value).unwrap();
    assert_eq!(answer["changed"], true);
    assert_eq!(answer["written"], true);
    assert!(host.reopen);
    assert_eq!(access.events.len(), 1);
    assert_eq!(access.events[0].payload["reopen"], true);

    let answer = run_call::<DeskReopenInput, _>(&mut host, &mut access, &actor, &value).unwrap();
    assert_eq!(answer["changed"], false);
    assert_eq!(answer["written"], false);
    assert_eq!(access.events.len(), 1, "a repeat journals nothing");
}

#[test]
fn a_failed_reopen_write_journals_nothing_and_a_retry_writes_again() {
    let (mut host, mut access, actor) = parts();
    host.write_fails = true;
    let value = json!({ "reopen": true });
    let answer = run_call::<DeskReopenInput, _>(&mut host, &mut access, &actor, &value).unwrap();
    assert_eq!(answer["reopen"], false, "the old choice is still in force");
    assert_eq!(answer["changed"], false);
    assert_eq!(answer["written"], false);
    assert!(access.events.is_empty());

    host.write_fails = false;
    let answer = run_call::<DeskReopenInput, _>(&mut host, &mut access, &actor, &value).unwrap();
    assert_eq!(answer["written"], true);
    assert_eq!(access.events.len(), 1);
}

#[test]
fn settings_set_settles_each_named_row_and_answers_what_the_rows_show() {
    let (mut host, mut access, actor) = parts();
    let value = json!({ "timezone_offset_minutes": 60, "perf_readings": true,
        "progressive_history": false, "venue_lead_in": true });
    let answer = run_call::<SettingsSetInput, _>(&mut host, &mut access, &actor, &value).unwrap();
    assert_eq!(
        host.settled,
        [
            SettingsAct::Timezone(TzOffset::new(60)),
            SettingsAct::PerfReadings(true),
            SettingsAct::ProgressiveHistory(false),
            SettingsAct::VenueLeadIn(true),
        ]
    );
    let expected = json!({ "timezone_offset_minutes": 60, "timezone_label": "UTC+01:00",
        "theme": "custom", "perf_readings": true, "progressive_history": false,
        "venue_lead_in": true, "record_deals": false });
    assert_eq!(answer, expected);
    assert!(access.events.is_empty(), "the readback is the snapshot");
}

#[test]
fn settings_set_with_nothing_named_reads_and_settles_nothing() {
    let (mut host, mut access, actor) = parts();
    host.readings.record_deals = true;
    let answer =
        run_call::<SettingsSetInput, _>(&mut host, &mut access, &actor, &json!({})).unwrap();
    assert!(host.settled.is_empty());
    assert_eq!(answer["record_deals"], true);
    assert_eq!(answer["timezone_offset_minutes"], -180);
}

#[test]
fn an_offset_the_row_does_not_list_is_refused_before_anything_settles() {
    let (mut host, mut access, actor) = parts();
    for value in [
        json!({ "perf_readings": true, "timezone_offset_minutes": 61 }),
        json!({ "perf_readings": true, "theme": "light" }),
    ] {
        let refusal =
            run_call::<SettingsSetInput, _>(&mut host, &mut access, &actor, &value).unwrap_err();
        assert_eq!(refusal.code.as_str(), codes::INVALID_REQUEST, "{value}");
    }
    assert!(host.settled.is_empty(), "a refused call changes nothing");
    let refusal =
        run_call::<SettingsSetInput, _>(&mut NoDesk, &mut access, &actor, &json!({})).unwrap_err();
    assert!(refusal.message.contains("the desk is unavailable"));
}

/// `settings.set` has no name for the Agent access switch, so an agent that
/// asks for it is refused, whichever way it turns it.
#[test]
fn an_agent_that_switches_agent_access_is_refused() {
    let (mut host, mut access, actor) = parts();
    assert_eq!(actor.actor_kind, ActorKind::Agent);
    for value in [
        json!({ "agent_access": true }),
        json!({ "agent_access": false }),
        json!({ "agent_switch": true, "perf_readings": true }),
    ] {
        let refusal =
            run_call::<SettingsSetInput, _>(&mut host, &mut access, &actor, &value).unwrap_err();
        assert_eq!(refusal.code.as_str(), codes::INVALID_REQUEST, "{value}");
    }
    assert!(host.settled.is_empty(), "a refused call changes nothing");
}

/// No click in Settings joins a replay's trace.
#[test]
fn the_settings_calls_stay_off_a_replays_trace() {
    use quantick_control_host::actions::ReplayTrace::Excluded;
    use quantick_control_wire::appearance::ApplyInput;
    for spec in [
        <SettingsOpenInput as Call<FakeHost>>::SPEC,
        <SettingsSetInput as Call<FakeHost>>::SPEC,
        <AppearanceOpen as Call<FakeHost>>::SPEC,
        <ApplyInput as Call<NoDesk>>::SPEC,
    ] {
        assert_eq!(spec.replay, Excluded, "{}", spec.spec.id);
    }
}

/// The trader's own click opens the section no connection may, and only while
/// the hand making the call is the trader's.
#[test]
fn only_the_traders_own_hand_opens_agent_access() {
    let (mut host, mut access, mut actor) = parts();
    let value = json!({ "section": "agent_access" });
    for kind in [ActorKind::Agent, ActorKind::Automation, ActorKind::HumanUi] {
        actor.actor_kind = kind;
        let answer = run_call::<SettingsOpenInput, _>(&mut host, &mut access, &actor, &value);
        assert_eq!(answer.is_ok(), kind == ActorKind::HumanUi, "{kind:?}");
        assert_eq!(host.section.is_some(), answer.is_ok(), "{kind:?}");
    }
    assert!(access.events.is_empty());
}

#[test]
fn the_appearance_row_and_the_record_row_settle_through_their_calls() {
    let (mut host, mut access, actor) = parts();
    let opened = run_call::<AppearanceOpen, _>(&mut host, &mut access, &actor, &json!({}));
    assert_eq!(opened.unwrap(), json!({ "opened": true }));
    let value = json!({ "record_deals": true });
    let answer = run_call::<SettingsSetInput, _>(&mut host, &mut access, &actor, &value).unwrap();
    assert_eq!(answer["record_deals"], true);
    let settled = [SettingsAct::OpenAppearance, SettingsAct::RecordDeals(true)];
    assert_eq!(host.settled, settled);
    assert!(access.events.is_empty(), "neither writes a row");
}

#[test]
fn every_call_has_a_readback() {
    let rows: Vec<_> = READBACKS.iter().map(|row| row.capability).collect();
    assert_eq!(
        rows,
        [
            "settings.open",
            "settings.set",
            "settings.appearance.open",
            "desk.save",
            "desk.export",
            "desk.import",
            "desk.forget",
            "desk.reopen_on_launch.set",
        ]
    );
}

#[test]
fn a_section_is_optional_and_a_stranger_is_refused() {
    let input: SettingsOpenInput = serde_json::from_value(json!({})).unwrap();
    assert_eq!(input.section, None);
    let input: SettingsOpenInput = serde_json::from_value(json!({"section": "data"})).unwrap();
    assert_eq!(input.section, Some(SettingsSection::Data));
    assert!(serde_json::from_value::<SettingsOpenInput>(json!({"section": "x"})).is_err());
}
