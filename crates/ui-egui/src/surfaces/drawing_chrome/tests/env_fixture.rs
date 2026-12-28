//! Test construction of [`DrawingEnv`]: one place spells its fields, so a
//! new field edits this file and the production builder, not every test.
use super::super::ChromeFacts;
use crate::drawings::Drawings;
use crate::surfaces::DrawingEnv;
use quantick_drawings::{PresetContext, PresetHost};

impl<'a> DrawingEnv<'a> {
    /// A flow pane with nothing selected, the pointer armed and the manager
    /// closed, reading `store` and saving through `presets`. Tests override
    /// what they decide on with struct-update syntax.
    pub(crate) fn fixture(store: &'a Drawings, presets: &'a dyn PresetHost) -> Self {
        Self {
            facts: ChromeFacts {
                text_spacing: quantick_drawings::TextSpacing::horizontal(10.0),
                ..ChromeFacts::default()
            },
            store,
            linked_alerts: 0,
            alarm_mark: None,
            selected: None,
            automatic_bar_area: None,
            selected_bbox: None,
            selected_band: None,
            armed_tool: crate::toolrail::Tool::Pointer,
            toolbox_dock: Default::default(),
            authored_objects: 0,
            manager_rows: &[],
            presets: PresetContext::new(presets, quantick_appearance::ChartSurface::Flow.into()),
        }
    }
}
