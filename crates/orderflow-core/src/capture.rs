//! What the liquidity history needs from its settings: the capture half of a
//! heatmap config, with no look, layout or lane in it.
//!
//! Contract: [`LiquidityHistory`](crate::history::LiquidityHistory) is generic
//! over [`CaptureSettings`]; it sanitizes what it is given and reads only
//! [`CaptureSettings::capture`]. The view's config implements the trait, so a
//! shell keeps one settings value while the core never names it.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::heat_profile::HeatProfile;

pub const MIN_RETENTION_MS: i64 = 1_000;
pub const MAX_RETENTION_MS: i64 = 7 * 24 * 60 * 60 * 1_000;
/// Default number of price rows requested by adaptive visual grouping.
/// Thin rows are the Bookmap look: aggregating too much sums liquidity until
/// every band saturates into one yellow wall.
pub const DEFAULT_ADAPTIVE_ROWS: u32 = 128;
pub const MIN_ADAPTIVE_ROWS: u32 = 16;
pub const MAX_ADAPTIVE_ROWS: u32 = 2_000;
pub const MAX_DISPLAY_GROUP_MULTIPLE: u32 = 1_000_000;
/// Default history window: ten hours, so a whole futures day (B3 trades from
/// 09:00 to 18:25) keeps its story — every bubble since the open, and where a
/// wall lived, when it was eaten and when it was pulled. The run, aggression
/// and byte caps still bound it.
pub const DEFAULT_RETENTION_MS: i64 = 10 * 60 * 60 * 1_000;
pub const DEFAULT_BUBBLE_CLUSTER_MS: i64 = 200;
/// Default distance accepted when correlating a depth reduction and aggression.
pub const DEFAULT_LIQUIDITY_CORRELATION_MS: i64 = 250;
pub const MAX_BUBBLE_CLUSTER_MS: i64 = 2_000;
pub const MAX_LIQUIDITY_CORRELATION_MS: i64 = 10_000;

/// Renderer-only price grouping layered over the exact capture buckets.
///
/// Changing this setting never asks [`LiquidityHistory`](crate::history::LiquidityHistory)
/// to reinterpret or reset retained history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayGrouping {
    /// Render each captured base bucket independently.
    Native,
    /// Combine this many adjacent base buckets.
    Multiple(u32),
    /// Choose an integer base-bucket multiple near the requested row count.
    Adaptive {
        /// Approximate number of rows across the visible price window.
        target_rows: u32,
    },
}

impl Default for DisplayGrouping {
    fn default() -> Self {
        Self::Adaptive {
            target_rows: DEFAULT_ADAPTIVE_ROWS,
        }
    }
}

impl DisplayGrouping {
    /// The multiples the settings picker offers by name.
    pub const MULTIPLES: [u32; 5] = [2, 5, 10, 25, 50];

    /// What the settings picker offers, in its order and words.
    pub fn choices() -> impl Iterator<Item = (Self, String)> {
        let auto = Self::Adaptive { target_rows: 160 };
        let multiples = Self::MULTIPLES.map(|multiple| {
            let grouping = Self::Multiple(multiple);
            (grouping, grouping.label())
        });
        [
            (auto, "Auto \u{b7} follows zoom".to_owned()),
            (Self::Native, Self::Native.label()),
        ]
        .into_iter()
        .chain(multiples)
        .chain([(Self::Multiple(3), "Custom\u{2026}".to_owned())])
    }

    /// The words the settings picker names this grouping by.
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::Native => "Native \u{b7} 1\u{d7}".to_owned(),
            Self::Multiple(multiple) => format!("Range \u{b7} {multiple}\u{d7}"),
            Self::Adaptive { target_rows } => format!("Auto \u{b7} {target_rows} rows"),
        }
    }

    pub fn sanitized(self) -> Self {
        match self {
            Self::Native => Self::Native,
            Self::Multiple(multiple) => {
                Self::Multiple(multiple.clamp(1, MAX_DISPLAY_GROUP_MULTIPLE))
            }
            Self::Adaptive { target_rows: 0 } => Self::default(),
            Self::Adaptive { target_rows } => Self::Adaptive {
                target_rows: target_rows.clamp(MIN_ADAPTIVE_ROWS, MAX_ADAPTIVE_ROWS),
            },
        }
    }
}

/// How displayed liquidity is normalized before applying the colour ramp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IntensityMode {
    /// Rank each level in the book's own distribution of resting sizes
    /// ([`HeatScale`](crate::history::HeatScale)) as it stood when the
    /// band began; before any book was measured a band reads the presence
    /// band, never a reference taken from what is drawn.
    BookScale,
    /// Use an explicit quantity as full intensity.
    Fixed(Decimal),
}

impl IntensityMode {
    fn sanitized(self) -> Self {
        match self {
            Self::Fixed(maximum) if maximum > Decimal::ZERO => Self::Fixed(maximum),
            Self::Fixed(_) | Self::BookScale => Self::BookScale,
        }
    }
}

/// How the quantity that maps to a full-size bubble is chosen.
///
/// The automatic modes measure the whole recorded tape, never the visible
/// window, so zoom never rescales a print. `VisibleP99` keeps one outlier from
/// shrinking every print to a dot; `VisibleMax` keeps strict ordering; `Fixed`
/// means the same size across sessions. The `Visible*` names are wire format.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BubbleSizeReference {
    /// 99th percentile of the recorded clustered prints.
    #[default]
    VisibleP99,
    /// The largest recorded clustered print.
    VisibleMax,
    /// An explicit quantity, [`CaptureConfig::fixed_size_reference`].
    Fixed,
}

