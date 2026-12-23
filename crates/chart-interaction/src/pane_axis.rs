//! Axis and indicator gestures, resolved from caller-supplied hit facts.
use crate::pane::{Effect, Model};
use crate::pane_ask::PaneAsk;

pub const AXIS_ZOOM_DRAG_PX: f32 = 150.0;
pub const AXIS_ZOOM_SCROLL_PX: f32 = 200.0;
pub const TIME_ZOOM_DRAG_PX: f32 = 120.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScaleTarget {
    /// The price axis of the candles, or with `tape` of the tape.
    Price {
        tape: bool,
    },
    Indicator(u64),
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScaleAction {
    Reset,
    Zoom {
        factor: f64,
        auto: (f64, f64),
        flip_span: Option<f64>,
    },
    Pan {
        delta: f64,
        height: f64,
        auto: (f64, f64),
    },
}
#[derive(Debug, Clone, Copy)]
pub enum AxisGesture {
    Time {
        drag: f32,
        scroll: f32,
        tape: bool,
    },
    ResizeTape {
        delta: f32,
        width: f32,
    },
    Scale {
        target: ScaleTarget,
        reset: bool,
        drag: f32,
        scroll: f32,
        auto: Option<(f64, f64)>,
        flip_span: Option<f64>,
        inverted: bool,
    },
    PaneBody {
        slot: u64,
        reset: bool,
        primary_free: bool,
        drag: [f32; 2],
        height: f32,
        auto: Option<(f64, f64)>,
        total: usize,
        scroll: f32,
    },
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sizing {
    Auto,
    Manual(f32),
    Collapsed,
}
#[derive(Debug, Clone, Copy)]
pub enum IndicatorGesture {
    Disclosure {
        slot: u64,
        clicked: bool,
        double_clicked: bool,
        collapsed: bool,
        minimum_height: f32,
    },
    Divider {
        slot: u64,
        reset: bool,
        delta: f32,
        height: f32,
    },
    Settings(u64),
    Guide {
        slot: u64,
        enabled: bool,
    },
}

/// The one cursor a time strip shows; never a second one beside the chart's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StripCursor {
    /// Over the strip: drag or scroll here zooms the time axis.
    Resize,
    /// Primary held on the strip: the drag reads the chart.
    Crosshair,
}

/// The strip's cursor from whether the pointer is `over` it, the primary
/// button is `held` on it, and the chart's own crosshair `chart_reads` the
/// pointer — which, past the strip, it keeps to itself.
#[must_use]
pub fn time_strip_cursor(over: bool, held: bool, chart_reads: bool) -> Option<StripCursor> {
    match (held, over) {
        (true, true) => Some(StripCursor::Crosshair),
        (true, false) => (!chart_reads).then_some(StripCursor::Crosshair),
        (false, true) => Some(StripCursor::Resize),
        (false, false) => None,
    }
}

/// The zoom factor `scroll` units of wheel travel ask of a time axis: up
/// (positive) zooms in, and [`SCROLL_ZOOM_PX`] of it doubles the zoom.
///
/// [`SCROLL_ZOOM_PX`]: crate::constants::SCROLL_ZOOM_PX
#[must_use]
pub fn wheel_zoom(scroll: f32) -> f32 {
    2.0_f32.powf(scroll / crate::constants::SCROLL_ZOOM_PX)
}

pub(crate) fn axis(model: &mut Model, gesture: AxisGesture) -> Vec<Effect> {
    let mut out = Vec::new();
    match gesture {
        AxisGesture::Time { drag, scroll, tape } => {
            for factor in [
                (drag != 0.0).then(|| (drag / TIME_ZOOM_DRAG_PX).exp()),
                (scroll != 0.0).then(|| wheel_zoom(scroll)),
            ]
            .into_iter()
            .flatten()
            {
                if tape {
                    out.push(Effect::ZoomTape(factor));
                } else {
                    model.viewport.zoom(factor);
                }
            }
        }
        AxisGesture::ResizeTape { delta, width } => out.push(Effect::ResizeTape { delta, width }),
        AxisGesture::Scale {
            target,
            reset,
            drag,
            scroll,
            auto,
            flip_span,
            inverted,
        } => {
            if reset {
                out.push(Effect::Scale {
                    target,
                    action: ScaleAction::Reset,
                });
            }
            if let Some(auto) = auto {
                if drag != 0.0 {
                    let sense = if flip_span.is_some() && inverted {
                        -1.0
                    } else {
                        1.0
                    };
                    out.push(Effect::Scale {
                        target,
                        action: ScaleAction::Zoom {
                            factor: f64::from(sense * drag / AXIS_ZOOM_DRAG_PX).exp(),
                            auto,
                            flip_span,
                        },
                    });
                }
                if scroll != 0.0 {
                    out.push(Effect::Scale {
                        target,
                        action: ScaleAction::Zoom {
                            factor: f64::from(-scroll / AXIS_ZOOM_SCROLL_PX).exp(),
                            auto,
                            flip_span: None,
                        },
                    });
                }
            }
        }
        AxisGesture::PaneBody {
            slot,
            reset,
            primary_free,
            drag,
            height,
            auto,
            total,
            scroll,
        } => {
            let target = ScaleTarget::Indicator(slot);
            if primary_free {
                if reset {
                    out.push(Effect::Scale {
                        target,
                        action: ScaleAction::Reset,
                    });
                }
                if total > 0 && drag[0] != 0.0 {
                    model.viewport.pan_pixels(drag[0], total);
                }
                if height > 1.0
                    && drag[1] != 0.0
                    && let Some(auto) = auto
                {
                    out.push(Effect::Scale {
                        target,
                        action: ScaleAction::Pan {
                            delta: f64::from(drag[1]),
                            height: f64::from(height),
                            auto,
                        },
                    });
                }
            }
            if scroll != 0.0 {
                model.viewport.zoom(wheel_zoom(scroll));
            }
        }
    }
    out
}

pub(crate) fn indicator(model: &mut Model, gesture: IndicatorGesture) -> Vec<Effect> {
    let mut out = Vec::new();
    match gesture {
        IndicatorGesture::Settings(slot) => model.ask(PaneAsk::IndicatorSettings(slot)),
        IndicatorGesture::Guide { slot, enabled } => {
            model.ask(PaneAsk::IndicatorGuide { slot, enabled });
        }
        IndicatorGesture::Disclosure {
            slot,
            clicked,
            double_clicked,
            collapsed,
            minimum_height,
        } => {
            if double_clicked && model.strip_expanded == Some(slot) {
                model.ask(PaneAsk::IndicatorSettings(slot));
                model.strip_expanded = None;
            } else if clicked {
                model.strip_expanded = collapsed.then_some(slot);
                out.push(Effect::IndicatorSizing {
                    slot,
                    sizing: if collapsed {
                        Sizing::Manual(minimum_height)
                    } else {
                        Sizing::Collapsed
                    },
                });
            }
        }
        IndicatorGesture::Divider {
            slot,
            reset,
            delta,
            height,
        } => {
            let sizing = if reset {
                Some(Sizing::Auto)
            } else {
                (delta != 0.0).then_some(Sizing::Manual(height - delta))
            };
            if let Some(sizing) = sizing {
                out.push(Effect::IndicatorSizing { slot, sizing });
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "pane_axis_tests.rs"]
mod pane_axis_tests;
