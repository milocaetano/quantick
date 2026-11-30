//! Plot output model: what an indicator declares it draws, and the committed
//! values it has drawn.
//!
//! The plot set is fixed when an indicator loads (Pine: `plot*` at top level
//! only), so the column layout is stable. A plot is hidden on a bar with `na`,
//! never by adding or removing plots at runtime.

/// Identifies one declared plot: an index into
/// [`IndicatorDescriptor::plots`](crate::IndicatorDescriptor) and into the
/// columns of the matching [`PlotBuffer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PlotId(usize);

impl PlotId {
    #[must_use]
    pub const fn new(index: usize) -> Self {
        Self(index)
    }

    #[must_use]
    pub const fn index(self) -> usize {
        self.0
    }
}

/// How a plot column is rendered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlotStyle {
    /// Connected polyline (NaN breaks it into segments).
    Line,
    /// Horizontal-then-vertical steps.
    StepLine,
    /// Thin vertical bars from zero.
    Histogram,
    /// Wide vertical bars from zero.
    Columns,
    Circles,
    Cross,
    /// Filled area between the value and zero, plus the outline.
    Area,
}

/// An RGBA color, UI-toolkit-agnostic (this crate never depends on egui).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    /// Alpha (255 = opaque).
    pub a: u8,
}

impl Rgba8 {
    #[must_use]
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    #[must_use]
    pub const fn opaque(r: u8, g: u8, b: u8) -> Self {
        Self::new(r, g, b, 255)
    }

    /// Pack as `0xRRGGBBAA` — the encoding color series columns store.
    #[must_use]
    pub const fn to_u32(self) -> u32 {
        ((self.r as u32) << 24) | ((self.g as u32) << 16) | ((self.b as u32) << 8) | self.a as u32
    }

    /// Unpack from `0xRRGGBBAA`.
    #[must_use]
    pub const fn from_u32(packed: u32) -> Self {
        Self {
            r: (packed >> 24) as u8,
            g: (packed >> 16) as u8,
            b: (packed >> 8) as u8,
            a: packed as u8,
        }
    }
}

/// Resolve a stack of bar paint requests (front of the stack first) into the
/// one colour a candle wears. The last request wins, per bar: insertion order
/// is render order, and a later indicator asking for nothing on a bar lets the
/// one below show through. Host and chart both resolve through here.
pub fn resolve_bar_paint<I>(stack: I) -> Option<Rgba8>
where
    I: IntoIterator<Item = Option<Rgba8>>,
    I::IntoIter: DoubleEndedIterator,
{
    stack.into_iter().rev().find_map(|paint| paint)
}

/// A marker shape for `plotshape`/`plotchar` columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerShape {
    TriangleUp,
    TriangleDown,
    Circle,
    /// `shape.labelup` (a small up-pointing tag)
    LabelUp,
    LabelDown,
    Cross,
}

/// Where a marker anchors vertically.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerLocation {
    /// Just above the bar's high.
    AboveBar,
    /// Just below the bar's low.
    BelowBar,
    /// At the plotted value itself.
    Absolute,
}

/// Marker rendering for a `plotshape`/`plotchar` column: the column's cells
/// are na (draw nothing) or a value (draw the marker; for
/// [`MarkerLocation::Absolute`] the value is the y).
#[derive(Debug, Clone, PartialEq)]
pub struct MarkerSpec {
    pub shape: MarkerShape,
    pub location: MarkerLocation,
    /// Optional text under/over the marker (`plotshape(text=…)`, or the
    /// single character of `plotchar`).
    pub text: Option<String>,
}

/// A fill between two plot columns (`fill(p1, p2, color)`): drawn behind
/// both plots wherever the two cells are non-na.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FillSpec {
    pub a: PlotId,
    pub b: PlotId,
    /// The band color (usually translucent).
    pub color: Rgba8,
}

/// One declared plot: identity, label and rendering hints.
#[derive(Debug, Clone, PartialEq)]
pub struct PlotSpec {
    pub id: PlotId,
    /// Label shown in the UI and used as the golden-fixture column header.
    pub title: String,
    pub style: PlotStyle,
    pub base_color: Rgba8,
    /// Stroke width in points.
    pub width: f32,
    /// Horizontal shift in bars (positive = rightward), Pine's `offset=`.
    pub offset: i32,
    /// `Some`: this column renders as markers (`plotshape`/`plotchar`)
    /// instead of through its [`PlotStyle`].
    pub marker: Option<MarkerSpec>,
}

