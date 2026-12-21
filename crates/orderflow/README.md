# quantick-orderflow

The order-flow engine behind the chart's heatmap, bubbles and live lane, with
nothing of the chart in it. `capture`, `history`, `grouping`, `interaction`,
`flow_read`, `scale`, `heat_profile`, `timeline`, `tape_clock` and
`lane_window` live in [`quantick-orderflow-core`](../orderflow-core/README.md)
and are re-exported here under the same paths. Here:

- `projection` — the settled half of the chart projected once and cached, and
  the live half rebuilt on every print (`project_settled`, `project_live`).
- `config` — `HeatmapConfig` and the bubble, lane and theme knobs the chart
  persists.
- `engine` — `BookEngine`: the thread-free state machine that owns the history,
  the synchronization status, the diagnostic counters and the projection caches,
  driven synchronously by whoever holds it.

Its heat is the L2 book's resting liquidity, built per bar in
`projection/heat_blocks/tiles.rs`; the footprint's volume heat is
`quantick-chart`'s `footprint_projection/heat.rs`.

It depends on `quantick-orderflow-core`, `quantick-engine` (bars, trades) and
`quantick-orderbook` (depth events) and on nothing above them. No egui, no
channels, no network, no wall clock: every projection cache is keyed by
what it was built from, never by a time, and the caller tells the engine how
old the settled half is (`SettledAge`, from the worker's `SettledCadence`):
when new history may reach it, and whether a drag may still be answered with
the last frame. The two
`Instant::now()` reads that remain are stopwatches measuring how long the
settled and live halves took; their numbers reach the diagnostic counters and
never an output.

Drawn heat never changes colour. A band is coloured on the book's heat
scale (the core's `history/heat_scale.rs`) in force when it began: a step function of
book time measured from the book up to then and extended only at its newest
end, so the colour is fixed when the band seals. Nothing drawn beside it
enters: no pan, zoom or cell cap recolours it. Before any book was measured a
band reads the presence band; there is no visible-window reference.

Without a tape, each sealed bar's heat is drawn from a tile
(`projection/heat_tiles.rs`, built in `heat_blocks/tiles.rs`): its bands
coloured once, with `x` in the bar's own time, and moved into the bar's slot
by the painter (`HeatmapProjection::heat_cells`). A drag along the bars shares
every tile and places no band. A run crossing bars is one band a bar, each
the colour the whole run had (they share size, peak and start). The cell cap
is per tile: each bar keeps at most its share of the window's cap
(`max_visible_cells` over the most slots a window of the view's zoom spans,
the request's `zoom_slots`, rounded up to a power of two, so neither a pan,
whatever window it asks for, nor a bar closing at the edge recaps anything),
strongest first, so a drag keeps the same bands in every bar and the window
never draws more than its cap. A
bar busier than its share loses its weakest bands even when quieter bars
left room; the cap ranked the window as a whole before. A closed slice's last
bar, drawn to its last print, keeps the bands its tile kept over the whole
bar, cut at the slot's end. A hover over one bar's piece of a long band
reports that bar's slots.

The engine's caches, and what each one is keyed on. A cache that must not
outlive a reset keys on the history's epoch (the core's
`LiquidityHistory::epoch`: a snapshot, a gap or a regroup advances it, and a
symbol's new history starts past the old one's), and where it reads
settings, on a `CacheEpoch` (`cache_epoch.rs`): that epoch and a fixed hash
of the settings it reads, so neither a reset nor a setting is listed by
hand. Retention and the caps cut history on nearly every update, so a cache
that reads a cut keeps its own finer key for it. `engine_shadow_tests.rs`
checks every cached frame against a fresh engine over a seeded script.

| Cache | Holds | Keyed on |
| --- | --- | --- |
| `SettledCache.half` (`engine/project.rs`) | the settled half last built | layout, dot rungs, seam, bar timeline and history versions; new history waits for `SettledAge::Due` |
| `SettledCache.blocks` (`projection/heat_blocks.rs`) | each sealed bar's heat, its tile (`heat_blocks/tiles.rs`), and on a native tape its reductions (`heat_blocks/marks.rs`) | bar open, under epochs compared by value: the history's epoch, grouping, rows, tape form and whether reductions are wanted; the marks' and a tile's also the `CacheEpoch` of every closed-bar setting (a rare setting change rebuilds them); a tile its cap share and the history's restart cutoff |
| `LiveKey` + last frame (`engine/project.rs`) | the last frame | the request, the history version, the settings but painter-only ones, whether a tape is held; a drag builds every frame it asks for (about 3-5 ms on the full-depth book, the sealed bars' tiles shared, beside a tape too; a bar seen only at the slice's right edge is swept each frame) |
| `TapeSeal` (`projection/tape/seal/tape_seal.rs`) | the native tape's sealed cells, for the next pass and the painter | its `TapeKey`: the history's epoch, the settings the fold reads, window and native bucket |
| `ViewAsk.held` (`engine/past_tape.rs`) | the tape held at a past instant; what its cells were folded from (`projection/tape/held/past_fold.rs`), so the next fold copies the windows no print since reached; where its book sweep stopped and the coloured bands of the runs that ended before then (`projection/tape/held/past_book.rs`) | the tape: its own end, window and price rows (`PastTape::reused_at`), and a frozen tape the history's epoch; the fold: its `TapeKey`, prints recorded, coverage and mark placement; the book: its blocks, lead, price rows, grouping, its `CacheEpoch`, the sweep's start, and no prune reaching the runs it read |
| `LaneFold` (`projection/lane_heat/lane_fold.rs`) | the averaged lane's closed runs, the exact lane's runs (`lane_heat/run_cache.rs`) and the current book's rows | the history's epoch and the runs it folded |

The desktop chart is the first consumer: `book_worker` owns one `BookEngine`
on a thread the app starts through `quantick_backpressure::worker`, and `orderflow_view` and `pane/flow_drawing`
draw the published projections. `backtest` may consume it next — that is why
it is a crate rather than a module — and nothing here would change for it to.

## Diagnosing a slow order-flow pane

Which file owns each half, and what it writes:

| Half | Owner | Journal line | `flow_diagnosis` fields |
| --- | --- | --- | --- |
| settled | `engine/project.rs` → `projection.rs` `project_settled`, `projection/heat_blocks.rs` | `HEATMAP_SETTLED_REBUILT` | `settled_rebuild_causes`, `recent_settled_rebuild_causes` |
| live | `engine/project.rs` → `projection.rs` `project_live`, `projection/lane_heat.rs` | — | `live_rebuild_causes` |
| live native tape | `projection/tape/seal/tape_reuse.rs`, `projection/tape/seal/tape_seal.rs` | `HEATMAP_TAPE_FOLD_CHANGED` `tape=live` | `tape_continued`, `tape_refold_causes` |
| held tape | `engine/past_tape.rs` → `projection/tape/held/past_tape.rs`, `projection/tape/held/past_fold.rs` | `HEATMAP_TAPE_FOLD_CHANGED` `tape=held` | `held_tape_fold_ms`, `held_tape_continued`, `held_tape_refold_causes`, `held_fold_pending_pieces` |
| held book | `projection/tape/held/past_book.rs` | `HEATMAP_TAPE_FOLD_CHANGED` `tape=held_book` | `held_book_read_ms`, `held_book_continued`, `held_book_reread_causes` |
| frame stages | `frame_stages.rs` | — | `frame_stages` |
| settings | `engine/settings.rs` | `HEATMAP_CONFIG_CHANGED` | — |

`FlowRead` (the core's `flow_read.rs`) reads the history, never a projection, and
writes neither. The display floor every fold applies is
`DisplayFloor` (`config/bubbles.rs`).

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
  `live_projection_ms` grows with the tape's window, not with the delta:
  every delta places the x of the lane's book bands again (up to
  `max_visible_cells`; a held band keeps its rows and colour until the
  price window, scale or settings move), shares the tape's
  sealed native cells with the last publication instead of copying them
  (`projection/tape/aggregate/native_cells.rs`: each cell is cloned once, when it is
  sealed), matches and places the window's reductions again,
  and joins the settled half's bands into a new list;
  `full_depth_projection_cost` measures it per window, past retention
  too.
- **Why the projection rebuilt.** Rebuilds are counted by cause code
  (`rebuild_cause.rs`): `settled_rebuild_causes` (for example
  `invalidated.config.live_lane`, `layout.price_rows`, `new_data`),
  `recent_settled_rebuild_causes`, `live_rebuild_causes` (for example
  `request.dot_zoom`, `tape_window`). Moving the price axis inside the held price rows rebuilds no
  live half: the painter's price shift moves it, and only its dots' sizing
  follows the axis. A held tape's book is read on the same rows, placed once
  per read and moved by the painter (`HeldHeat`): a drag of its end or of the
  axis inside the rows reads and places no band; only its marks are folded
  on the axis again. Moving a held tape's end rebuilds no live half: `tape_end`
  counts only a hold or a release, and the held tape is folded again only
  when its blocks, the request or the settings change, or new history
  arrives while it is near the live edge. Every settled rebuild writes a
  `HEATMAP_SETTLED_REBUILT` journal line with its `cause`, and every
  `HEATMAP_CONFIG_CHANGED` line names its `changed_field`.
- **Whether the tape was folded again.** A live pass copies the native
  tape's sealed cells and folds only the prints after the seal
  (`projection/tape/seal/tape_reuse.rs`); otherwise it folds the whole tape again,
  which costs what the window holds. `tape_continued` counts the passes that
  continued and `tape_refold_causes` the ones that did not, by cause:
  `unsealed` (nothing sealed yet), `fold_settings`, `window`, `bucket`,
  `level` (the tape is not at one tick), `coverage` (a snapshot, a gap, or
  retention or a cap cutting inside what the tape shows, or with depth
  evidence on the book's runs inside the live half; a cut before it
  continues), `lane_start` (the tape now begins earlier, as on a zoom out),
  `history_cut`, `late_print` and `evidence`. A healthy live tape shows one `unsealed` and every other pass
  continued; a count that climbs with every frame names what keeps the tape
  from continuing. A `HEATMAP_TAPE_FOLD_CHANGED` journal line is written
  only when the outcome or the cause changes, with `tape` (`live`, `held`
  or `held_book`), `outcome` (`continued` or `refolded`) and `cause`.
- **Whether the held tape was folded again.** A tape held in the past is
  folded beside the live half, so its cost is never in
  `live_projection_ms`: `held_tape_fold_ms` is the newest fold's, its book
  included. A fold copies the cells of the windows its last fold covered and
  no print since reached, and folds only new prints and a block a pan
  exposed (`projection/tape/held/past_fold.rs`); `held_tape_continued` counts those.
  `held_tape_refold_causes` counts the folds of every block: `unsealed`
  (the first since the hold), `moved` (a jump to blocks the last fold shares
  none of), and the live tape's codes. A fold goes a few pieces of market
  time a worker pass (`FoldStep`, `projection/tape/held/past_tape.rs`;
  `HELD_FOLD_PIECES_PER_PASS` and `HELD_BOOK_PIECES_PER_FOLD_PIECE` in
  `projection/constants.rs`), each pass going on from the last, so neither a
  first hold, a pan to other blocks nor a tape setting freezes the app.
  Pieces start at the tape's right edge, or where a copy within one pass
  of it ends: a pan that leaves the blocks copies what the last whole tape
  shares, and market time past the newest book or print costs no piece. A
  move of the rows the book is read on, over the same blocks, reads it at
  once: the painter moves a book onto the axis, never onto other rows.
  Until whole, the last whole tape stays drawn while it reaches the edge;
  otherwise the marks so far are drawn beside the book nearest the edge,
  read at once, so one pass draws the edge. A stretch neither reaches reads
  as book still loading. A request that draws no held tape drops only the
  fold (`held_tape_dropped`), never the tape drawn, and
  `held_shown_end_unix_ms` names its edge. `held_fold_pending_pieces`
  counts the pieces left, and
  `HEATMAP_TAPE_FOLD_CHANGED` with `outcome` `folding` marks where such a
  fold starts, `folded` where it ends and `dropped` where the hold let it
  go; the passes between write no line.
- **Whether the held book was read again.** A held tape near now reads its
  book again as the book arrives. A read goes on from where the last one
  stopped, sweeping only the runs that changed since and copying the bands
  of runs that ended before then (`projection/tape/held/past_book.rs`);
  `held_book_continued` counts those, and `held_book_read_ms` is the newest
  read's cost. `held_book_reread_causes` counts the reads of the whole book:
  `unsealed` (the first since the hold), `moved`, `fold_settings`,
  `coverage` (a snapshot or a gap), `history_cut` and `unscaled`. Retention
  or a run or byte cap pruning a long session keeps the read going on while
  the cutoff stays at or before the held window; `history_cut` climbing with
  every read means the window starts past retention or the cap cuts inside
  it.
- **How busy the worker is.** `worker_duty` is the book worker's newest
  closed one-second window (absent before one closes; an idle worker keeps
  its last): `window_ms`, its busy time per second of window by stage
  (`settled_busy_ms_per_s`, `live_busy_ms_per_s`, `held_tape_busy_ms_per_s`,
  `held_book_busy_ms_per_s`; 1000 on one stage is a worker that never
  rests) and its depth traffic (`depth_updates_received_per_s`, and
  `depth_updates_projected_per_s`, the updates a published frame covered).
  Read it on a live feed to size the synthetic bench's deltas per second.
  It only measures: nothing coalesces or throttles because of it.
- **Whether closed bars were swept again.** A settled rebuild sweeps only
  what no heat block holds (`projection/heat_blocks.rs`): the open bar, a
  bar the window clips, a bar not yet sealed. Its `HEATMAP_SETTLED_REBUILT`
  line counts `closed_bars_swept` and `blocks_built`; a `new_data` rebuild
  on a live book should show 0 and 0. `cells_placed` counts the bands a
  build placed and `tiles_built` the bars coloured again: a drag along the
  candles over bars already shown should show 0 and 0. Many closed bars swept on every
  rebuild means the blocks were dropped: a new epoch (grouping, price rows,
  tape on or off) or a book invalidation. On a native tape a closed bar's
  reductions are kept per bar too, once its book is complete and it is left
  of the seam: `closed_mark_bars` counts the closed bars settled again and
  `mark_blocks_built` the bars kept. With bubbles on the candles the whole
  window is settled on every build (clusters chain across bars, so no bar
  is kept), and `closed_mark_bars` counts every closed bar on screen. A
  reduction marker is filtered by the book's scale at its own time, and a
  bar at the window's left edge reads the prints before it, so a marker
  does not appear or vanish on a pan or a zoom; only the frame's safety cap
  (`dropped_liquidity_events`) reads the window.
