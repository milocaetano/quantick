//! What the `QUANTICK_STRATEGY_DEMO` scene stages, decided from chart facts.
//!
//! [`plan`] turns a [`StrategyDemoMode`] and the newest closed bar into the
//! region's two anchors, the arming form, the instance name and how the scene
//! [`Finish`]es. The host owns every mutation: it places the rectangle, names
//! it [`DEMO_REGION`], arms the instance and applies the finish.

use quantick_alerts::sound::{AlertSound, SoundCategory};
use quantick_control_wire::held::Invariant as _;
use quantick_drawings::ChartPoint;
use quantick_engine::Side;
use quantick_strategy::presets::{DEFAULT_ALARM_PLAY_SECS, StoredPreset};

use super::StrategyDemoMode;

/// Fewest closed bars before the scene stages: enough for the shipped
/// 20-body window to be warm and the rectangle to have tape to span.
pub const DEMO_STRATEGY_MIN_SLOTS: usize = 25;
/// How far back of the newest bar the rectangle's left edge sits.
pub const DEMO_STRATEGY_LOOKBACK_BARS: usize = 40;
/// How far past the newest bar its right edge reaches, keeping the region
/// alive into the future like a stretched hand-drawn one.
pub const DEMO_STRATEGY_AHEAD_BARS: f32 = 6.0;
/// Half-height of the region, as a fraction of the newest close.
pub const DEMO_STRATEGY_BAND_FRACTION: f64 = 0.03;
/// The name the staged rectangle carries.
pub const DEMO_REGION: &str = "demo region";

/// How the scene ends once the region exists and any instance is armed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Finish {
    /// Nothing more: the armed instance is the scene.
    Armed,
    /// Stand a provisional mark on the alarm badge and drop the selection.
    ///
    /// The tape reaches that mark only when a force bar happens to be
    /// half-formed, so the scene stages it rather than waiting for a market
    /// that may not oblige before the shutter.
    PreviewBadge,
    /// Pull both anchors to `behind_bar` and drop the selection.
    ///
    /// Ending the span the way the trader does, by moving the rectangle:
    /// stamping the state on would photograph the words over a band that can
    /// still fire, a scene the application cannot produce.
    EndAt { behind_bar: f32 },
    /// Mark the region off the series and drop the selection: a re-cut
    /// stranding an anchor sets this on a real chart, and nothing scripted
    /// can provoke one on cue.
    OffSeries,
    /// Open the arming dialog on the region, its sound picker dropped open
    /// when `sound_picker`.
    Popup { sound_picker: bool },
}

/// One staged strategy scene.
#[derive(Debug, Clone, PartialEq)]
pub struct StrategyDemoPlan {
    /// `(bar, price, slot whose open time the anchor carries)`; past the
    /// newest bar no market time exists to name, so that anchor carries none.
    anchors: [(f32, f64, Option<usize>); 2],
    /// The arming form, as the dialog would hold it.
    pub form: StoredPreset,
    /// The instance name to arm the region with; `None` leaves it unarmed.
    pub armed_as: Option<&'static str>,
    pub finish: Finish,
}

impl StrategyDemoPlan {
    /// The two rectangle anchors, each carrying the open time `time` gives
    /// its slot.
    pub fn points(&self, mut time: impl FnMut(usize) -> Option<i64>) -> [ChartPoint; 2] {
        self.anchors
            .map(|(bar, price, slot)| ChartPoint::at_time(bar, price, slot.and_then(&mut time)))
    }
}

/// The scene for `mode` over a chart with `closed_slots` closed bars, the
/// newest closing at `newest_close`; `None` keeps the hook armed for a later
/// frame.
///
/// The newest *closed* bar anchors the scene: the forming partial has no
/// close on almost every frame, and staging on it would photograph nothing.
#[must_use]
pub fn plan(
    mode: StrategyDemoMode,
    closed_slots: usize,
    newest_close: Option<f64>,
) -> Option<StrategyDemoPlan> {
    if closed_slots < DEMO_STRATEGY_MIN_SLOTS {
        return None;
    }
    let close = newest_close?;
    let newest = closed_slots - 1;
    let start = newest.saturating_sub(DEMO_STRATEGY_LOOKBACK_BARS);
    #[allow(clippy::cast_precision_loss)]
    let anchors = [
        (
            start as f32,
            close * (1.0 - DEMO_STRATEGY_BAND_FRACTION),
            Some(start),
        ),
        (
            newest as f32 + DEMO_STRATEGY_AHEAD_BARS,
            close * (1.0 + DEMO_STRATEGY_BAND_FRACTION),
            None,
        ),
    ];
    let alarm = matches!(
        mode,
        StrategyDemoMode::AlarmPopup | StrategyDemoMode::AlarmSounds | StrategyDemoMode::AlarmBadge
    );
    let armed_as = match mode {
        StrategyDemoMode::AlarmBadge => Some("demo alarm"),
        StrategyDemoMode::Armed | StrategyDemoMode::EndedBadge | StrategyDemoMode::PausedBadge => {
            Some("demo BF")
        }
        StrategyDemoMode::Popup | StrategyDemoMode::AlarmPopup | StrategyDemoMode::AlarmSounds => {
            None
        }
    };
    #[allow(clippy::cast_precision_loss)]
    let finish = match mode {
        StrategyDemoMode::Armed => Finish::Armed,
        StrategyDemoMode::AlarmBadge => Finish::PreviewBadge,
        // Two bars behind the tape: arming accepted the band only because it
        // reached `DEMO_STRATEGY_AHEAD_BARS` past the newest bar.
        StrategyDemoMode::EndedBadge => Finish::EndAt {
            behind_bar: closed_slots.saturating_sub(2) as f32,
        },
        StrategyDemoMode::PausedBadge => Finish::OffSeries,
        StrategyDemoMode::Popup | StrategyDemoMode::AlarmPopup => Finish::Popup {
            sound_picker: false,
        },
        StrategyDemoMode::AlarmSounds => Finish::Popup { sound_picker: true },
    };
    Some(StrategyDemoPlan {
        anchors,
        form: form(alarm, mode == StrategyDemoMode::AlarmBadge),
        armed_as,
        finish,
    })
}

/// The buy starting point; the alarm scenes tick the checkbox the trader
/// would tick, and the share gate under it, so the section is unfolded with
/// every control it owns on screen.
fn form(alarm: bool, alarm_only: bool) -> StoredPreset {
    let mut form = StoredPreset::starting_point(Side::Buy);
    if alarm {
        form.alarm = true;
        form.alarm_when = "share".to_owned();
        form.alarm_repeat = "cooldown".to_owned();
        // A library clip with a cut, so the row that exists only for a clip is
        // on screen too. The first standard clip, whatever it is called: a
        // name here would go stale the day a clip is renamed, and the scene
        // would silently photograph the system-sound caveat instead.
        let clip = AlertSound::in_category(SoundCategory::Standard)
            .next()
            .invariant("the shipped library has a standard clip");
        form.alarm_sound = clip.token().to_owned();
        form.alarm_play_secs = Some(DEFAULT_ALARM_PLAY_SECS);
    }
    form.alarm_only = alarm_only;
    form
}

#[cfg(test)]
mod tests;
