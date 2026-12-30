# A plugin's panel in the drawer

A folder of scripts may draw one panel. quantick gives it its own button on the
drawer's strip (the fifth plugin on goes behind "..."), paints what it
describes and passes presses back. The plugin decides what is drawn.

The puzzle button, last on the strip, lists the installed plugins and switches a
folder of scripts on or off (`plugin.switch`). A screen cannot send that call.

```toml
# plugin.toml
schema = 1
id = "range"                  # lowercase letters, digits and dashes
name = "Range"
short_name = "Range"
chip = "R"
version = "0.1.0"
description = "Opening range helpers."
capabilities = ["scripts"]
screen = ["kit.js", "screen.js"]  # joined in this order, run as one script
icon = "lock"  # lock, bell, chart, clock, shield, star, target or note; else `chip`
```

Every other `.js` file of the folder is a script of the library, named
`range/<file>`.

```js
screen({
  reads: ["trade.lock.script.answers"],
  drawer(view) {                      // {width, unit, memo, data}
    return { height: 40, shapes: [["text", 0, 0, view.width, "Hello", "text"]] };
  },
  press(id, value, view) {            // a press, or a new value
    return { memo: {}, do: { call: "trade.lock.script.stop", input: { row: id } } };
  },
});
```

`data` holds each answer under its call's name, or `{error}`. A read is a call
that changes nothing and names no account or server; it gets no input. quantick
reads at most once a second and after a press, and calls `drawer` when what it
would be told has changed. `unit` is the height of a line of text.

## Shapes

```
["box", x, y, w, h, colour]
["line", x1, y1, x2, y2, colour, dashed]
["text", x, y, w, text, colour]        cut with "..." past w
["press", x, y, w, h, id, label]
["input", x, y, w, h, id, value, label]
["choice", x, y, w, h, id, value, options, label]
```

Colours are `text`, `dim`, `panel`, `accent`, `bad` or `#rrggbb`. A press's
label is what a keyboard or a reader hears; a field's and a list's is their
hover text. Give each area its own id. Another shape is left out and named above
the panel. Only the first 2000 shapes and the first 8 reads are taken.

## What a press may ask

`do` is one `{call, input}` or a list, each sent after the one before it was
taken:

- `trade.lock.script.watch`, `.count`, `.inputs.set`, `.stop`;
- `indicator.library.edit` with `open` or `copy`. An id opening `strategy:`
  names the strategy folder, where the locks are: `strategy:my_lock.js`, or
  `strategy:<plugin id>/<file>` for a template, which `copy` turns into the
  user's own `new_id` there. Without it the id is the indicator folder's.

Only for scripts of this folder and the user's own, never another plugin's. A
change that loosens a day already traded waits, as it does from anywhere else,
and so does ending a row that counts (switched off or removed). A fault or an
endless loop stops this panel alone, until its files change.

## Writing the locks behind it

- `strategy.script.list` names under `library.locks` the scripts whose text has
  a line opening with `lock(`.
- Saving a lock changes no row: `trade.lock.script.watch` takes the new text.
  With `asset: "*"` it puts a row of one asset back on every asset.

- A lock is not asked about an order that only closes or reduces. An order
  larger than the position is asked with its whole quantity: trim it to what
  closes, as `ask.position` says.
- For `position_stop`, `ask.side` and `ask.quantity` are the position's (a
  ladder's own stop: that stop's quantity); for `order_stop`, the resting
  order's.
- A lock cannot start a pause by itself: only a `question` answered yes can.
  Else work it out from `ask.day.closes` and `ask.clock`.
- A close's `time` is `HH:MM` of today, so a pause counted from it may end up
  to 59 seconds early.
- `losingStreak` counts positions, not parts; one that breaks even ends it.
- A standing question is asked for the chart in view, so a row of another asset
  may show no meter.
- Inputs declared below `lock()` are safe: the function runs only when asked,
  after the whole file has.
