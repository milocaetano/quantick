//! Cached pane-header presentation and input transitions. Chart types remain
//! authoritative for identity, available controls and domain requests.
use quantick_chart::connection_state::Dot;
use quantick_chart::flow_band::{WindowOption, window_label, window_options};
use quantick_chart::pane_header::{
    BubbleSample, FlowHeaderState, HeaderControl, HeaderIntent, LayerGlyph, LayerToggle,
    PaneHeader, PaneIdentity, SAMPLE_RESET_SCALE, SegmentInk, SideRefusal, SideSegment,
    dragged_scale, sample_dragged_scale, side_description,
};
use quantick_control_wire::scene::{SceneRoleDto, SceneRow};
use quantick_engine::bar_registry::BarConfiguration;
use quantick_orderflow::LaneSide;
use quantick_workspace::orderflow_panel::PanelControl;

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub identity: PaneIdentity,
    pub bars: BarConfiguration,
    pub flow: Option<FlowHeaderState>,
    pub chip: Option<[Dot; 3]>,
    pub slot: Option<(String, bool)>,
    pub settings_open: bool,
    /// The flow pane is on its white ground.
    pub lights_on: bool,
}

impl Snapshot {
    pub fn time(bars: BarConfiguration) -> Self {
        Self {
            identity: PaneIdentity::Time,
            bars,
            flow: None,
            chip: None,
            slot: None,
            settings_open: false,
            lights_on: false,
        }
    }
}

#[derive(Default)]
pub struct State {
    pub snapshot: Option<Snapshot>,
    pub header: Option<PaneHeader>,
    pub segments: Option<[SideSegment; 2]>,
    pub window_label: Option<String>,
    pub window_options: Vec<WindowOption>,
    drag: Option<(BubbleSample, f32)>,
}

pub enum Intent {
    Refresh(Snapshot),
    RefreshFlow(Option<FlowHeaderState>),
    Side(LaneSide),
    Layer {
        glyph: LayerGlyph,
        secondary: bool,
    },
    SampleGesture {
        sample: BubbleSample,
        scale: f32,
        started: bool,
        dragged: bool,
        up_px: f32,
        /// The sample's double click: back to `1x`.
        reset: bool,
        /// A drag on the bubbles glyph catches on `1x`; the sample's does not.
        catch: bool,
        ended: bool,
    },
    WindowPick(usize),
    Request(HeaderIntent),
}

#[derive(Debug, Default, PartialEq)]
pub struct Effects {
    pub request: Option<HeaderIntent>,
    pub focus: bool,
}

pub struct Model;
impl crate::Model for Model {
    type State = State;
    type Intent = Intent;
    type Effects = Effects;

    fn update(state: &mut State, intent: Intent) -> Effects {
        let request = match intent {
            Intent::Refresh(snapshot) => {
                if state.snapshot.as_ref() == Some(&snapshot) {
                    return Effects::default();
                }
                let previous = state.snapshot.as_ref();
                if previous.is_none_or(|old| {
                    old.identity != snapshot.identity || old.bars != snapshot.bars
                }) {
                    state.header = Some(PaneHeader::of(snapshot.identity, snapshot.bars));
                }
                state.project_flow(snapshot.flow);
                state.snapshot = Some(snapshot);
                None
            }
            Intent::RefreshFlow(flow) => {
                state.project_flow(flow);
                if let Some(snapshot) = state.snapshot.as_mut() {
                    snapshot.flow = flow;
                }
                None
            }
            Intent::Side(side) => state.side(side).and_then(SideSegment::click),
            Intent::Layer { glyph, secondary } => {
                if secondary {
                    Some(HeaderIntent::OpenLayerSettings(glyph.toggle))
                } else {
                    glyph.click()
                }
            }
            Intent::SampleGesture {
                sample,
                scale,
                started,
                dragged,
                up_px,
                reset,
                catch,
                ended,
            } => {
                if started {
                    state.drag = Some((sample, scale));
                }
                let shown = if reset {
                    SAMPLE_RESET_SCALE
                } else if dragged {
                    state.sample_scale(sample, scale, up_px, (started, catch))
                } else {
                    scale
                };
                if ended {
                    state.drag = None;
                }
                (shown != scale).then_some(HeaderIntent::SetSample(sample, shown))
            }
            Intent::WindowPick(index) => state
                .window_options
                .get(index)
                .and_then(|option| option.pick)
                .map(HeaderIntent::SetLaneWindow),
            Intent::Request(request) => Some(request),
        };
        Effects {
            focus: matches!(request, Some(HeaderIntent::OpenLayerSettings(_))),
            request,
        }
    }
}

