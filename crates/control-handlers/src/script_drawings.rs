//! `indicator.script.drawings.read`: what each script on one pane drew, and
//! its counts, read off the same [`IndicatorView::render_objects`] the
//! chart's composer paints, through the tab's [`AnalysisTab`] panes. Nothing
//! is asked of the window beyond the tabs it already lends.

use crate::analysis::{AnalysisPane, AnalysisTab};
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::tabs::{OpenTabs, tab_index};
use quantick_chart::indicator_views::{IndicatorView, IndicatorViews};
use quantick_control::error::ControlError;
use quantick_control::registry::RegistryError;
use quantick_control::wire::{WireU64, wire_usize};
use quantick_control_host::actions::ActionRegistry;
use wire::{Document, Input, MAX_DRAWINGS, MAX_SCRIPTS, Script};

pub mod wire;

/// # Errors
/// The capability is already docked.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: OpenTabs<Tab: AnalysisTab> + ?Sized,
    A: crate::JournalAccess,
{
    dock_call::<Read, H, A>(registry)
}

/// `indicator.script.drawings.read`: one pane's script drawings.
pub struct Read;
impl<H: OpenTabs<Tab: AnalysisTab> + ?Sized> Call<H> for Read {
    type Input = Input;
    type Answer = Document;
    const SPEC: CallSpec = CallSpec::traced(wire::DRAWINGS);
    fn run<A: crate::JournalAccess>(
        input: Input,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<Document, ControlError> {
        read(host, &input)
    }
}

/// # Errors
/// An unknown tab or pane, or a pane (or named slot) that holds no script.
pub fn read<H: OpenTabs<Tab: AnalysisTab> + ?Sized>(
    host: &H,
    input: &Input,
) -> Result<Document, ControlError> {
    let index = tab_index(host, Some(input.tab_id))?;
    let tab = host
        .open_tab(index)
        .ok_or_else(|| crate::tabs::no_tab(input.tab_id.get()))?;
    let panes = tab.analysis_panes();
    let pane = panes
        .iter()
        .find(|entry| entry.pane.pane_id() == input.pane_id.get())
        .ok_or_else(|| wire::unknown_pane(input))?;
    document(pane.pane, input)
}

fn document(pane: &dyn AnalysisPane, input: &Input) -> Result<Document, ControlError> {
    let views = pane.indicators();
    let named = |view: &&IndicatorView| input.slot_id.is_none_or(|slot| slot.get() == view.slot.0);
    let scripts: Vec<&IndicatorView> = (views.all().iter())
        .filter(|view| is_script(view))
        .filter(named)
        .collect();
    if scripts.is_empty() {
        return Err(wire::no_script(input));
    }
    let offset = input.offset.map_or(0, |offset| {
        usize::try_from(offset.get()).unwrap_or(usize::MAX)
    });
    let mut room = MAX_DRAWINGS;
    let listed = (scripts.iter().take(MAX_SCRIPTS))
        .map(|view| script(views, view, offset, &mut room))
        .collect();
    Ok(Document {
        tab_id: input.tab_id,
        pane_id: input.pane_id,
        scripts: listed,
        scripts_total: wire_usize(scripts.len()),
    })
}

/// A view is a script's unless a native kernel made it; the analysis scope
/// draws the same line.
fn is_script(view: &IndicatorView) -> bool {
    !view.kind.starts_with("native.")
}

fn script(views: &IndicatorViews, view: &IndicatorView, offset: usize, room: &mut usize) -> Script {
    let objects = view.render_objects();
    let [kept, limit, refused, replaced] = wire::counts(&objects.status);
    let drawings: Vec<_> = (objects.drawings().skip(offset).take(*room))
        .map(wire::drawing)
        .collect();
    *room -= drawings.len();
    let slot = view.slot;
    let painted = views.visible_overlays().any(|shown| shown.slot == slot)
        || views.visible_panes().any(|shown| shown.slot == slot);
    Script {
        slot_id: WireU64::new(slot.0),
        kind: view.kind.to_string(),
        title: view.descriptor.title.clone(),
        painted,
        preview: view
            .preview
            .as_ref()
            .is_some_and(|frame| frame.objects.is_some()),
        kept,
        limit,
        refused,
        replaced,
        drawings,
        drawings_total: wire_usize(objects.drawings().count()),
    }
}

#[cfg(test)]
#[path = "script_drawings_tests.rs"]
mod tests;