/// The committed plot values of one indicator: one f64 column per declared
/// plot, one row per closed bar. `NaN` cells are `na` (warmup, conditional
/// plots) and renderers break lines on them.
///
/// It also holds the bar paint channel (Pine's `barcolor()`), which has the
/// same shape as a plot column. Only committed rows live here; the forming
/// bar's values travel in a [`PreviewFrame`] and are never appended.
#[derive(Debug, Clone, Default)]
pub struct PlotBuffer {
    columns: Vec<Vec<f64>>,
    candle_specs: Vec<CandlePlotSpec>,
    candle_columns: Vec<Vec<Option<CandleSample>>>,
    /// Packed `0xRRGGBBAA` paint per bar, `0` = none. Kept only up to the last
    /// painted bar, so an indicator that never paints allocates nothing; reads
    /// past the end answer "no paint". Fully transparent black packs to `0`
    /// and so also reads as "no paint" (neither draws a pixel).
    bar_paint: Vec<u32>,
    /// Not derived from a column: a zero-plot indicator still commits rows.
    rows: usize,
}

impl PlotBuffer {
    /// A buffer with `plot_count` empty columns. Prefer
    /// [`PlotBuffer::for_plots`] when the declared specs are in hand.
    #[must_use]
    pub fn new(plot_count: usize) -> Self {
        Self {
            columns: vec![Vec::new(); plot_count],
            candle_specs: Vec::new(),
            candle_columns: Vec::new(),
            bar_paint: Vec::new(),
            rows: 0,
        }
    }

    /// A buffer sized from the plots an indicator declares.
    ///
    /// # Panics
    ///
    /// Panics if any spec's id differs from its position (the golden writer
    /// takes headers from iteration order and values from `spec.id`).
    #[must_use]
    pub fn for_plots(plots: &[PlotSpec]) -> Self {
        for (index, spec) in plots.iter().enumerate() {
            assert_eq!(
                spec.id,
                PlotId::new(index),
                "plot {:?} declares id {:?} but sits at position {index}",
                spec.title,
                spec.id
            );
        }
        Self::new(plots.len())
    }

    #[must_use]
    pub fn plot_count(&self) -> usize {
        self.columns.len()
    }

