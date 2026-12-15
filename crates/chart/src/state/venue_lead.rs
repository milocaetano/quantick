//! The venue's history of the first bar's bucket, merged into that bar.
//!
//! A time chart's first bar opens on the first print retained, inside its bucket;
//! the lead (`quantick_sources::candles::seam_lead`) is the venue's record of the stretch
//! before that print, merged in front of the first bar ([`Bar::absorb`]) only when
//! it is the same bucket and ended before the first print. Deterministic: same prints
//! and lead in, same bars out; [`ChartState::seam_bar_partial`] flags a missed stretch.

use quantick_engine::Bar;
use quantick_engine::bar_registry::BarConfiguration;
use quantick_engine::time_bucket::time_bucket_start;

use super::ChartState;

/// The lead a chart holds, and where it stands against the first bar.
#[derive(Debug, Clone, Default)]
pub(super) struct VenueLead {
    bar: Option<Bar>,
    /// The first closed bar as the builder cut it, while the lead is merged
    /// into it.
    seated_on: Option<Bar>,
    /// Whether the first closed bar was judged against the lead already.
    judged: bool,
    /// Whether the lead and the prints together hold the first bar's whole
    /// bucket up to its first print.
    covers: bool,
}

impl VenueLead {
    /// The same lead, judged afresh against a series about to be rebuilt.
    pub(super) fn carried(&self) -> Self {
        Self {
            bar: self.bar.clone(),
            covers: self.covers,
            ..Self::default()
        }
    }

    /// The bars were cut again: nothing is merged into them yet.
    pub(super) fn rebuilt(&mut self) {
        self.seated_on = None;
        self.judged = false;
    }

    /// Hold `lead` instead, putting the first closed bar back as the prints
    /// cut it; whether the lead changed. The caller seats the new one.
    pub(super) fn replace(&mut self, lead: Option<Bar>, covers: bool, bars: &mut [Bar]) -> bool {
        if self.bar == lead {
            return std::mem::replace(&mut self.covers, covers) != covers;
        }
        self.covers = covers;
        if let (Some(raw), Some(first)) = (self.seated_on.take(), bars.first_mut()) {
            *first = raw;
        }
        self.judged = false;
        self.bar = lead;
        true
    }

    /// Merge the lead into the first closed bar, once per cut of the series, or into
    /// `partial` (just handed over by the builder) while no bar has closed.
    pub(super) fn seat(
        &mut self,
        spec: BarConfiguration,
        bars: &mut [Bar],
        partial: &mut Option<Bar>,
    ) {
        let Some(lead) = self.bar.as_ref() else {
            return;
        };
        if let Some(first) = bars.first_mut() {
            if self.judged {
                return;
            }
            self.judged = true;
            if fits(spec, lead, first) {
                let merged = merged(lead, first);
                self.seated_on = Some(std::mem::replace(first, merged));
            }
        } else if let Some(forming) = partial.as_mut()
            && fits(spec, lead, forming)
        {
            *forming = merged(lead, forming);
        }
    }

    /// The lead, when it is merged into the first bar: `forming` is the
    /// builder's own forming bar.
    pub(super) fn merged_lead(
        &self,
        spec: BarConfiguration,
        bars: &[Bar],
        forming: Option<&Bar>,
    ) -> Option<&Bar> {
        let lead = self.bar.as_ref()?;
        if self.seated_on.is_some() {
            return Some(lead);
        }
        let forming = forming.filter(|_| bars.is_empty())?;
        fits(spec, lead, forming).then_some(lead)
    }

    /// The first bar's open as the prints alone cut it.
    pub(super) fn first_print_open_ms(&self, bars: &[Bar], forming: Option<&Bar>) -> Option<i64> {
        self.seated_on
            .as_ref()
            .or_else(|| bars.first())
            .or(forming)
            .map(|bar| bar.open_time)
    }

    /// Whether the first bar knowingly misses part of its bucket: its first print came
    /// after the bucket opened and no lead reaching that print is merged in front.
    pub(super) fn seam_partial(
        &self,
        spec: BarConfiguration,
        bars: &[Bar],
        forming: Option<&Bar>,
    ) -> bool {
        let (Some(interval), Some(first)) = (
            spec.time_interval_ms(),
            self.first_print_open_ms(bars, forming),
        ) else {
            return false;
        };
        let merged = self.bar.is_none() || self.merged_lead(spec, bars, forming).is_some();
        time_bucket_start(first, interval) < first && !(self.covers && merged)
    }
}

impl ChartState {
    /// Merge `lead` into the first bar where it fits (see [`self`]); `None`
    /// takes it away. `covers_seam`: nothing of the bucket before the first
    /// print is left out. Whether either changed.
    pub fn set_venue_lead(&mut self, lead: Option<Bar>, covers_seam: bool) -> bool {
        let changed = self.venue_lead.replace(lead, covers_seam, &mut self.bars);
        if changed {
            self.refresh_partial();
            self.bump_series_revision();
        }
        changed
    }

    /// The lead merged into the first bar, when it is: that bar summarises
    /// venue candles *and* prints.
    #[must_use]
    pub fn venue_lead(&self) -> Option<&Bar> {
        let (spec, forming) = (self.spec, self.builder.partial());
        self.venue_lead.merged_lead(spec, &self.bars, forming)
    }

    /// Whether the first bar knowingly misses part of its bucket — true on a
    /// chart with no venue history, whose first bar is the prints' alone.
    #[must_use]
    pub fn seam_bar_partial(&self) -> bool {
        let forming = self.builder.partial();
        self.venue_lead.seam_partial(self.spec, &self.bars, forming)
    }

    /// The first bar's open as its prints alone cut it, which a lead is cut against.
    #[must_use]
    pub fn first_print_open_ms(&self) -> Option<i64> {
        let forming = self.builder.partial();
        self.venue_lead.first_print_open_ms(&self.bars, forming)
    }
}

/// Whether `lead` belongs in front of `first`, a bar as the prints cut it:
/// a time chart's, the same bucket, and over before the first print.
fn fits(spec: BarConfiguration, lead: &Bar, first: &Bar) -> bool {
    spec.time_interval_ms().is_some_and(|interval| {
        lead.close_time < first.open_time
            && time_bucket_start(lead.open_time, interval)
                == time_bucket_start(first.open_time, interval)
    })
}

fn merged(lead: &Bar, first: &Bar) -> Bar {
    let mut bar = lead.clone();
    bar.absorb(first);
    bar
}

#[cfg(test)]
#[path = "venue_lead_tests.rs"]
mod venue_lead_tests;
