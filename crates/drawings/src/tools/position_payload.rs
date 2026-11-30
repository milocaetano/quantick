//! A position's own state and the edits its floating bar and the control plane make to it:
//! the ratio, the two zone colours, the zone opacity and the drawn width.
//!
//! `ratio` is always the ratio the plan's three prices make: it places a free projected
//! leg, and follows a pinned one, so a saved default stores what the trader sees.

use std::any::Any;

use serde::{Deserialize, Serialize};

use super::DrawingPayload;
use super::position_core::{Legs, MAX_RATIO, MIN_RATIO, MIN_WIDTH_BARS, Side, legs};
use crate::ChartPoint;

/// The ratios the risk/reward menu offers, as reward per unit of risk.
pub const RATIO_PRESETS: [f64; 3] = [1.0, 2.0, 3.0];
/// The ratio a fresh position opens with, until the trader saves another default.
pub const DEFAULT_RATIO: f64 = 1.0;
/// Factory zone colours: the trader's plan, not candle ink, so never `Buy`/`Sell`. The stop
/// is light grey where black would vanish ([`factory_stop_rgb`]).
pub const FACTORY_TARGET_RGB: Rgb = [0x38, 0x8E, 0x3C];
pub const FACTORY_STOP_RGB: Rgb = [0x00, 0x00, 0x00];
pub const FACTORY_STOP_RGB_ON_DARK: Rgb = [0xB2, 0xB5, 0xBE];
/// Factory zone opacity, in percent, for both zones.
pub const FACTORY_ZONE_OPACITY_PCT: u8 = 25;
/// The most a zone may be filled, in percent.
pub const MAX_ZONE_OPACITY_PCT: u8 = 100;
/// Two ratios this close are one preset.
const PRESET_TOLERANCE: f64 = 1e-6;
const FORMAT_VERSION: u32 = 1;

pub type Rgb = [u8; 3];

/// The position's own state; see the module docs for `ratio`.
#[derive(Debug, Clone, PartialEq)]
pub struct PositionPayload {
    pub ratio: f64,
    /// The dragged projected leg's offset from the entry, so moving the plan carries it.
    pub projected_offset: Option<f64>,
    pub target_rgb: Rgb,
    pub stop_rgb: Rgb,
    pub zone_opacity_pct: u8,
}

impl Default for PositionPayload {
    fn default() -> Self {
        Self {
            ratio: DEFAULT_RATIO,
            projected_offset: None,
            target_rgb: FACTORY_TARGET_RGB,
            stop_rgb: FACTORY_STOP_RGB,
            zone_opacity_pct: FACTORY_ZONE_OPACITY_PCT,
        }
    }
}

/// Why an edit was refused; nothing changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PositionRefusal {
    RatioOutOfRange,
    OpacityOutOfRange,
    WidthOutOfRange,
    /// The anchors share a bar or carry no market time, so a width in bars
    /// cannot be turned into the time an anchor moves to.
    WidthNeedsTime,
    /// The anchors make no plan: entry and edge at one price.
    NoPlan,
}

impl PositionRefusal {
    #[must_use]
    pub fn reason(self) -> &'static str {
        match self {
            Self::RatioOutOfRange => "ratio must be between 0.1 and 20 reward per unit of risk",
            Self::OpacityOutOfRange => "zone opacity must be between 0 and 100 percent",
            Self::WidthOutOfRange => "width must be between 14 and 100000 bars",
            Self::WidthNeedsTime => {
                "the position's anchors share a bar or have no market time; drag a width handle"
            }
            Self::NoPlan => "the position's entry and edge are at one price",
        }
    }
}

pub(super) fn valid_ratio(ratio: f64) -> bool {
    (MIN_RATIO..=MAX_RATIO).contains(&ratio)
}

/// Whether `theme`, a pane's drawing palette, paints on a light ground (the ground its
/// saved defaults are read from).
#[must_use]
pub fn light_ground(theme: &quantick_appearance::ResolvedTheme) -> bool {
    use quantick_appearance::{Ground, Token};
    Ground::of_canvas(theme.color(Token::ChartCanvas)) == Ground::Light
}

/// The stop colour a fresh position takes on `theme`.
#[must_use]
pub fn factory_stop_rgb(theme: &quantick_appearance::ResolvedTheme) -> Rgb {
    if light_ground(theme) {
        FACTORY_STOP_RGB
    } else {
        FACTORY_STOP_RGB_ON_DARK
    }
}

