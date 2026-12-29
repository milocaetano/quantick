use crate::indicator_session::{IndicatorEvent, SessionEffects, SlotId, session::SlotMirror};
use quantick_indicators::{IndicatorHost, Rgba8};
use std::collections::BTreeMap;

/// Emit exactly the difference between what the UI has and what the host now
/// holds: full snapshots after a rebuild, appended rows otherwise, error
/// transitions once, and the current preview frame for every healthy slot.
pub(crate) fn publish_deltas(
    host: &IndicatorHost,
    slots: &mut BTreeMap<SlotId, SlotMirror>,
    effects: &mut impl SessionEffects,
    rebuilt: bool,
) {
    for (&slot, mirror) in slots.iter_mut() {
        let Some(host_id) = mirror.host_id else {
            // Nothing runs here, so the pane need not ask for its data.
            if !mirror.reads.is_empty() {
                mirror.reads.clear();
                let kinds = Vec::new();
                effects.event(IndicatorEvent::Reads { slot, kinds });
            }
            continue;
        };
        // The host registers a descriptor with every instance that has plots.
        let (Some(plots), Some(descriptor)) = (host.plots(host_id), host.descriptor(host_id))
        else {
            continue;
        };
        let rows = plots.len();

        let replayed = rebuilt || !mirror.synced;
        if replayed {
            let columns: Vec<Vec<f64>> = descriptor
                .plots
                .iter()
                .map(|spec| plots.column(spec.id).to_vec())
                .collect();
            // Left empty for the indicators that never paint, which is all of
            // them until a script calls `barcolor`: a rebuild of a 100k-bar
            // chart must not carry a column of `None`s per indicator.
            let bar_paint: Vec<Option<Rgba8>> = if plots.paints_any() {
                (0..rows).map(|row| plots.bar_paint(row)).collect()
            } else {
                Vec::new()
            };
            effects.event(IndicatorEvent::Rebuilt {
                slot,
                descriptor: descriptor.clone(),
                columns,
                bar_paint,
                rows,
                stale: mirror.stale.clone(),
                inputs: mirror.values.clone(),
            });
            let kinds = host.reads(host_id);
            if kinds != mirror.reads {
                mirror.reads.clone_from(&kinds);
                effects.event(IndicatorEvent::Reads { slot, kinds });
            }
            mirror.known_rows = rows;
            mirror.synced = true;
            mirror.error_reported = false;
        } else {
            for row_index in mirror.known_rows..rows {
                let row: Vec<f64> = descriptor
                    .plots
                    .iter()
                    .map(|spec| plots.value(spec.id, row_index))
                    .collect();
                effects.event(IndicatorEvent::Appended {
                    slot,
                    row,
                    paint: plots.bar_paint(row_index),
                });
            }
            mirror.known_rows = rows;
        }

        match host.error(host_id) {
            Some(error) if !mirror.error_reported => {
                effects.event(IndicatorEvent::Error {
                    slot,
                    error: error.clone(),
                });
                mirror.error_reported = true;
            }
            Some(_) => {}
            None => mirror.error_reported = false,
        }
        let clean = replayed && rows > 0 && host.error(host_id).is_none();
        if let Some(check) = mirror.due_check(clean, host.is_strategy(host_id)) {
            effects.event(IndicatorEvent::Checked { slot, check });
        }

        effects.event(IndicatorEvent::Preview {
            slot,
            frame: host.preview(host_id).cloned(),
        });

        if let Some(revision) = host.objects_revision(host_id)
            && revision != mirror.objects_revision
        {
            effects.event(IndicatorEvent::Objects {
                slot,
                objects: host.objects_snapshot(host_id).unwrap_or_default(),
            });
            mirror.objects_revision = revision;
        }
    }
}
