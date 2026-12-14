//! Versioned pane appearance in workspace documents; no UI or focus policy.
use crate::chart_style::StyleFile;
use quantick_chart::pane_style::PaneStyle;
use quantick_workspace::arrangement_document::SavedPaneStyle;

pub fn capture(pane_index: usize, style: PaneStyle) -> Option<SavedPaneStyle> {
    let authored = style.authored()?;
    Some(SavedPaneStyle {
        pane_index,
        version: 1,
        style: toml::Value::try_from(StyleFile::from(&authored)).ok()?,
    })
}
pub fn restore(saved: &[SavedPaneStyle], pane_index: usize) -> PaneStyle {
    let style = saved
        .iter()
        .find(|entry| entry.pane_index == pane_index && entry.version == 1)
        .and_then(|entry| entry.style.clone().try_into::<StyleFile>().ok())
        .filter(StyleFile::valid)
        .map(Into::into);
    PaneStyle::new(style)
}

/// The candle layer and the footprint drawn inside it belong to one pane.
#[derive(Default)]
pub struct PanePresentation {
    pub candles: PaneStyle,
    pub footprint: crate::footprint_presentation::PaneFootprint,
}

/// Preserve opening records whose context panes have not been constructed yet.
pub fn capture_all(
    panes: impl Iterator<Item = (usize, PaneStyle)>,
    pending: &[SavedPaneStyle],
) -> Vec<SavedPaneStyle> {
    let mut records = pending
        .iter()
        .map(|record| (record.pane_index, record.clone()))
        .collect::<std::collections::BTreeMap<_, _>>();
    for (index, pane) in panes {
        records.remove(&index);
        if let Some(record) = capture(index, pane) {
            records.insert(index, record);
        }
    }
    records.into_values().collect()
}

#[cfg(test)]
#[path = "pane_style_tests.rs"]
mod pane_style_tests;