/// The preset `ratio` is, if it is one.
#[must_use]
pub fn preset_of(ratio: f64) -> Option<f64> {
    RATIO_PRESETS
        .into_iter()
        .find(|preset| (preset - ratio).abs() <= PRESET_TOLERANCE)
}

impl PositionPayload {
    #[must_use]
    pub fn pinned(&self, entry: f64) -> Option<f64> {
        self.projected_offset.map(|offset| entry + offset)
    }
    #[must_use]
    pub fn zone_alpha(&self) -> u8 {
        (u16::from(self.zone_opacity_pct.min(MAX_ZONE_OPACITY_PCT)) * 255 / 100) as u8
    }
    /// Keep `ratio` the ratio `plan` makes, held to the readable range.
    pub(super) fn follow(&mut self, plan: &Legs) {
        let ratio = plan.ratio();
        if ratio.is_finite() {
            self.ratio = ratio.clamp(MIN_RATIO, MAX_RATIO);
        }
    }
    /// Set the zone opacity, in percent.
    ///
    /// # Errors
    /// Above [`MAX_ZONE_OPACITY_PCT`].
    pub fn set_zone_opacity(&mut self, pct: u8) -> Result<(), PositionRefusal> {
        if pct > MAX_ZONE_OPACITY_PCT {
            return Err(PositionRefusal::OpacityOutOfRange);
        }
        self.zone_opacity_pct = pct;
        Ok(())
    }
}

/// The widest a position is set by a call, in bars.
pub const MAX_WIDTH_BARS: f32 = 100_000.0;

/// The drawn width in bars: the anchors' span, never under `MIN_WIDTH_BARS`.
#[must_use]
pub fn width_bars(anchors: &[ChartPoint]) -> f32 {
    match anchors {
        [entry, edge, ..] => (edge.bar - entry.bar).abs().max(MIN_WIDTH_BARS),
        _ => MIN_WIDTH_BARS,
    }
}

/// Make the position `bars` wide by moving its right-hand anchor in market time; the left
/// one and every price stay. The moved time is estimated at the anchors' mean pace, so it
/// is flagged [`ChartPoint::time_projected`] until its pane re-stamps it
/// (`SharedMarksMut::restamp`).
///
/// # Errors
/// A width out of range, or anchors that share a bar or carry no market
/// time to measure a bar in.
pub fn set_width_bars(anchors: &mut [ChartPoint], bars: f32) -> Result<(), PositionRefusal> {
    if !(MIN_WIDTH_BARS..=MAX_WIDTH_BARS).contains(&bars) {
        return Err(PositionRefusal::WidthOutOfRange);
    }
    let [a, b, ..] = anchors else {
        return Err(PositionRefusal::NoPlan);
    };
    let (left, right) = if a.bar <= b.bar { (a, b) } else { (b, a) };
    let span = right.bar - left.bar;
    let (Some(start), Some(end)) = (left.time_ms, right.time_ms) else {
        return Err(PositionRefusal::WidthNeedsTime);
    };
    if span <= 0.0 || end <= start {
        return Err(PositionRefusal::WidthNeedsTime);
    }
    let ms_per_bar = (end - start) as f64 / f64::from(span);
    right.time_projected |= bars != span;
    right.bar = left.bar + bars;
    right.time_ms = Some(start + (ms_per_bar * f64::from(bars)).round() as i64);
    Ok(())
}

/// Set the plan's ratio: the target moves, the entry and the stop never do. The edge
/// anchor becomes the stop, so the target is the projected leg.
///
/// # Errors
/// A ratio outside the readable range, or anchors that make no plan.
pub fn set_plan_ratio(
    side: Side,
    anchors: &mut [ChartPoint],
    payload: &mut PositionPayload,
    ratio: f64,
) -> Result<(), PositionRefusal> {
    if !valid_ratio(ratio) {
        return Err(PositionRefusal::RatioOutOfRange);
    }
    let [entry, edge, ..] = anchors else {
        return Err(PositionRefusal::NoPlan);
    };
    let plan = legs(
        side,
        entry.price,
        edge.price,
        payload.ratio,
        payload.pinned(entry.price),
    )
    .ok_or(PositionRefusal::NoPlan)?;
    edge.price = plan.stop;
    payload.ratio = ratio;
    payload.projected_offset = None;
    Ok(())
}

