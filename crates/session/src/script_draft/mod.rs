//! Compile, check, preview and prepare alarm-only runtime instances on actual
//! closes. A `.js` draft runs on the engine its input lends; any other is Pine.
mod contract;
use crate::script_strategies::{NoAccount, ScriptReading};
use crate::strategies::TabStrategies;
pub use contract::{
    Checked, Diagnostic, DraftInput, HistoricalClose, Marker, PlotStats, PreparedAlarm,
};
use quantick_engine::Side;
use quantick_indicators::javascript::{JsScript, ScriptKind};
use quantick_indicators::{FootprintBar, IndicatorBar};
use quantick_strategy::script::{
    ArmRefusal, ArmSpec, Script, ScriptFault, ScriptInstance, WARMUP_BARS,
};

fn diagnostic(fault: ScriptFault) -> Diagnostic {
    Diagnostic {
        line: fault.line,
        code: fault.code.into(),
        message: fault.message,
    }
}

fn instances<D: Copy>(
    input: &DraftInput<'_, D>,
) -> Result<(Script, Vec<ScriptInstance<D>>), Vec<Diagnostic>> {
    let script = Script::open(input.id, input.source, input.runtime).map_err(|error| {
        vec![match error {
            ArmRefusal::Compile(fault) => diagnostic(fault),
            other => Diagnostic {
                line: match other {
                    ArmRefusal::ComputedTitle { line } => Some(line),
                    _ => None,
                },
                code: "ALARM_TITLE".into(),
                message: other.to_string(),
            },
        }]
    })?;
    let alarms = [Side::Buy, Side::Sell]
        .into_iter()
        .filter(|side| script.can_fire(*side))
        .map(|side| {
            let spec = ArmSpec {
                placement: input.placement,
                repeat: input.repeat,
                ..ArmSpec::alarm(side)
            };
            ScriptInstance::arm(0, &script, spec, &[])
        })
        .collect();
    Ok((script, alarms))
}

pub fn preview<D: Copy>(input: DraftInput<'_, D>) -> Result<Vec<Marker>, Vec<Diagnostic>> {
    let (_, mut alarms) = instances(&input)?;
    let mut markers = Vec::new();
    for sample in input.history {
        let close = &sample.close;
        let placement = input.placement.resolve(|_| sample.region);
        for alarm in &mut alarms {
            let time = close.bar.close_time;
            if alarm
                .on_closed_bar(
                    &close.bar,
                    close.poc,
                    placement.as_ref(),
                    &mut NoAccount,
                    u64::try_from(time).unwrap_or_default(),
                )
                .is_some()
            {
                markers.push(Marker {
                    slot: close.slot,
                    close_time: time,
                    side: alarm.side(),
                });
            }
            if let Some(fault) = alarm.fault() {
                return Err(vec![diagnostic(fault)]);
            }
        }
    }
    Ok(markers)
}

/// Check a JavaScript draft over its history: its declaration, each plot's
/// statistics, and where its alerts would have rung under `input.repeat`.
///
/// # Errors
///
/// Every problem found, the first fault included: a source that is not
/// JavaScript, does not load, or faults on a bar.
pub fn check<D: Copy>(input: DraftInput<'_, D>) -> Result<Checked, Vec<Diagnostic>> {
    let runtime = input.runtime.ok_or_else(|| {
        vec![Diagnostic {
            line: None,
            code: "JS_ONLY".into(),
            message:
                "script.check runs JavaScript; Pine is only for importing TradingView indicators"
                    .into(),
        }]
    })?;
    let mut script = JsScript::load(runtime, input.source).map_err(|error| vec![error.into()])?;
    let declared = script.declaration().clone();
    let bars: Vec<IndicatorBar> = (input.history.iter())
        .map(|sample| {
            IndicatorBar::from(&FootprintBar {
                bar: sample.close.bar.clone(),
                poc: sample.close.poc,
            })
        })
        .collect();
    let mut plots: Vec<PlotStats> = (declared.plots.iter())
        .map(|title| PlotStats {
            title: title.clone(),
            drawn: 0,
            min: None,
            max: None,
            last: None,
        })
        .collect();
    (script.run(&bars, &serde_json::Value::Null, |output| {
        for (stats, value) in plots.iter_mut().zip(output.plots) {
            stats.last = value.is_finite().then_some(value);
            if let Some(value) = stats.last {
                stats.drawn += 1;
                stats.min = Some(stats.min.map_or(value, |min| min.min(value)));
                stats.max = Some(stats.max.map_or(value, |max| max.max(value)));
            }
        }
    }))
    .map_err(|(_, error)| vec![error.into()])?;
    let markers = preview(input)?;
    Ok(Checked {
        title: declared.title,
        strategy: declared.kind == ScriptKind::Strategy,
        inputs: (declared.inputs.iter())
            .map(|spec| spec.name().to_owned())
            .collect(),
        bars: bars.len(),
        plots,
        markers,
    })
}

pub fn prepare<D: Copy>(input: DraftInput<'_, D>) -> Result<PreparedAlarm<D>, Vec<Diagnostic>> {
    let (script, mut alarms) = instances(&input)?;
    for alarm in &mut alarms {
        for sample in &input.history[input.history.len().saturating_sub(WARMUP_BARS)..] {
            alarm.warm(&sample.close.bar, sample.close.poc);
            if let Some(fault) = alarm.fault() {
                return Err(vec![diagnostic(fault)]);
            }
        }
    }
    Ok(PreparedAlarm { script, alarms })
}

pub fn commit<D: Copy + PartialEq>(
    tab: &mut TabStrategies<D>,
    pane_id: u64,
    prepared: PreparedAlarm<D>,
) -> Vec<ScriptReading<D>> {
    let PreparedAlarm { script, alarms } = prepared;
    alarms
        .into_iter()
        .map(|instance| tab.publish_script(pane_id, instance, script.clone()))
        .collect()
}

/// Read a bounded suffix of the composed closed series, preserving its absolute slots.
pub fn read_history(
    series: &quantick_chart::pane_series::PaneSeriesRead<'_>,
    first_slot: usize,
    limit: usize,
    mut region_at: impl FnMut(usize) -> Option<(quantick_strategy::Region, bool)>,
) -> Vec<HistoricalClose> {
    use crate::strategies::LiveClose;
    let end = series.closed_slots();
    let seam = series.seam_slot();
    let begin = end.saturating_sub(limit).max(first_slot.min(end));
    (begin..end)
        .map(|slot| {
            #[allow(
                clippy::expect_used,
                reason = "slots below the seam index the history prefix, which owns them"
            )]
            let (bar, poc) = if slot < seam {
                (series.closed_bar(slot).expect("prefix slot").clone(), None)
            } else {
                let closed = series.footprint_bar(slot - seam);
                (closed.bar, closed.poc)
            };
            let region = region_at(slot);
            HistoricalClose {
                close: LiveClose { bar, poc, slot },
                region,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
