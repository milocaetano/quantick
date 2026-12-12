//! A headless desk for tests: one fake tab's marks, the tool rail's and the
//! drawing chrome's state, every toast, and an explicit `now`, driven through
//! the production [`route::resolve`]. Behind `test-support`; the second
//! [`DrawingHost`] after the application window's.
use crate::Model as _;
use crate::drawing_chrome::execute::{DrawingDesk, Drawings};
use crate::drawing_chrome::route::{self, DrawingEffects, DrawingHost, Parts};
use crate::drawing_chrome::{self, Drawing, quick_range};
use crate::error::ModelError;
use crate::pane_menu_apply::objects_ask;
use crate::tool_rail;
use quantick_alerts::delivery::AlertSink;
use quantick_chart_interaction::pane::{ObjectAction, PaneSide};
use quantick_control::error::ControlError;
use quantick_control_handlers::test_support::{FakePane, FakeTab, FakeWindow};
use quantick_drawings::presets::PresetStore;
use quantick_drawings::{
    ChartPoint, DrawingBand, DrawingEffect, DrawingId, DrawingIntent, DrawingTool, NewDrawing,
    PresetContext,
};
use quantick_strategy::presets::StoredPreset;
use serde_json::Value;
use std::time::Instant;

/// The one tab and pane a desk holds.
const TAB: u64 = 1;

struct Silent;
impl AlertSink for Silent {
    fn play(&mut self, _cues: &[quantick_alerts::sound::Cue]) -> Result<(), &'static str> {
        Ok(())
    }
}

pub struct Desk {
    window: FakeWindow,
    rail: tool_rail::State,
    chrome: drawing_chrome::State,
    presets: PresetStore,
    calls: Vec<(String, Value)>,
    refusal: Option<ControlError>,
    alerts: Silent,
    now: Instant,
}

impl Desk {
    pub fn new(now: Instant) -> Self {
        let mut tab = FakeTab::new(TAB, "BTCUSDT");
        tab.panes.push(FakePane::with_trades(2, 50, []));
        Self {
            window: FakeWindow::new(vec![tab]),
            rail: tool_rail::State::default(),
            chrome: drawing_chrome::State::default(),
            presets: PresetStore::load_from(std::path::PathBuf::new()),
            calls: Vec::new(),
            refusal: None,
            alerts: Silent,
            now,
        }
    }
    /// One `tool` mark at each price, a bar apart; an unknown tool places none.
    pub fn with_marks(mut self, tool: &str, prices: &[f64]) -> Self {
        let Some(tool) = DrawingTool::by_id(tool) else {
            return self;
        };
        for (bar, price) in prices.iter().enumerate() {
            let at = ChartPoint::at_time(bar as f32, *price, None);
            assert!(self.pane().drawings.place(tool, at), "mark {bar} places");
        }
        self
    }
    /// Every capability call is refused with `error` (still recorded).
    pub fn refusing(mut self, error: ControlError) -> Self {
        self.refusal = Some(error);
        self
    }
    /// The temporary range the chrome holds, for a test to stage and read.
    pub fn quick_range(&mut self) -> &mut quick_range::State {
        &mut self.chrome.quick_range
    }
    pub fn rail(&mut self, intent: tool_rail::Intent) -> Vec<tool_rail::Effect> {
        tool_rail::Model::update(&mut self.rail, intent)
    }
    pub fn chrome(&mut self, intent: drawing_chrome::Intent) {
        let ask = drawing_chrome::Model::update(&mut self.chrome, intent);
        route::resolve(self, ask, self.now);
    }
    pub fn object(&mut self, action: ObjectAction) {
        let ask = objects_ask(self.marks(), action);
        route::resolve(self, ask, self.now);
    }
    /// One capability call as the trader's hand; recorded, and always granted.
    pub fn call(&mut self, capability: &str, input: Value) -> Result<(), ControlError> {
        self.control_action(capability, 1, input)
    }
    pub fn marks(&self) -> &Drawings {
        &self.window.tabs[0].panes[0].drawings
    }
    /// Every capability called, with its input.
    pub fn calls(&self) -> &[(String, Value)] {
        &self.calls
    }
    pub fn toasts(&self) -> &[String] {
        &self.window.toasts
    }
    fn pane(&mut self) -> &mut FakePane {
        &mut self.window.tabs[0].panes[0]
    }
}

/// The marks the router edits: the fake tab's one pane.
pub struct Marks<'a>(&'a mut FakePane);

impl DrawingHost for Desk {
    type Desk<'a> = Marks<'a>;
    fn parts(&mut self) -> Parts<'_, Marks<'_>> {
        Parts {
            state: &mut self.chrome,
            presets: &mut self.presets,
            desk: Marks(&mut self.window.tabs[0].panes[0]),
            alerts: &mut self.alerts,
        }
    }
    fn control_action(
        &mut self,
        capability: &str,
        _version: u32,
        input: Value,
    ) -> Result<(), ControlError> {
        self.calls.push((capability.to_owned(), input));
        self.refusal.clone().map_or(Ok(()), Err)
    }
    fn open_alert_target(&mut self, _selector: quantick_control_wire::alerts::DrawingSelector) {}
    fn dismiss_quick_range(&mut self) {
        let dismiss = drawing_chrome::Intent::QuickRange(quick_range::Intent::Dismiss);
        drop(drawing_chrome::Model::update(&mut self.chrome, dismiss));
    }
    fn sync_inline(&mut self) {}
    fn settle(&mut self, effects: DrawingEffects) {
        self.window
            .toasts
            .extend(effects.notices.into_iter().map(|(text, ..)| text));
        if let Some(tool) = effects.arm {
            self.rail(tool_rail::Intent::Pick(tool_rail::Tool::Drawing(tool)));
        }
    }
}

impl DrawingDesk for Marks<'_> {
    fn drawings(&self) -> &Drawings {
        &self.0.drawings
    }
    fn drawings_mut(&mut self) -> &mut Drawings {
        &mut self.0.drawings
    }
    fn target(&self) -> (u64, PaneSide) {
        (TAB, PaneSide::Flow)
    }
    fn update(&mut self, intent: DrawingIntent) -> Vec<DrawingEffect> {
        quantick_drawings::update(&mut self.0.drawings, intent)
    }
    fn remove_strategy(&mut self, _id: DrawingId) {}
    fn presets_of(&self, _tab: u64, _side: PaneSide) -> PresetContext<()> {
        PresetContext::of_pane(Some(&self.0.drawings), ())
    }
    fn drawing_at(&self, _tab: u64, _side: PaneSide, index: usize) -> Option<&Drawing> {
        self.0.drawings.items().get(index)
    }
    fn record(&mut self, _tab: u64, _side: PaneSide, index: usize, before: Drawing) {
        self.0.drawings.record_edit_of(index, before);
    }
    fn remove_authored(&mut self) -> usize {
        self.0.drawings.remove_authored()
    }
    fn delete_all_drawings(&mut self) -> usize {
        self.0.drawings.delete_all()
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
        self.0.drawings.seed_draft(tool, band, points, opening)
    }
    fn watching_strategies(&self, _source: DrawingId) -> Vec<(StoredPreset, String)> {
        Vec::new()
    }
    fn arm_copy(
        &mut self,
        _side: PaneSide,
        _copy: DrawingId,
        _spec: &StoredPreset,
        _label: String,
        _alerts: &mut dyn AlertSink,
    ) -> Result<(), ModelError> {
        Ok(())
    }
}
