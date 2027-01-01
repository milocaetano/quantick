# A plugin's panel in the drawer

A folder of scripts may draw one panel. quantick gives it its own button on the
drawer's strip (the fifth plugin on goes behind "..."), paints what it
describes and passes presses back. The plugin decides what is drawn.

The puzzle button, last on the strip, lists the plugins and the built-in market
providers and switches them on or off (`plugin.switch`). A provider or a program
switched off starts nothing from the next start. A screen cannot send that
call. A plugin that declares settings has a gear there, which opens its form
(`plugin.settings.form`, see [PROTOCOL.md](PROTOCOL.md#settings)).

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
  drawer(view) {                      // {width, unit, asset, memo, data}
    return { height: 40, shapes: [["text", 0, 0, view.width, "Hello", "text"]] };
  },
  press(id, value, view) {            // a press, or a new value
    return { memo: {}, do: { call: "trade.lock.script.stop", input: { row: id } } };
  },
});
```

`marks(view)` is optional; see "Marks at the price axis". `lamp(view)` is
optional; see "A lamp in the top bar".

`data` holds each answer under its call's name, or `{error}`. A read is a call
that changes nothing and names no account or server; it gets no input. quantick
reads at most once a second and after a press, and calls `drawer` when what it
would be told has changed. `unit` is the height of a line of text. `asset` is
the chart in view's, as the locks name it (`WIN*` where a family is
configured), or null.

`drawer`, `marks`, `lamp` and `press` run beside the chart, one at a time per
screen, so a slow one holds up no frame and no other screen. quantick paints
the last answer meanwhile. After 1 s with no answer the panel says so, the
marks go and the lamp says "waiting"; an answer older than 3 s is not shown
at all. A press is told the view of the drawing it was made on and runs once,
when the screen is free; 16 may wait. Its calls are sent by a frame
of the tab it was made on; if that tab shows another market by then, or none
of its frames come within 1 s, they are not sent and the panel says so.
A press's `memo` is kept once all its calls are taken, at once when it has
none; a refused press keeps none.

## Shapes

```
["box", x, y, w, h, colour, radius]     radius 3 when left out
["line", x1, y1, x2, y2, colour, dashed, width, dash, gap]   1, 4, 3
["circle", x, y, r, fill, edge, width]  the edge is optional
["polygon", [[x, y], ...], colour]      convex, 3 to 16 points
["plate", x, y, text, ink, fill, {right, above, mono, edge}]
["text", x, y, w, text, colour]        cut with "..." past w
["press", x, y, w, h, id, label]
["input", x, y, w, h, id, value, label]
["choice", x, y, w, h, id, value, options, label]
```

A `plate` is sized to its text, 11 points high. x is its left edge (`right`:
its right one) and y its middle (`above`: its bottom); `edge` outlines it. An x
is a number. In a mark it may also be `[edge, offset]` with `plot` or `edge`, the
plot's left or right side, or `end`, the price axis's right side.

Colours are `text`, `dim`, `panel`, `accent`, `bad`, `#rrggbb` or `#rrggbbaa`.
`view.dark` says whether the theme is dark. A press's
label is what a keyboard or a reader hears; a field's and a list's is their
hover text. Give each area its own id. Another shape is left out and named above
the panel. Only the first 2000 shapes and the first 8 reads are taken.

## Marks at the price axis

```js
marks(view) {                          // {dark, asset, memo, data}
  return [{ id: "floor", price: 100, on: { shapes: [["box", ["end", -16], -1, 14, 2, "bad", 0]] } }];
}
```

A mark is `{id, price | from_last, on, above, below, hover, closed}`. quantick
places it on every chart of the tab whose market was read, each frame, without
calling the script. `from_last` is added to the last price. In a shape, x 0 is
the price axis's left edge, y 0 the mark's height, and `{price}` in a text is
the price as that market writes it. `above` and `below` are shown pinned to the
edge a mark lies beyond, `hover` under the pointer on the axis. `closed` holds
groups that replace those beside a closed axis. A plate never reaches below the
plot.

A mark with `press: "<id>"` takes a plain click on the plates of its `on`
group, or, where that group has none, on the price axis at its height; the
pointer is a hand there. The screen that drew it gets `press(id, value, view)`,
`view` being the one `marks` was last told and `value` null, one call a click.
A click a mark takes does not centre or open the axis, nor does a double click
it began. With the tape and the trail side by side, some marks may take none. A
pinned mark takes none, nor does any mark while a drawing tool is armed or on a
pane that takes no paper input. Orders come first: with an entry armed, a
modifier held, or an order's, stop's, target's or position's line, label or
control under the pointer, the click is theirs. A drag that begins on a mark is
the chart's.

`marks` runs with the drawer closed too, at most once a second, and at once when
the tab, the market, the position or the number of resting orders changes.
Anything else may be up to a second late. A plugin switched off draws none; the
others draw theirs whichever panel is open, or none. The first 32 marks of a
plugin and 64 shapes of a group are read, 200 bytes of a text, and the first 8
folders that have marks or a lamp.

## A lamp in the top bar

`lamp(view)` answers null, for no lamp, or `{word, figures, tone, hover}`;
`tone` is `calm`, `near`, `wait` or `stop`. It is told what `marks` is told,
`{dark, asset, memo, data}`, when that changed, drawer open or closed. The icon
is the manifest's, and the hover opens with the plugin's name. 16 characters of
`word` and of `figures` are kept, 400 of the hover. A click opens the plugin's
drawer panel, or closes it.

These lamps stand after quantick's own, the most urgent tone first, and the
kill switch never covers one. A screen that stopped keeps its lamp, which says
"stopped". One that never loaded lights it if its text has `lamp(`.

## What a press may ask

`do` is one `{call, input}` or a list, each sent after the one before it was
taken:

- `trade.lock.script.watch`, `.count`, `.inputs.set`, `.stop`;
- `session.lock_mark.set`, how the lock's marks draw;
- `indicator.library.edit` with `open` or `copy`. An id opening `strategy:`
  names the strategy folder, where the locks are: `strategy:my_lock.js`, or
  `strategy:<plugin id>/<file>` for a template, which `copy` turns into the
  user's own `new_id` there. Without it the id is the indicator folder's.

Only for scripts of this folder and the user's own, never another plugin's. A
change that loosens a day already traded waits, as it does from anywhere else,
and so does ending a row that counts (switched off or removed).

`.count` with `hold: true` (and `counts: true`) ties the row until the session
date ends: only a stricter change counts before then, and nothing releases it.
A held row that stops loading or answering refuses new entries all the same, and
cannot be switched off that day. `.answers` says `held` on the row. A held row
that was removed is in `counting_today` and not among `locks`. A fault or an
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
