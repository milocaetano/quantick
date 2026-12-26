//! Whether two configs are the same setting, field for field, without
//! formatting either: floats and decimals compare by representation.
use super::{
    BubbleDisplayScale, BubbleRenderMode, BubbleSizeReference, BubbleStyle, DisplayGrouping,
    HeatmapConfig, HeatmapTheme, IntensityMode, LaneView, LaneWindow, MarketHold, OldTapeFold,
    TickBubbleStyle, TickReferenceMode, ViewportBubbleScale,
};
use rust_decimal::Decimal;

impl HeatmapConfig {
    /// Whether `other` is this very setting. Floats compare by their bits and
    /// decimals by their representation, so unlike `==` a NaN is identical to
    /// itself, while -0.0 differs from 0.0 and 0.10 from 0.1: the distinctions
    /// the `Debug` rendering prints.
    #[must_use]
    pub fn identical(&self, other: &Self) -> bool {
        Exact::exact(self, other)
    }
}

pub(super) trait Exact {
    fn exact(&self, other: &Self) -> bool;
}

/// Types with no float or decimal inside, where `==` is already exact.
macro_rules! exact_by_eq {
    ($($ty:ty),+ $(,)?) => {$(
        impl Exact for $ty {
            fn exact(&self, other: &Self) -> bool {
                self == other
            }
        }
    )+};
}

exact_by_eq!(
    bool,
    i64,
    u32,
    usize,
    [u8; 3],
    DisplayGrouping,
    HeatmapTheme,
    super::theme::PaletteChoice,
    BubbleRenderMode,
    BubbleSizeReference,
    TickReferenceMode,
    MarketHold,
    OldTapeFold,
    LaneView,
    crate::heat_profile::HeatProfile,
    Option<super::HeatColours>,
);

/// The first field, in declaration order, two values differ in exactly.
pub(crate) trait FirstDifference {
    fn first_difference(&self, other: &Self) -> Option<&'static str>;
}

/// Every field by name, in declaration order: the destructuring has no `..`,
/// so a field added to a struct does not compile until its row names it too.
macro_rules! exact_fields {
    ($($ty:ident { $($field:ident),+ $(,)? })+) => {$(
        impl $crate::config::exact::FirstDifference for $ty {
            fn first_difference(&self, other: &Self) -> Option<&'static str> {
                let $ty { $($field),+ } = self;
                $(if !$crate::config::exact::Exact::exact($field, &other.$field) {
                    return Some(stringify!($field));
                })+
                None
            }
        }

        impl $crate::config::exact::Exact for $ty {
            fn exact(&self, other: &Self) -> bool {
                $crate::config::exact::FirstDifference::first_difference(self, other).is_none()
            }
        }
    )+};
}
pub(super) use exact_fields;

exact_fields! {
    TickBubbleStyle {
        reference_quantity, reference_mode, viewport_scale, zoom_regions, max_radius,
        label_min_radius, opacity,
    }
    ViewportBubbleScale { x_units_per_pixel, price_units_per_pixel }
    BubbleStyle {
        min_radius, max_radius, opacity, outline_width, halo_strength, detail_min_radius,
        readable_min_radius, render_mode, sphere_shading,
        sphere_highlight, size_reference, size_reference_quantity, min_quantity,
        side_offset, show_quantity_labels,
        show_trade_count, label_min_radius, buy_color, sell_color, front_color,
        label_color, viewport_scale, display_scale,
    }
    BubbleDisplayScale { tape, candle }
}

impl Exact for f32 {
    fn exact(&self, other: &Self) -> bool {
        self.to_bits() == other.to_bits()
    }
}

impl Exact for f64 {
    fn exact(&self, other: &Self) -> bool {
        self.to_bits() == other.to_bits()
    }
}

impl Exact for Decimal {
    fn exact(&self, other: &Self) -> bool {
        self.serialize() == other.serialize()
    }
}

impl<T: Exact> Exact for Option<T> {
    fn exact(&self, other: &Self) -> bool {
        match (self, other) {
            (Some(value), Some(other)) => value.exact(other),
            (None, None) => true,
            (Some(_) | None, _) => false,
        }
    }
}

impl Exact for LaneWindow {
    fn exact(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Auto { zoom }, Self::Auto { zoom: other }) => zoom.exact(other),
            (Self::Fixed { ms }, Self::Fixed { ms: other }) => ms == other,
            (Self::Auto { .. } | Self::Fixed { .. }, _) => false,
        }
    }
}

impl Exact for IntensityMode {
    fn exact(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Fixed(maximum), Self::Fixed(other)) => maximum.exact(other),
            (Self::BookScale, Self::BookScale) => true,
            (Self::BookScale | Self::Fixed(_), _) => false,
        }
    }
}
