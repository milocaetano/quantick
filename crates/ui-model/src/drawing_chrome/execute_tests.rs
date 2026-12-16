//! The ask order [`execute`] keeps, over a real drawing store behind a fake desk.
use crate::error::ModelError;
use super::*;
use quantick_drawings::{ChartPoint, ObjectEdit};

/// A desk over one real pane's marks; the strategy book is a list.
#[derive(Default)]
struct Desk {
    drawings: Drawings,
    disarmed: Vec<DrawingId>,
    watching: Vec<(StoredPreset, String)>,
    refusal: Option<&'static str>,
    arm_attempts: usize,
}

impl DrawingDesk for Desk {
    fn drawings(&self) -> &Drawings {
        &self.drawings
    }
    fn drawings_mut(&mut self) -> &mut Drawings {
        &mut self.drawings
    }
    fn target(&self) -> (u64, PaneSide) {
        (1, PaneSide::Flow)
    }
    fn update(&mut self, intent: DrawingIntent) -> Vec<DrawingEffect> {
        quantick_drawings::update(&mut self.drawings, intent)
    }
    fn remove_strategy(&mut self, id: DrawingId) {
        self.disarmed.push(id);
    }
    fn presets_of(&self, _tab: u64, _side: PaneSide) -> PresetContext<()> {
        PresetContext::of_pane(Some(&self.drawings), ())
    }
    fn drawing_at(
        &self,
        _tab: u64,
        _side: PaneSide,
        index: usize,
    ) -> Option<&super::super::Drawing> {
        self.drawings.items().get(index)
    }
    fn record(&mut self, _tab: u64, _side: PaneSide, index: usize, before: super::super::Drawing) {
        self.drawings.record_edit_of(index, before);
    }
    fn remove_authored(&mut self) -> (usize, crate::toast::Panes) {
        (self.drawings.remove_authored(), vec![self.target()])
    }
    fn delete_all_drawings(&mut self) -> usize {
        self.drawings.delete_all()
    }
    fn center_on_drawing(&mut self, _index: usize) {}
    fn seed_draft(
        &mut self,
        _tab: u64,
        _side: PaneSide,
        tool: DrawingTool,
        band: &DrawingBand,
        points: &[ChartPoint],
        opening: NewDrawing,
    ) -> bool {
        self.drawings.seed_draft(tool, band, points, opening)
    }
    fn watching_strategies(&self, _source: DrawingId) -> Vec<(StoredPreset, String)> {
        self.watching.clone()
    }
    fn arm_copy(
        &mut self,
        _side: PaneSide,
        _copy: DrawingId,
        _spec: &StoredPreset,
        _label: String,
        _alerts: &mut dyn AlertSink,
    ) -> Result<(), ModelError> {
        self.arm_attempts += 1;
        self.refusal.map_or(Ok(()), |reason| Err(reason.into()))
    }
}

struct Silent;
impl AlertSink for Silent {
    fn play(&mut self, _cues: &[quantick_alerts::sound::Cue]) -> Result<(), &'static str> {
        Ok(())
    }
}

/// A desk holding `count` horizontal lines, the last one selected.
fn desk(count: usize) -> Desk {
    let tool = DrawingTool::by_id("horizontal-line").expect("a registered tool");
    let mut desk = Desk::default();
    for bar in 0..count {
        let point = ChartPoint::at_time(bar as f32, 10.0, None);
        assert!(desk.drawings.place(tool, point), "line {bar} places");
    }
    desk
}

fn run(desk: &mut Desk, state: &mut State, ask: DrawingChromeAsk) -> DrawingOutcome {
    let path = crate::scratch::thread_dir("drawing-execute").join("presets.toml");
    let mut presets = PresetStore::load_from(path);
    execute(ask, state, &mut presets, desk, &mut Silent)
}

fn texts(out: &DrawingOutcome) -> Vec<(&str, bool)> {
    let notices = out.notices.iter();
    notices
        .map(|notice| (notice.text.as_str(), !notice.undo.is_empty()))
        .collect()
}

#[test]
fn a_locked_delete_asks_and_a_cancel_in_the_same_frame_wins() {
    for (cancel, prompt) in [(false, true), (true, false)] {
        let mut desk = desk(1);
        desk.drawings.set_locked_at(0, true);
        let mut state = State::default();
        let ask = DrawingChromeAsk {
            request_delete: true,
            cancel_delete: cancel,
            ..Default::default()
        };
        let out = run(&mut desk, &mut state, ask);
        assert_eq!(state.core.shared.delete_confirm, prompt, "cancel={cancel}");
        assert_eq!(
            desk.drawings.items().len(),
            1,
            "cancel={cancel}: locked stays"
        );
        assert!(out.notices.is_empty(), "cancel={cancel}: nothing went");
    }
}