/// The settings the liquidity history reads: bucket width, retention and its
/// caps, clustering and correlation windows, and how sizes are scaled.
#[derive(Debug, Clone, PartialEq)]
pub struct CaptureConfig {
    /// Exact price width of one capture bucket: the RLE base resolution.
    pub price_grouping: Decimal,
    /// Maximum age retained in memory, measured in exchange milliseconds.
    pub retention_ms: i64,
    /// Window within which prints cluster into one bubble.
    pub bubble_cluster_ms: i64,
    /// Distance accepted when correlating a depth reduction and aggression.
    pub liquidity_correlation_ms: i64,
    /// Maximum number of closed RLE runs retained. Active levels are separate.
    pub max_history_runs: usize,
    /// Approximate byte budget for the whole retained history, split
    /// ([`Self::history_byte_split`]): a third for the exact level log's
    /// closed records, the rest for closed display runs, aggressions and the
    /// session scales. Each book has its own: open tabs add up to at most
    /// this many bytes each, and none shortens another's history.
    pub max_history_bytes: usize,
    /// Maximum number of aggressive executions retained.
    pub max_aggressions: usize,
    pub intensity_mode: IntensityMode,
    /// Colour-curve exponent of a pinned maximum.
    pub gamma: f32,
    /// How this asset's book reads as heat: its band cuts and ramp.
    pub heat_profile: HeatProfile,
    pub size_reference: BubbleSizeReference,
    /// Full-size quantity when [`Self::size_reference`] is
    /// [`BubbleSizeReference::Fixed`]; zero when none is pinned.
    pub fixed_size_reference: Decimal,
}

/// The capture defaults. The view's config takes each field from these but
/// the bubble size reference, which its bubble style owns.
impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            price_grouping: Decimal::new(1, 2),
            retention_ms: DEFAULT_RETENTION_MS,
            bubble_cluster_ms: DEFAULT_BUBBLE_CLUSTER_MS,
            liquidity_correlation_ms: DEFAULT_LIQUIDITY_CORRELATION_MS,
            // A whole WIN session at 97 runs a second, and over two hours of the
            // busiest crypto book measured, at 372. An exact record costs no
            // count, only bytes.
            max_history_runs: 3_500_000,
            // A WIN day is several hundred thousand aggressions after deal coalescing.
            max_history_bytes: 160 * 1024 * 1024,
            max_aggressions: 1_000_000,
            intensity_mode: IntensityMode::BookScale,
            // Above one so quiet liquidity sinks into the dark canvas and only
            // real walls glow; below one paints a dense book edge-to-edge.
            gamma: 1.8,
            heat_profile: HeatProfile::default(),
            size_reference: BubbleSizeReference::default(),
            fixed_size_reference: Decimal::ZERO,
        }
    }
}

/// The exact level log's share of [`CaptureConfig::max_history_bytes`], as a
/// divisor: over two hours of the busiest crypto book measured.
const EXACT_LOG_BYTE_DIVISOR: usize = 3;

impl CaptureConfig {
    /// [`Self::max_history_bytes`] split as `(display, exact)`: the budget of
    /// closed display runs, aggressions and the session scales, and that of
    /// the exact level log's closed records. The two sum to the cap, so the
    /// history holds no more than it, whichever side fills first, unless the
    /// session scales alone, which retention does not bound, exceed the
    /// display share: the display side then evicts every closed run and
    /// aggression and stays over its share by the scales' excess.
    #[must_use]
    pub fn history_byte_split(&self) -> (usize, usize) {
        let exact = self.max_history_bytes / EXACT_LOG_BYTE_DIVISOR;
        (self.max_history_bytes - exact, exact)
    }

    /// Each capture field clamped to what the history accepts. The one owner
    /// of these rules: the view's config sanitizes its capture fields here.
    #[must_use]
    pub fn sanitized(mut self) -> Self {
        self.retention_ms = self.retention_ms.clamp(MIN_RETENTION_MS, MAX_RETENTION_MS);
        if self.price_grouping <= Decimal::ZERO {
            self.price_grouping = Decimal::new(1, 2);
        }
        if !self.gamma.is_finite() || self.gamma <= 0.0 {
            self.gamma = 1.0;
        }
        self.gamma = self.gamma.clamp(0.1, 5.0);
        self.bubble_cluster_ms = self.bubble_cluster_ms.clamp(0, MAX_BUBBLE_CLUSTER_MS);
        self.liquidity_correlation_ms = self
            .liquidity_correlation_ms
            .clamp(0, MAX_LIQUIDITY_CORRELATION_MS);
        self.max_history_runs = self.max_history_runs.clamp(1, 10_000_000);
        self.max_history_bytes = self.max_history_bytes.clamp(1_024, 2 * 1024 * 1024 * 1024);
        self.max_aggressions = self.max_aggressions.clamp(1, 5_000_000);
        self.intensity_mode = self.intensity_mode.sanitized();
        self
    }
}

/// A settings value the liquidity history can be built from.
pub trait CaptureSettings: Clone + PartialEq {
    /// The value with every field clamped to what it accepts.
    #[must_use]
    fn sanitized(self) -> Self;
    /// The capture half the history reads.
    fn capture(&self) -> CaptureConfig;
    /// Record a new capture bucket width: the history rebuilt its buckets,
    /// so whoever reads the settings back sees the width in force.
    fn set_price_grouping(&mut self, grouping: Decimal);
}

impl CaptureSettings for CaptureConfig {
    fn sanitized(self) -> Self {
        CaptureConfig::sanitized(self)
    }

    fn capture(&self) -> CaptureConfig {
        self.clone()
    }

    fn set_price_grouping(&mut self, grouping: Decimal) {
        self.price_grouping = grouping;
    }
}
