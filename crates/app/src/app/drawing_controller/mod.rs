//! Window drawing ownership: commands, clipboard/editor chrome and presets.
//! The pane retains its drawing store and geometry; external actions return
//! synchronously to composition before this owner resumes ordinary commands.
use crate::surfaces::drawing_chrome::DrawingChromeSurface;
use std::time::Instant;
mod access;
mod input;
mod response;
mod view;
pub(crate) use access::{ChromeFacts, DrawingAccess, DrawingReadAccess};
#[cfg(test)]
pub(super) use input::DUPLICATE_OFFSET_BARS;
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
pub(crate) const QUICK_RANGE_REFUSED: &str =
    "The drawing could not be placed; the temporary range is still available.";
/// Notices preserve operation order: an ordinary note following an Undo is
/// deferred by the toast owner. Seven chrome branches can announce in one
/// response; keyboard handling can announce at most three. Inline capacity
/// covers that without a heap queue; a ninth notice spills rather than panics.
#[derive(Default)]
pub(crate) struct DrawingEffects {
    notices: smallvec::SmallVec<[(String, Instant, bool); 8]>,
    pub(crate) inspector_moved: bool,
    /// Pick this tool as the rail does: a conversion left a draft to finish,
    /// or the bar's pencil was clicked, which puts an armed pencil down.
    arm: Option<crate::drawings::DrawingTool>,
    /// The selection's own magnet, when the bar's applied edit moved it.
    pub(crate) own_magnet: Option<(crate::drawings::DrawingId, bool)>,
}
impl DrawingEffects {
    fn note(&mut self, text: impl Into<String>, now: Instant) {
        self.push(text.into(), now, false);
    }
    fn note_with_undo(&mut self, text: impl Into<String>, now: Instant) {
        self.push(text.into(), now, true);
    }
    fn push(&mut self, text: String, now: Instant, undo: bool) {
        self.notices.push((text, now, undo));
    }
    pub(crate) fn apply(
        self,
        toast: &mut crate::surfaces::toast::ToastSurface,
        tools: &mut crate::toolrail::ToolRail,
    ) {
        if let Some(tool) = self.arm {
            tools.pick(crate::toolrail::Tool::Drawing(tool));
        }
        for (message, now, undo) in self.notices {
            if undo {
                crate::surfaces::toast::note_with_undo(toast, message, now);
            } else {
                crate::surfaces::toast::note(toast, message, now);
            }
        }
    }
}

#[cfg(test)]
mod effects_tests {
    use super::DrawingEffects;

    #[test]
    fn a_ninth_notice_in_one_frame_is_kept_in_order() {
        let now = std::time::Instant::now();
        let mut effects = DrawingEffects::default();
        for index in 0..9 {
            effects.note(format!("notice {index}"), now);
        }
        let texts: Vec<&str> = effects
            .notices
            .iter()
            .map(|(text, ..)| text.as_str())
            .collect();
        assert_eq!(texts.len(), 9);
        assert_eq!(texts.last(), Some(&"notice 8"));
    }
}