    /// Number of committed rows (closed bars evaluated).
    #[must_use]
    pub fn len(&self) -> usize {
        self.rows
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Append one row, one value per plot in [`PlotId`] order.
    ///
    /// # Panics
    ///
    /// Panics if `row.len()` differs from the column count.
    pub fn push_row(&mut self, row: &[f64]) {
        assert_eq!(
            row.len(),
            self.columns.len(),
            "plot row has {} values but {} plots are declared",
            row.len(),
            self.columns.len()
        );
        for (column, &value) in self.columns.iter_mut().zip(row) {
            column.push(value);
        }
        for column in &mut self.candle_columns {
            column.push(None);
        }
        self.rows += 1;
    }

    /// Append one row with the candle paint that bar asks for.
    ///
    /// # Panics
    ///
    /// Same as [`push_row`](PlotBuffer::push_row).
    pub fn push_row_painted(&mut self, row: &[f64], paint: Option<Rgba8>) {
        self.push_row(row);
        if let Some(color) = paint {
            self.bar_paint.resize(self.rows - 1, 0);
            self.bar_paint.push(color.to_u32());
        }
    }

    /// The candle paint one committed bar asked for, if any. Out of range —
    /// past the last painted bar, or past history entirely — is `None`.
    #[must_use]
    pub fn bar_paint(&self, row: usize) -> Option<Rgba8> {
        match self.bar_paint.get(row).copied() {
            None | Some(0) => None,
            Some(packed) => Some(Rgba8::from_u32(packed)),
        }
    }

    /// Whether any bar was painted; lets a renderer skip the channel.
    #[must_use]
    pub fn paints_any(&self) -> bool {
        !self.bar_paint.is_empty()
    }

    /// The full committed column of one plot.
    ///
    /// # Panics
    ///
    /// Panics if `id` is out of range.
    #[must_use]
    pub fn column(&self, id: PlotId) -> &[f64] {
        &self.columns[id.index()]
    }

    /// One committed cell; NaN (`na`) when `row` is out of range.
    #[must_use]
    pub fn value(&self, id: PlotId, row: usize) -> f64 {
        self.columns[id.index()]
            .get(row)
            .copied()
            .unwrap_or(f64::NAN)
    }

    /// Drop all rows, keep the column layout — ready for a full replay.
    pub fn clear(&mut self) {
        for column in &mut self.columns {
            column.clear();
        }
        for column in &mut self.candle_columns {
            column.clear();
        }
        self.bar_paint.clear();
        self.rows = 0;
    }
}

/// The output of one preview run: what the forming bar would plot if it
/// closed now. Never committed; the renderer keeps only the latest frame.
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewFrame {
    /// One value per declared plot, in [`PlotId`] order; NaN = nothing to draw.
    pub values: Vec<f64>,
    /// Headless OHLC samples in candle registry order.
    pub candles: Vec<Option<CandleSample>>,
    /// The forming bar's full transient draw-object set, if the indicator
    /// draws any; replaces the committed set while the bar forms.
    pub objects: Option<crate::objects::ObjectSnapshot>,
    /// The candle paint the forming bar asks for, `None` = none. Transient
    /// like the rest of the frame: never committed, so it may change colour
    /// from one print to the next.
    pub paint: Option<Rgba8>,
}

impl PreviewFrame {
    #[must_use]
    pub fn new(values: Vec<f64>) -> Self {
        Self {
            values,
            candles: Vec::new(),
            objects: None,
            paint: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_row_appends_across_all_columns() {
        let mut buffer = PlotBuffer::new(2);
        buffer.push_row(&[1.0, 10.0]);
        buffer.push_row(&[2.0, 20.0]);
        assert_eq!(buffer.len(), 2);
        assert_eq!(buffer.column(PlotId::new(0)), &[1.0, 2.0]);
        assert_eq!(buffer.column(PlotId::new(1)), &[10.0, 20.0]);
        assert_eq!(buffer.value(PlotId::new(1), 0), 10.0);
        assert!(buffer.value(PlotId::new(1), 5).is_nan());
    }

    #[test]
    #[should_panic(expected = "2 values but 3 plots")]
    fn wrong_row_shape_is_rejected_loudly() {
        let mut buffer = PlotBuffer::new(3);
        buffer.push_row(&[1.0, 2.0]);
    }

    #[test]
    fn zero_plot_indicators_still_count_rows() {
        let mut buffer = PlotBuffer::new(0);
        buffer.push_row(&[]);
        buffer.push_row(&[]);
        assert_eq!(buffer.len(), 2, "rows exist even with no plot columns");
        buffer.clear();
        assert!(buffer.is_empty());
    }

    #[test]
    fn clear_keeps_the_layout() {
        let mut buffer = PlotBuffer::new(1);
        buffer.push_row(&[1.0]);
        buffer.clear();
        assert!(buffer.is_empty());
        assert_eq!(buffer.plot_count(), 1);
    }

    #[test]
    fn an_indicator_that_never_paints_carries_no_paint_channel() {
        let mut buffer = PlotBuffer::new(1);
        buffer.push_row(&[1.0]);
        buffer.push_row(&[2.0]);
        assert!(!buffer.paints_any(), "no bar asked for paint");
        assert_eq!(buffer.bar_paint(0), None);
        assert_eq!(buffer.bar_paint(1), None);
    }

    #[test]
    fn paint_lands_on_its_own_bar_and_the_gaps_read_as_none() {
        let red = Rgba8::opaque(255, 0, 0);
        let mut buffer = PlotBuffer::new(1);
        buffer.push_row_painted(&[1.0], None);
        buffer.push_row_painted(&[2.0], Some(red));
        buffer.push_row_painted(&[3.0], None);
        assert_eq!(buffer.len(), 3);
        assert!(buffer.paints_any());
        assert_eq!(buffer.bar_paint(0), None, "before the first painted bar");
        assert_eq!(buffer.bar_paint(1), Some(red));
        assert_eq!(buffer.bar_paint(2), None, "after it, unpainted again");
        assert_eq!(buffer.bar_paint(99), None, "past history entirely");
    }

    #[test]
    fn painting_leaves_the_plot_columns_alone() {
        // The channel rides beside the values; it must not shift them.
        let mut buffer = PlotBuffer::new(2);
        buffer.push_row_painted(&[1.0, 10.0], Some(Rgba8::opaque(0, 255, 0)));
        buffer.push_row_painted(&[2.0, 20.0], None);
        assert_eq!(buffer.column(PlotId::new(0)), &[1.0, 2.0]);
        assert_eq!(buffer.column(PlotId::new(1)), &[10.0, 20.0]);
    }

    #[test]
    fn clear_drops_the_paint_channel_too() {
        let mut buffer = PlotBuffer::new(1);
        buffer.push_row_painted(&[1.0], Some(Rgba8::opaque(255, 0, 0)));
        buffer.clear();
        assert!(!buffer.paints_any(), "a replay starts unpainted");
        assert_eq!(buffer.bar_paint(0), None);
    }

    #[test]
    fn fully_transparent_paint_reads_as_no_paint() {
        // Both put zero pixels on screen, so collapsing them loses nothing —
        // and it is what keeps the channel four bytes a bar.
        let mut buffer = PlotBuffer::new(1);
        buffer.push_row_painted(&[1.0], Some(Rgba8::new(0, 0, 0, 0)));
        assert_eq!(buffer.bar_paint(0), None);
    }

    #[test]
    fn a_fresh_preview_frame_asks_for_no_paint() {
        assert_eq!(PreviewFrame::new(vec![1.0]).paint, None);
    }

    #[test]
    fn the_last_request_in_the_stack_wins() {
        let red = Rgba8::opaque(255, 0, 0);
        let blue = Rgba8::opaque(0, 0, 255);
        assert_eq!(resolve_bar_paint([Some(red), Some(blue)]), Some(blue));
        assert_eq!(
            resolve_bar_paint([Some(red), None]),
            Some(red),
            "the top of the stack asking for nothing uncovers the one below"
        );
        assert_eq!(resolve_bar_paint([None, None]), None);
        assert_eq!(resolve_bar_paint(Vec::new()), None, "an empty chart");
    }

    fn spec(index: usize, title: &str) -> PlotSpec {
        PlotSpec {
            id: PlotId::new(index),
            title: title.to_owned(),
            style: PlotStyle::Line,
            base_color: Rgba8::opaque(255, 255, 255),
            width: 1.0,
            offset: 0,
            marker: None,
        }
    }

    #[test]
    fn for_plots_sizes_the_buffer_from_the_declared_specs() {
        let plots = vec![spec(0, "upper"), spec(1, "lower")];
        let buffer = PlotBuffer::for_plots(&plots);
        assert_eq!(buffer.plot_count(), plots.len());
    }

    #[test]
    #[should_panic(expected = "sits at position")]
    fn for_plots_rejects_an_id_that_disagrees_with_its_position() {
        // The golden writer takes headers from iteration order and values from
        // `spec.id`; a disagreement would label a column with another's title.
        let plots = vec![spec(0, "upper"), spec(0, "lower")];
        let _ = PlotBuffer::for_plots(&plots);
    }

    #[test]
    fn rgba8_round_trips_through_u32() {
        let c = Rgba8::new(0x12, 0x34, 0x56, 0x78);
        assert_eq!(c.to_u32(), 0x1234_5678);
        assert_eq!(Rgba8::from_u32(0x1234_5678), c);
        assert_eq!(Rgba8::opaque(1, 2, 3).a, 255);
    }
}

/// One fixed headless candle/bar output, separate from scalar line plots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandlePlotSpec {
    /// Constant title declared by the script.
    pub title: String,
    /// True for OHLC bars, false for candles.
    pub is_bar: bool,
}

/// One complete OHLC sample. Missing any price is represented by `None`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CandleSample {
    pub open: f64,
    /// Maximum of the supplied OHLC components.
    pub high: f64,
    /// Minimum of the supplied OHLC components.
    pub low: f64,
    pub close: f64,
    /// Body/bar color; explicit na remains absent.
    pub color: Option<Rgba8>,
    /// Wick color; absent for plotbar.
    pub wick_color: Option<Rgba8>,
    /// Border color; absent for plotbar.
    pub border_color: Option<Rgba8>,
}

impl PlotBuffer {
    /// Configure headless OHLC columns before any rows have been committed.
    ///
    /// # Panics
    /// Panics if rows already exist.
    #[must_use]
    pub fn with_candle_plots(mut self, specs: Vec<CandlePlotSpec>) -> Self {
        assert!(
            self.is_empty(),
            "configure candle columns before committing"
        );
        self.candle_columns = vec![Vec::new(); specs.len()];
        self.candle_specs = specs;
        self
    }

    /// Headless OHLC declarations in their own declaration order.
    #[must_use]
    pub fn candle_specs(&self) -> &[CandlePlotSpec] {
        &self.candle_specs
    }

    /// A committed headless OHLC column; None for an unknown column.
    #[must_use]
    pub fn candle_column(&self, index: usize) -> Option<&[Option<CandleSample>]> {
        self.candle_columns.get(index).map(Vec::as_slice)
    }

    /// Append scalar and OHLC output atomically after a successful evaluation.
    ///
    /// # Panics
    /// Panics when either row does not match its declared column count.
    pub fn push_row_with_candles(
        &mut self,
        row: &[f64],
        paint: Option<Rgba8>,
        candles: &[Option<CandleSample>],
    ) {
        assert_eq!(
            candles.len(),
            self.candle_columns.len(),
            "candle row must match its declarations"
        );
        self.push_row_painted(row, paint);
        for (column, sample) in self.candle_columns.iter_mut().zip(candles) {
            column[self.rows - 1] = *sample;
        }
    }
}