impl State {
    fn project_flow(&mut self, flow: Option<FlowHeaderState>) {
        let previous = self.snapshot.as_ref().and_then(|snapshot| snapshot.flow);
        let sides = |flow: FlowHeaderState| (flow.view, flow.shown_view, flow.market_held);
        if previous.map(sides) != flow.map(sides) {
            self.segments = flow.as_ref().map(SideSegment::pair);
        }
        let window =
            |flow: FlowHeaderState| (flow.window, flow.window_setting, flow.window_reference_ms);
        if previous.map(window) != flow.map(window) {
            self.window_label = flow.as_ref().map(window_label);
            self.window_options = flow.as_ref().map_or_else(Vec::new, window_options);
        }
    }

    pub fn sample_scale(
        &self,
        sample: BubbleSample,
        fallback: f32,
        up_px: f32,
        (started, catch): (bool, bool),
    ) -> f32 {
        let dragged_scale = if catch {
            dragged_scale
        } else {
            sample_dragged_scale
        };
        if started {
            return dragged_scale(fallback, up_px);
        }
        // A drag this model never saw start (another button began it) sizes nothing.
        let pressed = self.drag.filter(|(which, _)| *which == sample);
        pressed.map_or(fallback, |(_, start)| dragged_scale(start, up_px))
    }

    pub fn side(&self, side: LaneSide) -> Option<SideSegment> {
        self.segments
            .and_then(|segments| segments.into_iter().find(|segment| segment.side == side))
    }
}

/// One header control's scene row, read through what the header paints from: a
/// side key from the flow state, a layer from the glyph its capsule wears. One
/// condition, two audiences. A settings control is the panel's own row.
pub fn scene_row(
    control: HeaderControl,
    flow: Option<&FlowHeaderState>,
    glyph: impl FnOnce(LayerToggle) -> LayerGlyph,
    settings: impl FnOnce(PanelControl) -> SceneRow,
) -> SceneRow {
    use quantick_control_wire::{bubble_scale, layers, tape_view, tape_view_set};
    match control {
        HeaderControl::Side(side) => {
            let segment = flow.map(|state| SideSegment::of(side, state));
            (
                segment.map_or("", SideSegment::word),
                SceneRoleDto::Toggle,
                segment.is_some_and(|segment| segment.ink == SegmentInk::Lit),
                segment
                    .and_then(|segment| segment.refusal)
                    .map(SideRefusal::code),
                tape_view_set::TAPE_VIEW_SET_CAPABILITY_ID,
                // What a side shows, whatever its key reads, as its tooltip says.
                Some(side_description(side)),
            )
        }
        HeaderControl::Layer(toggle) => {
            let glyph = glyph(toggle);
            (
                toggle.name(),
                SceneRoleDto::Toggle,
                glyph.on,
                glyph.blocked.map(|block| block.code),
                layers::SET_VISIBILITY_CAPABILITY_ID,
                None,
            )
        }
        HeaderControl::TapeWindow => (
            quantick_chart::flow_band::WINDOW_SELECTOR_NAME,
            SceneRoleDto::Action,
            false,
            None,
            tape_view::TAPE_VIEW_CAPABILITY_ID,
            None,
        ),
        HeaderControl::Sample(sample) => (
            sample.name(),
            SceneRoleDto::Action,
            false,
            None,
            bubble_scale::BUBBLE_SCALE_CAPABILITY_ID,
            None,
        ),
        HeaderControl::Settings(control) => settings(control),
    }
}

#[path = "pane_header/scene.rs"]
pub mod scene;

#[cfg(test)]
#[path = "pane_header/tests.rs"]
mod tests;
