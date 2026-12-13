//! One chart's footprint setup against the window's. A chart follows the window's
//! last setup until configured on its own; a tab whose workspace pins a style keeps
//! that style while every other knob follows the window.

use crate::footprint_config::{FootprintConfig, FootprintStyle};

/// What a chart draws its footprint with.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChartFootprint {
    /// The setup drawn with, while it is not the window's own.
    config: Option<FootprintConfig>,
    /// Only the style is the chart's: `config` is the window's on that style.
    style_only: bool,
}

impl ChartFootprint {
    #[must_use]
    pub fn resolve<'a>(&'a self, window: &'a FootprintConfig) -> &'a FootprintConfig {
        self.config.as_ref().unwrap_or(window)
    }

    /// Whether the chart was configured on its own, knobs and all.
    #[must_use]
    pub fn is_own(&self) -> bool {
        self.config.is_some() && !self.style_only
    }

    /// The chart's own setup from here on; `None` follows the window again.
    pub fn set_own(&mut self, config: Option<FootprintConfig>) {
        self.config = config;
        self.style_only = false;
    }

    /// Hold `style`. A chart configured on its own keeps its other knobs; one
    /// following the window keeps following it on every knob but the style.
    pub fn pin_style(&mut self, style: FootprintStyle, window: &FootprintConfig) {
        match self.config.as_mut() {
            Some(own) if !self.style_only => own.style = style,
            _ => {
                self.config = Some(FootprintConfig {
                    style,
                    ..window.clone()
                });
                self.style_only = true;
            }
        }
    }

    /// Hold the style it draws with now. No pixel changes.
    pub fn pin_current_style(&mut self, window: &FootprintConfig) {
        self.pin_style(self.resolve(window).style, window);
    }

    /// The window's setup moved: a chart holding only its style takes every
    /// other knob.
    pub fn follow(&mut self, window: &FootprintConfig) {
        if let (true, Some(pinned)) = (self.style_only, self.config.as_ref()) {
            let style = pinned.style;
            self.config = Some(FootprintConfig {
                style,
                ..window.clone()
            });
        }
    }
}

#[cfg(test)]
#[path = "chart_footprint_tests.rs"]
mod chart_footprint_tests;
