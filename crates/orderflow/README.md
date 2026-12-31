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

**Nothing drawn is ever cleared.** What a pane shows stays, moved with the
view, until its replacement is there; heat and bubbles then crossfade,
reductions and gaps change at once. `kept_screen::KeptScreen` owns that for
the candles' side and is the only way any of it goes (`Cleared`, two reasons);
the painters take it by reference, so a pane cannot paint without one. The
tape still keeps its own (`PlacedPastHeat`, `MovingTape`).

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

Beside a tape a bar draws one band a price row and side, and no share of the
cap applies: a closed bar keeps every row it drew while it formed, so a close
empties none. When a window holds too many bars for that, neighbouring rows
merge, the largest level shown, by a power of two read off the bars shown and
the held price span, never the book nor a pan, alike in forming and closed bars
(`heat_blocks/coarse_rows.rs`). The painter skips
the bars and rows outside its clip.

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
| `ViewAsk.held` (`engine/past_tape.rs`) | the tape held at a past instant | its own end, window and price rows (`PastTape::reused_at`), and a frozen tape the history's epoch |
| `BubbleChunks` (`projection/tape/seal/bubble_chunks.rs`) | the tape's cells in sealed 30 s chunks, filled by the live tape and read by the held one | its `TapeKey`; per chunk: its coverage, and no late print since; past 150,000 cells the chunk read longest ago goes |
| `TapeDotMemory` (`projection/tape/aggregate/tape_memory/sealed.rs`), the pane's | the tape's bubbles, live and held: a group is made once a zoom level, by chunk; a zoom in time or price, live or held, groups again | steps of pixels a millisecond (half again apart) and a price unit (twice apart, only for a range the trader set), the last nine; past 20,000 cells a level, the chunk farthest from the window goes |
| `LaneFold.tiles` (`projection/lane_heat/chunk_tiles.rs`) | the recorded book in sealed 30 s chunks, read by the exact live lane and by the held tape (`projection/tape/held/past_book.rs`) | per tile: chunk, grouping, swept prices and `CacheEpoch`; past 1,200,000 bands the tile read longest ago goes |
| `LaneFold` (`projection/lane_heat/lane_fold.rs`) | the averaged lane's closed runs and the current book's rows | the history's epoch and the runs it folded |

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
| held tape | `engine/past_tape.rs` → `projection/tape/held/past_tape.rs`, `projection/tape/seal/bubble_chunks.rs` | `HEATMAP_TAPE_FOLD_CHANGED` `tape=held` | `held_tape_fold_ms`, `held_tape_continued`, `held_tape_refold_causes`, `held_fold_pending_pieces` |
| held book | `projection/tape/held/past_book.rs` | | `held_book_read_ms`, `tape_tiles_built` |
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
  only when the outcome or the cause changes, with `tape` (`live` or
  `held`), `outcome` (`continued` or `refolded`) and `cause`.
- **Whether the held tape was folded again.** A tape held in the past is
  folded beside the live half, so its cost is never in
  `live_projection_ms`: `held_tape_fold_ms` is the newest fold's, its book
  included. It reads the 30 s chunks the live tape or an earlier read sealed
  and folds only the others (`projection/tape/seal/bubble_chunks.rs`);
  `held_tape_continued` counts the reads that found some.
  `held_tape_refold_causes` counts those that found none: `moved` (a jump to
  chunks none of which was sealed), and the live tape's codes. A read folds
  at most `HELD_FOLD_PIECES_PER_PASS` chunks a worker pass, nearest the
  tape's right edge first, so neither a first hold, a pan nor a tape setting
  freezes the app. The chunks read so far are drawn meanwhile. A request that draws no held tape drops only the
  fold (`held_tape_dropped`), never the tape drawn, and
  `held_shown_end_unix_ms` names its edge. `held_fold_pending_pieces`
  counts the chunks left, and
  `HEATMAP_TAPE_FOLD_CHANGED` with `outcome` `folding` marks where such a
  fold starts, `folded` where it ends and `dropped` where the hold let it
  go; the passes between write no line.
- **Whether the recorded book was cut again.** The exact live lane and a
  held tape draw the past from the same sealed 30 s chunks
  (`projection/lane_heat/chunk_tiles.rs`). `tape_tiles_built` counts the
  chunks sealed: it climbs by one per 30 s of market time, and when a drag
  or a zoom first reaches a stretch, price rows or grouping. Climbing while
  a held tape is dragged over time already read is a fault. A chunk with
  more bands than its share of the cap is drawn coarser in time, its
  strongest run a column on every row; only a chunk with more rows than its
  share leaves any out, the farthest from the middle first. From 5 min on
  the columns start at 128 or fewer across the tape. They get longer only
  when the newest chunk outgrows its share, and shorter only when the tape's
  time, the grouping, the cap or the price zoom changes. A chunk the book
  has passed keeps each row as first drawn while they fit. A band then
  shows the largest size its row held there. The tape's top edge says so,
  with the longest column; so do `tape_heat_column_ms` and
  `HEATMAP_TAPE_MERGED`. A single cell's reading does not yet.
  `held_book_read_ms` is what the newest held read cost, its new chunks
  included.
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
  what no heat block holds (`projection/heat_blocks.rs`): what arrived in
  the open bar since the last one (`heat_blocks/growing.rs`; a whole read
  counts in `open_bar_reads`, its reason in `open_bar_cause`), a
  bar the window clips, a bar not yet sealed. Its `HEATMAP_SETTLED_REBUILT`
  line counts `closed_bars_swept` and `blocks_built`; a `new_data` rebuild
  on a live book should show 0 and 0. `cells_placed` counts the bands a
  build placed and `tiles_built` the bars coloured again: a drag along the
  candles over bars already shown should show 0 and 0. Many closed bars swept on every
  rebuild means the blocks were dropped: a new epoch (grouping, price rows,
  tape on or off) or a book invalidation. On a native tape a closed bar's
  reductions are kept per bar too, once its book is complete and it is left
  of the seam: `closed_mark_bars` counts the closed bars settled again and
  `mark_blocks_built` the bars kept; volume dots on the candles with no
  reduction to match are kept the same way. Other bubbles on the candles
  chain across bars, so the window is settled and kept whole: a bar that
  closes counts every closed bar on screen in `closed_mark_bars`, a print
  in the open bar none. Two cases settle it whole again: a size scale too
  young to be logged (its first 100 entries), each time a print moves it,
  and a window reaching prints or book that the caps or retention evict, on
  nearly every build. With no heat and no bubble drawn, prints alone
  rebuild nothing. A
  reduction marker is filtered by the book's scale at its own time, and a
  bar at the window's left edge reads the prints before it, so a marker
  does not appear or vanish on a pan or a zoom; only the frame's safety cap
  (`dropped_liquidity_events`) reads the window. Beside a native tape a
  reduction's match with a print stays on the tape: on the candles it is
  drawn as the settled half will draw it (`on_candles`), so it never flashes
  on the bar the tape is leaving.
