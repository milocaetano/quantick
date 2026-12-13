//! A theme's ink for an indicator plot nobody restyled, authored as
//! `[plot_ink."<indicator title>"]` with `<plot title> = colour` rows. The
//! table belongs to the surface that authors it: a derived surface (the
//! order-flow pane, the title strip) never inherits it, so a plot there keeps
//! the colour its script declared.
use std::collections::BTreeMap;

use crate::{ColorValue, PremultipliedRgba, ResolvedTheme, ThemeError};

/// Authored rows: indicator title, then plot title, to a colour.
pub(crate) type PlotInkDocument = BTreeMap<String, BTreeMap<String, ColorValue>>;
/// Resolved rows: indicator title, then plot title, to an opaque ink.
pub(crate) type PlotInks = BTreeMap<String, BTreeMap<String, PremultipliedRgba>>;

pub(crate) fn resolve(authored: &PlotInkDocument) -> Result<PlotInks, ThemeError> {
    let named = |field: &str, name: &str| {
        if name.trim().is_empty() || name.chars().any(char::is_control) {
            Err(ThemeError::new(
                field,
                "titles must be non-empty without control characters",
            ))
        } else {
            Ok(name.to_owned())
        }
    };
    let mut inks = PlotInks::new();
    for (indicator, plots) in authored {
        let field = format!("plot_ink.{indicator}");
        let rows = inks.entry(named(&field, indicator)?).or_default();
        for (plot, value) in plots {
            let field = format!("{field}.{plot}");
            let ink = value.resolve(&field)?;
            if ink.to_array()[3] != 255 {
                return Err(ThemeError::new(
                    field,
                    "must be opaque: indicator plot styles use RGB",
                ));
            }
            rows.insert(named(&field, plot)?, ink);
        }
    }
    Ok(inks)
}

impl ResolvedTheme {
    /// The ink this surface gives `plot` of `indicator` when the trader set no
    /// colour; `None` keeps the colour the indicator declared. Opaque, so its
    /// bytes are straight RGB too.
    pub fn plot_ink(&self, indicator: &str, plot: &str) -> Option<PremultipliedRgba> {
        self.plot_ink.get(indicator)?.get(plot).copied()
    }

    /// Whether this surface authors any plot ink: a derived surface that would
    /// otherwise be this theme itself must then be resolved apart, ink-free.
    pub(crate) fn has_plot_ink(&self) -> bool {
        !self.plot_ink.is_empty()
    }
}

#[cfg(test)]
#[path = "plot_ink_tests.rs"]
mod plot_ink_tests;
