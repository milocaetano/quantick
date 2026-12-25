//! The one view both probe rows use. Each test switches on what it needs.
use super::*;
use crate::panel_test_support::ShowInTarget as _;
use quantick_ui_model::UpdateSession;
use quantick_ui_model::probe::Model;

/// The row numbers a probe's effect carries, so a test reads who asked.
pub(crate) const FIRST: i64 = 1;
pub(crate) const SECOND: i64 = 2;
/// What a borrowing paint returned itself, beside its session effect.
pub(crate) const RETURNED: i64 = 3;

#[derive(Default)]
pub(crate) struct View {
    pub enabled: bool,
    /// Emitted by the next enabled paint.
    pub intent: Option<i64>,
    pub hook_intent: Option<i64>,
    /// Two updates inside one paint, with the state read between them.
    pub staged: Option<[i64; 2]>,
    /// The state the last paint showed, when it painted.
    pub painted: Option<i64>,
    /// The panel an enabled paint reserves, and where it landed.
    pub panel: Option<fn() -> egui::Panel>,
    pub rect: Option<egui::Rect>,
    /// Paint only from the domain a pass lends, and what was read from it.
    pub borrows: bool,
    pub observed: Option<bool>,
}
impl View {
    fn reserve(&mut self, target: &mut ViewContext<'_>) {
        self.rect = self.panel.map(|panel| panel().show_in_target(target));
    }
}
impl crate::surfaces::View<Model> for View {
    fn id(&self) -> &'static str {
        "probe"
    }
    fn apply_env_hook(&mut self, _: &SurfaceEnv<'_>) -> Option<i64> {
        self.hook_intent.take()
    }
    fn paint_updated(
        &mut self,
        session: &mut UpdateSession<'_, Model>,
        target: &mut ViewContext<'_>,
        env: Option<&SurfaceEnv<'_>>,
    ) {
        if let Some([first, second]) = self.staged.take() {
            session.update(first);
            self.painted = Some(*session.state());
            session.update(second);
        } else if let Some(intent) = self.paint(session.state(), target, env) {
            session.update(intent);
        }
    }
    fn paint_borrowed(
        &mut self,
        session: &mut UpdateSession<'_, Model>,
        target: &mut ViewContext<'_>,
        _: Slot,
        env: Option<&mut BorrowedSurfaceEnv<'_>>,
    ) -> SurfaceResponse {
        if !self.borrows {
            self.paint_updated(session, target, None);
            return SurfaceResponse::default();
        }
        (self.observed, self.rect) = (None, None);
        let observed = match env {
            // Changes the lent account, so the next row can see it was lent the same one.
            Some(BorrowedSurfaceEnv::Paper(env)) => {
                let mut settings = env.paper.cmd_trading();
                let observed = settings.enabled;
                settings.enabled = !observed;
                env.paper.set_cmd_trading(settings);
                observed
            }
            Some(BorrowedSurfaceEnv::Drawings(env)) => env.selected.is_some(),
            _ => return SurfaceResponse::default(),
        };
        self.observed = Some(observed);
        session.update(1);
        self.reserve(target);
        SurfaceResponse {
            model_effects: vec![asked(RETURNED, i64::from(observed))],
        }
    }
    fn paint(
        &mut self,
        state: &i64,
        target: &mut ViewContext<'_>,
        _: Option<&SurfaceEnv<'_>>,
    ) -> Option<i64> {
        (self.painted, self.rect) = (None, None);
        if !self.enabled {
            return None;
        }
        self.painted = Some(*state);
        self.reserve(target);
        self.intent.take()
    }
}

/// `row` asked for `value`, said through an effect the paper host already takes.
pub(crate) fn asked(row: i64, value: i64) -> HostEffect {
    HostEffect::PaperPanel(PaperPanelEffects {
        navigate_to_trade: Some((row, value)),
        ..Default::default()
    })
}
pub(crate) fn first(value: i64) -> SurfaceResponse {
    SurfaceResponse {
        model_effects: vec![asked(FIRST, value)],
    }
}
pub(crate) fn second(value: i64) -> SurfaceResponse {
    SurfaceResponse {
        model_effects: vec![asked(SECOND, value)],
    }
}

pub(crate) fn left_panel() -> egui::Panel {
    egui::Panel::left("probe_left")
        .min_size(0.0)
        .exact_size(37.0)
        .resizable(false)
        .frame(egui::Frame::NONE)
}
pub(crate) fn top_panel() -> egui::Panel {
    egui::Panel::top("probe_top")
        .min_size(0.0)
        .exact_size(29.0)
        .resizable(false)
        .frame(egui::Frame::NONE)
}
