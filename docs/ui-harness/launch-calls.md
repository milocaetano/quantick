# Calls at launch — `QUANTICK_CALLS`

A state a registered call reaches needs no launch hook of its own.
`QUANTICK_CALLS` holds a JSON list of calls, and a build with
`scenario-harness` runs them in order, once, as an agent:

```json
[{"id": "layout.pane.collapse"},
 {"id": "layers.visibility.set",
  "input": {"tab_id": {tab_id}, "pane_id": {pane_id}, "layer_id": "heatmap", "visible": true}}]
```

- `id` is the capability; `input` is its input, `{}` when absent; `version` is
  `1` when absent.
- `{tab_id}` and `{pane_id}`, unquoted, are the active tab and its flow pane.
- **When.** Before the first frame: after the saved layout, the layout and
  canvas hooks and the replay hooks, and before `QUANTICK_PANE_MENU`,
  `QUANTICK_WORKSPACE_EXPORT` and `QUANTICK_WORKSPACE_IMPORT`. No frame has
  painted and no data has arrived, so a call that needs either is refused.
- **Failures are logged.** A list that cannot be read runs nothing and logs
  `LAUNCH_CALLS_UNREADABLE`. A refused call logs `CONTROL_HOOK_ACTION_FAILED`
  with its id and reason, and the next one still runs.

## Retired hooks

Setting one of these logs `UNKNOWN_HOOK` and turns saving off for the session.
Run the call instead; each example is a whole `QUANTICK_CALLS` value, and a test
runs every one. To combine rows, put their calls in one list.

| Retired | Call | Example |
| --- | --- | --- |
| `QUANTICK_BOOK_AUTOSTART=1` | `layers.visibility.set`, `heatmap` | `[{"id":"layers.visibility.set","input":{"tab_id":{tab_id},"pane_id":{pane_id},"layer_id":"heatmap","visible":true}}]` |
| `QUANTICK_LIVE_STRIP_AUTOSTART=1` | `layers.visibility.set`, `live_strip` | `[{"id":"layers.visibility.set","input":{"tab_id":{tab_id},"pane_id":{pane_id},"layer_id":"live_strip","visible":true}}]` |
| `QUANTICK_TAPE=on\|off` | `layers.visibility.set`, `tape_chart` | `[{"id":"layers.visibility.set","input":{"tab_id":{tab_id},"pane_id":{pane_id},"layer_id":"tape_chart","visible":false}}]` |
| `QUANTICK_TAPE_LAYERS=<list>` | `layers.visibility.set`, `tape_heatmap` and `tape_bubbles` | `[{"id":"layers.visibility.set","input":{"tab_id":{tab_id},"pane_id":{pane_id},"layer_id":"tape_heatmap","visible":true}},{"id":"layers.visibility.set","input":{"tab_id":{tab_id},"pane_id":{pane_id},"layer_id":"tape_bubbles","visible":false}}]` |
| `QUANTICK_PRICE_RANGE=low:high` | `chart.price_axis.set` | `[{"id":"chart.price_axis.set","input":{"tab_id":{tab_id},"pane_id":{pane_id},"mode":{"kind":"manual","low":"187400","high":"187600"}}}]` |
| `QUANTICK_PANE_COLLAPSED=1` | `layout.pane.collapse` | `[{"id":"layout.pane.collapse"}]` |
| `QUANTICK_FLOW_PANE_COLLAPSED=1` | `layout.flow.collapse` | `[{"id":"layout.flow.collapse"}]` |
| `QUANTICK_WORKSPACE_SAVE=1` | `desk.save`, last in the list | `[{"id":"desk.save"}]` |
| `QUANTICK_DOCK_TAB=session\|trading\|trades\|strategies` | `dock.tab.open` | `[{"id":"dock.tab.open","input":{"panel":"trades"}}]` |
| `QUANTICK_DOCK_TAB=flow\|l2\|bubbles` | `orderflow.settings.open`, no `section` for `flow` | `[{"id":"orderflow.settings.open","input":{"tab_id":{tab_id},"section":"l2"}}]` |
| the row above with a `QUANTICK_LAYOUT` of three or more charts, or one that stacks the flow pane | the panel is refused until such a layout has painted: drop `QUANTICK_LAYOUT`, open the panel, then `canvas.layout.pick` | `[{"id":"orderflow.settings.open","input":{"tab_id":{tab_id},"section":"l2"}},{"id":"canvas.layout.pick","input":{"preset_id":"stack3+flow"}}]` |
| `QUANTICK_WINDOW=<id>[,<id>]` | `window.open`, one call an id | `[{"id":"window.open","input":{"id":"keyboard_shortcuts"}}]` |
| `QUANTICK_DISCIPLINE=window` (`card` stays a hook) | `window.open`, `discipline` | `[{"id":"window.open","input":{"id":"discipline"}}]` |
| `QUANTICK_REPLAY_BROWSER=1` | `replay.browser.open` | `[{"id":"replay.browser.open"}]` |
| `QUANTICK_MARKET_PALETTE=<query>` | `market.palette.open` | `[{"id":"market.palette.open","input":{"query":"BTC"}}]` |
| `QUANTICK_WIDGETS=<ids>` | `widget.open`, one call an id | `[{"id":"widget.open","input":{"id":"depth"}},{"id":"widget.open","input":{"id":"big_trades"}}]` |
