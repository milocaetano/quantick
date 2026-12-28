//! The host's side of an alert [`Request`]: resolving a drawing target and
//! locating a target in the open workspace.
//! The window reports what it shows and carries out the pick; which copy is
//! the target, and when a target is missing or ambiguous, is decided here.
use super::{Intent, Model, Request, State};
use crate::error::ModelError;
use crate::Model as _;
use quantick_alerts::{AlertId, AlertView, DurableDrawingRef};
use quantick_control_wire::alerts::{DrawingSelector, TargetResolveError};
use quantick_workspace::drawing_identity;
use quantick_workspace::market_settings::DrawingKey;

/// The note when no open pane shows the located target.
pub const MISSING: &str = "Alert target is missing from the open workspace";
/// The note when the located target cannot be told apart from another copy.
pub const AMBIGUOUS: &str = "Alert target identity is ambiguous";

/// One pane of the open workspace, as the window shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct ShownPane {
    pub tab_index: usize,
    pub pane_id: u64,
    /// The drawings key the pane holds its marks under, if any.
    pub key: Option<DrawingKey>,
    /// The focused pane of the active tab.
    pub focused: bool,
    pub drawings: Vec<ShownDrawing>,
}

/// One drawing a pane shows, at its index in the pane's drawing list.
#[derive(Debug, Clone, PartialEq)]
pub struct ShownDrawing {
    pub index: usize,
    pub identity: Option<DurableDrawingRef>,
    pub all_timeframes: bool,
}

impl ShownDrawing {
    /// Every drawing a pane's set shows, as a locate reads it.
    pub fn of_shown<T: Clone + PartialEq>(drawings: &quantick_drawings::Drawings<T>) -> Vec<Self> {
        (drawings.shown())
            .map(|(index, drawing)| Self {
                index,
                identity: drawing.durable_identity.clone(),
                all_timeframes: drawing.all_timeframes(),
            })
            .collect()
    }
}

impl super::DrawingChoice {
    /// The drawings of pane `pane_id` on tab `tab_id` that can be an alert
    /// target, named as the lists name them.
    pub fn of_drawings(
        drawings: &quantick_drawings::Drawings<quantick_drawings::DrawingTool>,
        tab_id: u64,
        pane_id: u64,
    ) -> Vec<Self> {
        let items = drawings.items().iter().enumerate();
        items
            .filter_map(|(index, drawing)| {
                Some(Self {
                    kind: drawing.alert_target_kind()?,
                    selector: DrawingSelector {
                        tab_id,
                        pane_id,
                        drawing_id: drawing.id.0,
                    },
                    target: drawing.durable_identity.clone(),
                    name: drawing.display_label(index),
                })
            })
            .collect()
    }
}

/// The copy of a drawing the window is asked to select.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrawingCopy {
    pub tab_index: usize,
    pub pane_id: u64,
    pub index: usize,
}

/// Where a located target is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Located {
    Found(DrawingCopy),
    Missing,
    Ambiguous,
}

/// What an alert request needs of the window.
pub trait RequestHost {
    /// The durable identity `selector` names, as the alert port resolves it.
    ///
    /// # Errors
    /// The target is missing, ambiguous or unavailable.
    fn alert_resolve_target(
        &mut self,
        selector: DrawingSelector,
    ) -> Result<DurableDrawingRef, TargetResolveError>;
    /// Show the dock, collapsed, so the manager has its edge.
    fn reveal_dock(&mut self);
    fn shown_panes(&self) -> Vec<ShownPane>;
    /// Activate the copy's tab and pane and select the drawing.
    fn select_copy(&mut self, copy: DrawingCopy);
    fn note(&mut self, message: String);
    /// Write the panes' drawing edits, so charts sharing a deleted mark let it
    /// go, then name every drawing any pane still holds.
    fn held_drawings(&mut self) -> Vec<DurableDrawingRef>;
}