/// `#RRGGBB`.
#[must_use]
pub fn rgb_hex([r, g, b]: Rgb) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// `#RRGGBB`, either case, the `#` required.
#[must_use]
pub fn parse_rgb_hex(text: &str) -> Option<Rgb> {
    let digits = text.strip_prefix('#')?;
    if digits.len() != 6 || !digits.is_ascii() {
        return None;
    }
    let byte = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

/// The look a preset and a saved default carry. Every field is optional on read: an older
/// payload takes the factory colours.
#[derive(Serialize, Deserialize)]
pub(super) struct PresetData {
    pub version: u32,
    pub ratio: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone_opacity_pct: Option<u8>,
}

#[derive(Serialize, Deserialize)]
struct SavedData {
    #[serde(flatten)]
    look: PresetData,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    projected_offset: Option<f64>,
}

impl PositionPayload {
    fn look(&self) -> PresetData {
        PresetData {
            version: FORMAT_VERSION,
            ratio: self.ratio,
            target_color: Some(rgb_hex(self.target_rgb)),
            stop_color: Some(rgb_hex(self.stop_rgb)),
            zone_opacity_pct: Some(self.zone_opacity_pct),
        }
    }
    /// The look `data` states, or `None` for one this version cannot read. A missing field
    /// keeps this payload's, which opened on the pane's ground.
    fn read_look(&self, data: &PresetData) -> Option<(f64, Rgb, Rgb, u8)> {
        let colour = |text: &Option<String>, held| match text {
            Some(text) => parse_rgb_hex(text),
            None => Some(held),
        };
        let opacity = data.zone_opacity_pct.unwrap_or(self.zone_opacity_pct);
        (data.version == FORMAT_VERSION
            && valid_ratio(data.ratio)
            && opacity <= MAX_ZONE_OPACITY_PCT)
            .then_some(())?;
        Some((
            data.ratio,
            colour(&data.target_color, self.target_rgb)?,
            colour(&data.stop_color, self.stop_rgb)?,
            opacity,
        ))
    }
    fn take_look(&mut self, (ratio, target, stop, opacity): (f64, Rgb, Rgb, u8)) {
        self.ratio = ratio;
        self.target_rgb = target;
        self.stop_rgb = stop;
        self.zone_opacity_pct = opacity;
    }
}

impl DrawingPayload for PositionPayload {
    /// A mark with the factory look wears its ground's whole factory look; its ratio is the
    /// plan's, never reset.
    fn apply_theme_defaults(&mut self, theme: &quantick_appearance::ResolvedTheme) {
        self.target_rgb = FACTORY_TARGET_RGB;
        self.stop_rgb = factory_stop_rgb(theme);
        self.zone_opacity_pct = FACTORY_ZONE_OPACITY_PCT;
    }
    /// The look is the colours and the opacity, not the ratio, so a light pane's black stop
    /// still turns grey on a dark one after a preset pick or leg drag.
    fn same_look(&self, other: &dyn DrawingPayload) -> bool {
        other.as_any().downcast_ref::<Self>().is_some_and(|other| {
            (self.target_rgb, self.stop_rgb, self.zone_opacity_pct)
                == (other.target_rgb, other.stop_rgb, other.zone_opacity_pct)
        })
    }
    fn clone_box(&self) -> Box<dyn DrawingPayload> {
        Box::new(self.clone())
    }
    fn eq_dyn(&self, other: &dyn DrawingPayload) -> bool {
        other
            .as_any()
            .downcast_ref::<Self>()
            .is_some_and(|other| self == other)
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    /// A preset is the look: ratio, colours and opacity, never a pinned leg or a width.
    fn export_preset(&self) -> Option<toml::Value> {
        toml::Value::try_from(self.look()).ok()
    }
    fn import_preset(&mut self, value: &toml::Value) -> bool {
        let Some(look) = PresetData::deserialize(value.clone())
            .ok()
            .and_then(|data| self.read_look(&data))
        else {
            return false;
        };
        self.take_look(look);
        true
    }
    fn export_saved(&self) -> Option<toml::Value> {
        toml::Value::try_from(SavedData {
            look: self.look(),
            projected_offset: self.projected_offset,
        })
        .ok()
    }
    fn import_saved(&mut self, value: &toml::Value) -> bool {
        let Ok(data) = SavedData::deserialize(value.clone()) else {
            return false;
        };
        let Some(look) = self.read_look(&data.look) else {
            return false;
        };
        if data
            .projected_offset
            .is_some_and(|offset| !offset.is_finite())
        {
            return false;
        }
        self.take_look(look);
        self.projected_offset = data.projected_offset;
        true
    }
}

#[cfg(test)]
#[path = "position_payload_tests.rs"]
mod tests;
