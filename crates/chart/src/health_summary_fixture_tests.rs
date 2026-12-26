//! A quiet [`HealthReading`] for tests, shared by the unit tests and the
//! log-field test binary so neither copies the other's setup.
//!
//! The including module brings `ChartState`, `ChartStyle`, `HealthReading`
//! and `WindowGeometry` into scope.

use quantick_backpressure::envelope::watch::EnvelopeReading;
use quantick_chart_interaction::frame_stats::FrameStats;
use quantick_engine::bar_registry::definitions::TICK;
use quantick_orderflow::engine::BookEngine;
use quantick_workspace::canvas_layout::CanvasLayout;

use super::{ChartState, ChartStyle, HealthReading, WindowGeometry};

pub const SLOW_FRAME_MS: f32 = 20.0;
pub const HIGH_LAG_MS: i64 = 5_000;

/// What a reading borrows.
pub struct Owned {
    pub frames: FrameStats,
    pub cpu_frames: FrameStats,
    pub flow: ChartState,
    pub style: ChartStyle,
}

impl Owned {
    /// A window whose frames all took `frame_ms`.
    pub fn framed_at(frame_ms: f32) -> Self {
        let mut frames = FrameStats::new(120);
        frames.record(frame_ms);
        Self {
            frames,
            cpu_frames: FrameStats::new(120),
            flow: ChartState::new(TICK.of(100)),
            style: ChartStyle::default(),
        }
    }

    /// A quiet reading: no lag, no depth, nothing dropped.
    pub fn reading(&self) -> HealthReading<'_> {
        HealthReading {
            tab_count: 1,
            tab_id: 1,
            frames: &self.frames,
            cpu_frames: &self.cpu_frames,
            feed_arrival_ms: None,
            trades_per_s: 0.0,
            live_trades: 0,
            envelope: EnvelopeReading::default(),
            flow: &self.flow,
            canvas_layout: CanvasLayout::default(),
            geometry: WindowGeometry {
                screen: [1280.0, 720.0],
                client: None,
                scale: 1.0,
                native_scale: None,
                zoom: 1.0,
            },
            time_pane: None,
            time_pane_count: 0,
            drawings: 0,
            shared_drawings: 0,
            book: BookEngine::new("BTCUSDT").health(),
            book_updates_per_s: 0.0,
            book_queue_len: 0,
            book_channel_closed: false,
            style: &self.style,
            style_revision: 0,
            grid_enabled: true,
            time_grid_enabled: true,
            replay: None,
            symbol: "BTCUSDT",
            slow_frame_ms: SLOW_FRAME_MS,
            high_lag_ms: HIGH_LAG_MS,
        }
    }
}
