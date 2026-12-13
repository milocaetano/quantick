//! Theme inheritance is a statement of ownership, never a comparison of values.
use super::{CandlePreset, ChartStyle};
use quantick_appearance::{Inheritance, ResolvedTheme, Token};

/// Missing legacy markers mean explicit. Only fresh charts start inherited.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChartColorOwnership {
    pub fill_opacity: Inheritance,
    pub bull_fill: Inheritance,
    pub bear_fill: Inheritance,
    pub bull_outline: Inheritance,
    pub bear_outline: Inheritance,
    pub wick: Inheritance,
    pub background: Inheritance,
    pub grid: Inheritance,
    /// The candle contour width a fresh chart takes from its theme.
    pub outline_width: Inheritance,
    /// The contour's opacity, likewise.
    pub outline_opacity: Inheritance,
    /// The wick's opacity, likewise.
    pub wick_opacity: Inheritance,
    /// Whether the time grid is the theme's answer or the trader's.
    pub time_grid: Inheritance,
}
impl ChartColorOwnership {
    pub const fn inherited() -> Self {
        Self {
            fill_opacity: Inheritance::Theme,
            bull_fill: Inheritance::Theme,
            bear_fill: Inheritance::Theme,
            bull_outline: Inheritance::Theme,
            bear_outline: Inheritance::Theme,
            wick: Inheritance::Theme,
            background: Inheritance::Theme,
            grid: Inheritance::Theme,
            outline_width: Inheritance::Theme,
            outline_opacity: Inheritance::Theme,
            wick_opacity: Inheritance::Theme,
            time_grid: Inheritance::Theme,
        }
    }
}
impl ChartStyle {
    /// Capture the whole visible look for a user-named preset.
    pub fn snapshot(mut self) -> Self {
        self.ownership = ChartColorOwnership::default();
        self
    }
    /// A built-in preset owns candle colors and opacity, leaving canvas ownership intact.
    pub fn apply_preset(&mut self, preset: CandlePreset) {
        self.candles = preset.style();
        self.ownership = ChartColorOwnership {
            background: self.ownership.background,
            grid: self.ownership.grid,
            time_grid: self.ownership.time_grid,
            ..ChartColorOwnership::default()
        };
    }
    /// The first theme-owned field this style changes, as a refusal naming the
    /// ownership marker that would make the value the trader's. `stored` is the
    /// style the pane holds and `shown` the style it paints: a value equal to either is
    /// an echo. Accepting a theme-owned edit would drop it silently on resolve.
    pub fn theme_owned_edit(&self, stored: &Self, shown: &Self) -> Option<&'static str> {
        macro_rules! owned {
            ($marker:ident, $($path:ident).+) => {
                if self.ownership.$marker == Inheritance::Theme
                    && self.$($path).+ != stored.$($path).+
                    && self.$($path).+ != shown.$($path).+
                {
                    return Some(concat!(
                        stringify!($($path).+),
                        " is owned by the theme and the new value would be ignored; ",
                        "set ownership.",
                        stringify!($marker),
                        " to \"explicit\" to make it yours"
                    ));
                }
            };
        }
        owned!(fill_opacity, candles.fill_opacity);
        owned!(bull_fill, candles.bull_fill);
        owned!(bear_fill, candles.bear_fill);
        owned!(bull_outline, candles.bull_outline);
        owned!(bear_outline, candles.bear_outline);
        owned!(wick, candles.wick);
        owned!(background, canvas.background);
        owned!(grid, canvas.grid);
        owned!(outline_width, candles.outline_width);
        owned!(outline_opacity, candles.outline_opacity);
        owned!(wick_opacity, candles.wick_opacity);
        owned!(time_grid, canvas.time_grid_enabled);
        None
    }
    /// Resolve inherited fields from a validated theme. RGB-only fields are
    /// guaranteed opaque by the appearance resolver, so no alpha is discarded.
    pub fn apply_theme(&mut self, theme: &ResolvedTheme) -> bool {
        let before = *self;
        self.candles.fill_opacity = self
            .ownership
            .fill_opacity
            .resolve(self.candles.fill_opacity, || theme.candle_fill_opacity);
        self.candles.outline_width = self
            .ownership
            .outline_width
            .resolve(self.candles.outline_width, || theme.candle_outline_width);
        self.candles.outline_opacity = self
            .ownership
            .outline_opacity
            .resolve(self.candles.outline_opacity, || {
                theme.candle_outline_opacity
            });
        self.candles.wick_opacity = self
            .ownership
            .wick_opacity
            .resolve(self.candles.wick_opacity, || theme.candle_wick_opacity);
        self.canvas.time_grid_enabled = self
            .ownership
            .time_grid
            .resolve(self.canvas.time_grid_enabled, || theme.chart_time_grid);
        let rgb = |token| {
            let [r, g, b, _] = theme.color(token).to_array();
            [r, g, b]
        };
        self.candles.bull_fill = self
            .ownership
            .bull_fill
            .resolve(self.candles.bull_fill, || rgb(Token::Buy));
        self.candles.bear_fill = self
            .ownership
            .bear_fill
            .resolve(self.candles.bear_fill, || rgb(Token::Sell));
        self.candles.bull_outline = self
            .ownership
            .bull_outline
            .resolve(self.candles.bull_outline, || rgb(Token::CandleBullOutline));
        self.candles.bear_outline = self
            .ownership
            .bear_outline
            .resolve(self.candles.bear_outline, || rgb(Token::CandleBearOutline));
        self.candles.wick = self
            .ownership
            .wick
            .resolve(self.candles.wick, || rgb(Token::CandleWick));
        self.canvas.background = self
            .ownership
            .background
            .resolve(self.canvas.background, || rgb(Token::ChartCanvas));
        self.canvas.grid = self
            .ownership
            .grid
            .resolve(self.canvas.grid, || rgb(Token::ChartGrid));
        *self != before
    }
}

#[cfg(test)]
#[path = "provenance_inline_tests.rs"]
mod provenance_inline_tests;

/// Cheap frame gate: re-resolve only after the theme or chart inputs change.
#[derive(Debug, Default)]
pub struct ChartThemeSync {
    last: Option<(u64, ChartStyle)>,
}
impl ChartThemeSync {
    pub fn sync(
        &mut self,
        style: &mut ChartStyle,
        appearance: &quantick_appearance::Appearance,
    ) -> bool {
        if self.last == Some((appearance.revision(), *style)) {
            return false;
        }
        let changed = style.apply_theme(appearance.resolved());
        self.last = Some((appearance.revision(), *style));
        changed
    }
}

#[cfg(test)]
#[path = "sync_tests.rs"]
mod sync_tests;

#[cfg(test)]
#[path = "bookmap_tests.rs"]
mod bookmap_tests;