/// The alerts an explicit drawing delete takes with it, each at its revision:
/// those with a condition on a drawing in `deleted` that no pane still holds.
pub fn orphaned<H: RequestHost + ?Sized>(
    host: &mut H,
    alerts: &[AlertView],
    deleted: &[DurableDrawingRef],
) -> Vec<(AlertId, u64)> {
    let held = host.held_drawings();
    let gone: Vec<_> = (deleted.iter())
        .filter(|target| !held.contains(target))
        .collect();
    (alerts.iter())
        .filter(|view| gone.iter().any(|target| view.spec.uses_drawing(target)))
        .map(|view| (view.spec.id, view.revision))
        .collect()
}

/// What the trader is told when `count` alerts went with a delete.
#[must_use]
pub fn removed_note(count: usize) -> String {
    match count {
        1 => "1 alert removed with the drawing; Undo does not restore it.".to_owned(),
        _ => format!("{count} alerts removed with the drawing; Undo does not restore them."),
    }
}

/// Find `target` among the shown panes. A copy is ambiguous when a pane
/// shows it twice or its pane's key is not the one the identity belongs to;
/// known mirrors in other tabs are not, and the focused pane's copy wins.
pub fn locate(target: &DurableDrawingRef, panes: &[ShownPane]) -> Located {
    let mut matches = Vec::new();
    let mut ambiguous = false;
    for pane in panes {
        let mut count = 0;
        for drawing in &pane.drawings {
            if drawing.identity.as_ref() != Some(target) {
                continue;
            }
            count += 1;
            let known_mirror = pane.key.as_ref().is_some_and(|key| {
                let key = if drawing.all_timeframes {
                    key.all_timeframes_key()
                } else {
                    key.clone()
                };
                drawing_identity::belongs_to(target, &key)
            });
            ambiguous |= !known_mirror;
            let copy = DrawingCopy {
                tab_index: pane.tab_index,
                pane_id: pane.pane_id,
                index: drawing.index,
            };
            matches.push((!pane.focused, copy));
        }
        ambiguous |= count > 1;
    }
    matches.sort_by_key(|entry| entry.0);
    match matches.first() {
        None => Located::Missing,
        Some(_) if ambiguous => Located::Ambiguous,
        Some((_, copy)) => Located::Found(*copy),
    }
}

/// Carry out a surface request: reveal the dock, settle a resolve, locate a
/// target, then hand the request to the model.
pub fn apply<H: RequestHost + ?Sized>(state: &mut State, host: &mut H, mut request: Request) {
    if request.open {
        host.reveal_dock();
    }
    if let Some(selector) = request.resolve.take() {
        let outcome = host
            .alert_resolve_target(selector)
            .map_err(|error| ModelError::host(format!("{error:?}")));
        Model::update(state, Intent::SettleTarget(outcome));
    }
    if let Some(target) = request.locate.take() {
        match locate(&target, &host.shown_panes()) {
            Located::Found(copy) => host.select_copy(copy),
            Located::Missing => host.note(MISSING.to_owned()),
            Located::Ambiguous => host.note(AMBIGUOUS.to_owned()),
        }
    }
    Model::update(state, Intent::Apply(Box::new(request)));
}

/// The context bar's alarm clock: a new alert on a drawing with none, the
/// editor on its only one, or the list of its several; or why the drawing
/// cannot be a target.
pub fn open_drawing<H: RequestHost + ?Sized>(
    state: &mut State,
    host: &mut H,
    selector: DrawingSelector,
    mut alerts: Vec<AlertView>,
) {
    match host.alert_resolve_target(selector) {
        Ok(target) => {
            alerts.retain(|view| view.spec.uses_drawing(&target));
            let intent = match alerts.len() {
                0 => Intent::OpenDrawing(Some(target)),
                1 => Intent::EditOnDrawing(target, Box::new(alerts.remove(0))),
                _ => {
                    // An open dock tab would close the list at once.
                    host.reveal_dock();
                    Intent::ListDrawing(target)
                }
            };
            Model::update(state, intent);
        }
        Err(error) => host.note(format!("Alert target unavailable: {error:?}")),
    }
}

#[cfg(test)]
#[path = "requests_tests.rs"]
mod tests;
