//! Window drawing ownership: commands, clipboard/editor chrome and presets.
//! The pane retains its drawing store and geometry; external actions return
//! synchronously to composition before this owner resumes ordinary commands.
use crate::surfaces::drawing_chrome::DrawingChromeSurface;
mod access;
mod input;
mod response;
mod view;
pub(crate) use access::{ChromeFacts, DrawingAccess, DrawingReadAccess};
#[cfg(test)]
pub(super) use quantick_ui_model::drawing_chrome::execute::DUPLICATE_OFFSET_BARS;
pub(crate) use response::resolve_drawing_response;

use crate::toolrail::ToolRailExt as _;
pub(crate) struct DrawingController {
    pub(crate) presets: quantick_drawings::presets::PresetStore,
    paste_chord: quantick_ui_model::drawing_chrome::PasteChord,
}
pub(crate) struct DrawingControllerAccess<'a> {
    chrome: &'a mut DrawingChromeSurface,
    presets: &'a mut quantick_drawings::presets::PresetStore,
    paste_chord: &'a mut quantick_ui_model::drawing_chrome::PasteChord,
}
impl DrawingController {
    pub(crate) fn with<'a>(
        &'a mut self,
        chrome: &'a mut DrawingChromeSurface,
    ) -> DrawingControllerAccess<'a> {
        DrawingControllerAccess {
            chrome,
            presets: &mut self.presets,
            paste_chord: &mut self.paste_chord,
        }
    }
    pub(crate) fn new() -> Self {
        Self {
            presets: quantick_drawings::presets::PresetStore::load_from(crate::store_home::path(
                quantick_drawings::presets::PRESETS_FILE,
            )),
            paste_chord: Default::default(),
        }
    }
}
pub(crate) use quantick_ui_model::drawing_chrome::route::DrawingEffects;
/// Deliver the keyboard path's effects: the rail's pick, then the toasts.
pub(crate) fn apply_effects(
    effects: DrawingEffects,
    toast: &mut crate::surfaces::toast::ToastSurface,
    tools: &mut crate::toolrail::ToolRail,
) {
    if let Some(tool) = effects.arm {
        tools.pick(crate::toolrail::Tool::Drawing(tool));
    }
    for (message, now, undo) in effects.notices {
        if let Some(side) = undo {
            crate::surfaces::toast::note_with_undo(toast, message, now, side);
        } else {
            crate::surfaces::toast::note(toast, message, now);
        }
    }
}