#[test]
fn an_unlocked_delete_drops_its_strategy_and_the_prompt_and_offers_undo() {
    let mut desk = desk(1);
    let id = desk.drawings.items()[0].id;
    let mut state = State::default();
    state.core.shared.delete_confirm = true;
    let ask = DrawingChromeAsk {
        request_delete: true,
        ..Default::default()
    };
    let out = run(&mut desk, &mut state, ask);
    assert!(desk.drawings.items().is_empty());
    assert_eq!(desk.disarmed, vec![id]);
    assert!(!state.core.shared.delete_confirm);
    let [(text, true)] = texts(&out)[..] else {
        panic!("one undoable notice, got {:?}", out.notices);
    };
    assert!(text.ends_with(" deleted."), "{text}");
}

/// Rows were snapshotted before delete-all ran in the same frame: every row
/// ask reads the shortened list and none panics or deletes twice.
#[test]
fn manager_rows_after_delete_all_read_the_shortened_list() {
    let mut desk = desk(2);
    let mut state = State::default();
    let id = desk.drawings.items()[1].id;
    let ask = DrawingChromeAsk {
        delete_all: true,
        manager_select: Some(1),
        object_edit: Some((id, ObjectEdit::SetHidden(true))),
        manager_delete: Some(1),
        ..Default::default()
    };
    let out = run(&mut desk, &mut state, ask);
    assert!(desk.drawings.items().is_empty());
    assert_eq!(texts(&out), [("All drawings deleted.", true)]);
    assert!(!state.core.shared.delete_confirm);
}

/// A row's edit names its object, not its place: a delete earlier in the same
/// frame shifts the list and the edit still lands on the object clicked.
#[test]
fn a_row_edit_lands_by_id_after_a_delete_shifted_the_list() {
    let mut desk = desk(3);
    let id = desk.drawings.items()[1].id;
    desk.drawings.select(Some(0));
    let ask = DrawingChromeAsk {
        force_delete: true,
        object_edit: Some((id, ObjectEdit::SetHidden(true))),
        ..Default::default()
    };
    run(&mut desk, &mut State::default(), ask);
    let hidden: Vec<_> = desk
        .drawings
        .items()
        .iter()
        .map(|mark| (mark.id, mark.hidden))
        .collect();
    assert_eq!(hidden[0], (id, true), "the clicked object, now one row up");
    assert!(
        !hidden[1].1,
        "the object that moved into its row stays shown"
    );
}

#[test]
fn a_duplicate_carries_every_strategy_and_a_refusal_is_said_once() {
    let preset = StoredPreset::starting_point(quantick_engine::Side::Buy);
    let two = vec![(preset.clone(), "a".to_owned()), (preset, "b".to_owned())];
    for (refusal, attempts, notices) in [
        (None, 2, vec![]),
        (
            Some("no room"),
            1,
            vec![("the copy carries no strategy: no room", false)],
        ),
    ] {
        let mut desk = desk(1);
        desk.watching = two.clone();
        desk.refusal = refusal;
        let ask = DrawingChromeAsk {
            duplicate: true,
            ..Default::default()
        };
        let out = run(&mut desk, &mut State::default(), ask);
        assert_eq!(
            desk.drawings.items().len(),
            2,
            "{refusal:?}: the copy lands"
        );
        let copy = desk.drawings.items()[1].points[0].bar;
        assert_eq!(copy, DUPLICATE_OFFSET_BARS, "{refusal:?}: offset");
        assert_eq!(desk.arm_attempts, attempts, "{refusal:?}");
        assert_eq!(texts(&out), notices, "{refusal:?}");
    }
}

#[test]
fn the_own_magnet_is_reported_only_when_the_edit_flips_it() {
    for flip in [false, true] {
        let mut desk = desk(1);
        let mut edited = desk.drawings.items()[0].clone();
        let before = edited.magnet;
        edited.magnet ^= flip;
        let ask = DrawingChromeAsk {
            edited: Some(Box::new(edited.clone())),
            ..Default::default()
        };
        let out = run(&mut desk, &mut State::default(), ask);
        let expected = flip.then_some((edited.id, !before));
        assert_eq!(out.own_magnet, expected, "flip={flip}");
        assert_eq!(
            desk.drawings.items()[0].magnet,
            edited.magnet,
            "flip={flip}"
        );
    }
}
