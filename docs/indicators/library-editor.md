# Script library and source editor

Open **Indicators**; a click on a row adds it. On a script row, the code icon
(or Ctrl+Enter on the selected row) opens its source in the script panel right
of the chart. The panel widens over the chart and closes from its header; it
takes the keyboard only while its source has the focus or the pointer rests on
it.
Bundled indicators are read-only. On any script **Make a copy** creates an editable copy such
as `rsi-copy.js` in the library and opens it. **Run** (Ctrl+Enter) sends the
source to `script.save`, also when the file already holds it. That call runs it
over recent bars first: a script that does not load or throws is refused with
its line, nothing is written and the charts keep the version they have.
Otherwise the charts running it pick it up, and the focused chart gets it if it
does not have it yet. A chart the new version fails on keeps the last valid one,
and the footer counts those charts. On a built-in, Run adds it. A
script that declares `strategy()` is saved and added without that check.
The name is a stable identity; menus and the script panel show readable titles.
Existing names, path separators and directory traversal are refused.

JavaScript source up to 64 KiB is coloured; a longer one is plain text. Enter
keeps the indent and adds a level after an opening bracket, `}` at the start of a
line closes one, Tab and Shift+Tab move the selected lines, and Ctrl+/ comments
them out and back in. A level is four spaces. Each key is one step of undo.

Typing is checked after 350 ms but never saved: only Run writes it. A script
with unsaved edits does not close, and no other opens over it, until Run saves
them or **Discard edits** drops them. Closing quantick asks, after any tab with
unsaved edits: **Save and close** saves them as Run does, and quantick stays open
with the reason when that is refused; **Close without saving** drops them; **Cancel** keeps quantick open.
When something else saves the open script, the panel shows the new text within a
second; over unsaved edits it asks, and **Load the saved version** takes the file
while Run replaces it.

A bounded background validator checks the current revision. Invalid source shows
line/column diagnostics while the chart continues displaying its last valid
output. Editing never adds another chart slot.
Settings bind through the existing indicator reload port. Explicit saved overrides
survive source edits; untouched inputs adopt edited source defaults live and after
restart. Source files and layout settings survive reopening the workspace.

For an agent, discover `indicator.library.edit`. Its `operation.action` accepts
`list`, `open` (also reads source), `copy`, `add_to_chart` (with stable `id`),
`set_numeric_input`, `replace_source`, `save`, `inspect` and
`close`. `list`/`inspect` return up to 64 library entries per page (`offset`, `limit`),
the open document, revision, dirty/compiling state and diagnostics. Source is
limited to 256 KiB. The call requires cockpit/layout and user-text permissions.
Source sent with `replace_source` saves and applies itself after 350 ms, unless
something else saved the file meanwhile; sending the file's own source discards
the edits, as the panel's button does.
Add-to-chart preserves library identity, file watching and workspace settings;
repeating it for the same identity on the focused pane is a no-op.
To commit a numerical setting through the same path as settings **Apply**, open
the attached identity on the focused pane and send, for example:

```json
{"operation":{"action":"set_numeric_input","id":"my-rsi.js","name":"Length","value":{"type":"int","value":4}}}
```

Use an input name returned by `numeric_inputs` and the exact `int` or `float` type. Values outside its
declared bounds or options are refused. Float values use canonical decimal strings,
such as `{"type":"float","value":"1.5"}`. Close any settings dialog and wait for
source validation before setting inputs. Repeating a value is safe, including
before worker output arrives. `numeric_inputs` returns up to 64 named committed
numeric values for the open focused attachment; `inspect` reconciles them.
Opening source or a new copy validates asynchronously through the same bounded
worker. Numeric edits wait until the current declaration is validated and
published on the chart; `numeric_inputs` is empty while that proof is pending.
Use an idempotency key when creating a copy; the same key replays its first result.
The journal records only editor status and revision, excluding private source.

A source that ran without a fault over the history of the charts showing it is
kept in `last-good`, inside the scripts folder. If the file no longer loads, or
fails over a chart's history, that chart draws the kept version, also after a
restart, marked stale with the file's error; the file itself is not changed. A
version that fails on one chart is not kept, so that chart finds the one before
it. A script that calls `strategy()` is never kept nor replaced by an older
version: saved broken while it is on a chart, it stops there with its error. A
strategy armed before keeps running its own copy. A version that fails on a live bar stops with its error until the chart
next replays its history. A file that cannot be read, in another encoding or past
the size limit, marks the chart at the next start, not while it runs.

External file saves retain the existing file-poll workflow. Bundled identities
cannot be shadowed by a same-named user file; create a distinct editable copy.
