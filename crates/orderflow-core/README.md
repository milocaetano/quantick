# quantick-orderflow-core

The capture half of the order-flow engine, with nothing of the chart in it:

- `history` — the authoritative `LiquidityHistory`: honest coverage of the L2
  book over time, resting-liquidity runs, aggressions, tape age and the heat
  scale each band is coloured on. Generic over `CaptureSettings`, so a view
  keeps one settings value while the core reads only its `CaptureConfig`.
  Apart from a level appearing, vanishing or leaving the view, a display run
  is cut only when a bucket total moves more than 10% and keeps its opening
  quantity. Beside the runs, an exact level log keeps every total a bucket
  held, one record per change, bounded by the same retention and, on its own,
  the same run cap and a quarter of the one byte cap (about 72 bytes a change). `FlowRead`
  reductions read it, so their `before`/`after` are the exact book; the
  chart's reduction marks still read the display runs.
- `grouping` — price grouping of displayed liquidity into visual runs.
- `interaction` — liquidity events and aggression clusters correlated with the
  book.
- `flow_read` — the versioned read an agent consumes (`FLOW_READ_VERSION`).
- `timeline`, `tape_clock`, `lane_window` — bars and the live edge as a
  `BarTimeline`, the tape's clock and the lane's window of market time.
- `scale`, `heat_profile` — the session scale and the band cuts of a book.

It depends on `quantick-engine` (bars, trades) and `quantick-orderbook` (depth
events) only. No egui, no channels, no network, no wall clock: the caller
tells it the time. `quantick-orderflow` builds the projections, config and
book worker on top and re-exports every module here under its old path.
