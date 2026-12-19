# quantick-orderflow

The order-flow engine behind the chart's heatmap, bubbles and live lane, with
nothing of the chart in it:

- `history` — the authoritative `LiquidityHistory`: honest coverage of the L2
  book over time, resting-liquidity runs, aggressions, tape age.
- `grouping` — price grouping of displayed liquidity into visual runs.
- `timeline` — bars and the live edge laid out as a `BarTimeline`.
- `projection` — the settled half of the chart projected once and cached, and
  the live half rebuilt on every print (`project_settled`, `project_live`).
- `interaction` — liquidity events and aggression clusters correlated with the
  book.
- `scale` — the session price scale.
- `config` — `HeatmapConfig` and the bubble, lane and theme knobs the chart
  persists.
- `engine` — `BookEngine`: the thread-free state machine that owns the history,
  the synchronization status, the diagnostic counters and the projection cache,
  driven synchronously by whoever holds it.

It depends on `quantick-engine` (bars, trades) and `quantick-orderbook` (depth
events) and on nothing above them. No egui, no channels, no network, no wall
clock: the projection cache is *told* the time by its caller through
`BookEngine::project_at`, so a test drives it with any instant it likes. The
two `Instant::now()` reads that remain are stopwatches measuring how long the
settled and live halves took; their numbers reach the diagnostic counters and
never an output.

The desktop chart is the first consumer: `book_worker` owns one `BookEngine`
on a thread the app starts through `quantick_backpressure::worker`, and `orderflow_view` and `pane/flow_drawing`
draw the published projections. `backtest` may consume it next — that is why
it is a crate rather than a module — and nothing here would change for it to.

## Diagnosing a slow order-flow pane

Read `health.summary` (MCP `quantick_get_snapshot`) and the event journal;
no code reading is needed to name the stage or the cause. Each order-flow
pane in `tabs[].panes[]` carries a `flow_diagnosis` block:

- **Which stage costs the time.** `frame_stages` lists the pane's frame
  stages (`frame_stages.rs`) in frame order, with `average_ms` and
  `worst_ms` over the last 120 frames and the scene `primitives` the newest
  frame drew: `flow_executions`, `request`, `pending_tape` (primitives are
  pending prints), `bubble_placement`, `heat_cells`, `coverage`,
  `bbo_lines`, `lane_marks`, `liquidity_events`, `bubbles`, `footprint` and
  `paint`. Tessellation runs once for the whole window and is in
  `frame.cpu_*` only. The worker's own cost is the pane's
  `orderflow.projection_ms` (settled half) and `live_projection_ms`.
- **Why the projection rebuilt.** Rebuilds are counted by cause code
  (`rebuild_cause.rs`): `settled_rebuild_causes` (for example
  `invalidated.config.live_lane`, `layout.price_rows`, `new_data`),
  `recent_settled_rebuild_causes`, `live_rebuild_causes` (for example
  `request.price_range`, `tape_window`) and `pan_refusals` (for example
  `tape_held`). Every settled rebuild writes a `HEATMAP_SETTLED_REBUILT`
  journal line with its `cause`, and every `HEATMAP_CONFIG_CHANGED` line
  names its `changed_field`.
- **Whether closed bars were swept again.** A settled rebuild sweeps only
  what no heat block holds (`projection/heat_blocks.rs`): the open bar, a
  bar the window clips, a bar not yet sealed. Its `HEATMAP_SETTLED_REBUILT`
  line counts `closed_bars_swept` and `blocks_built`; a `new_data` rebuild
  on a live book should show 0 and 0. Many closed bars swept on every
  rebuild means the blocks were dropped: a new epoch (grouping, price rows,
  tape on or off) or a book invalidation.
