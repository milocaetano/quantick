# What a Plugin Sees of the Core

For the [execution extension](EXECUTION.md). The owners of the rules are the module
docs of [`machine`](../../crates/broker-plugin/src/machine.rs), [`orders`](../../crates/broker-plugin/src/machine/orders.rs),
[`exit`](../../crates/broker-plugin/src/machine/exit.rs), [`protect`](../../crates/broker-plugin/src/machine/protect.rs),
[`halt`](../../crates/broker-plugin/src/machine/halt.rs) and the [connector](../../crates/feed/src/plugin_venue.rs).

## On the wire

- Each `id` is sent once. An unanswered `id` or `flatten` is `"unknown"` to the core
  and blocks entries on its account and symbol until a report or snapshot shows another
  status or the trader acknowledges it. Absence never settles it, at any venue. An `id`
  counts as unanswered 6 s after it was sent, and at once when its session ends; before
  that it blocks no other entry.
- A `flatten` holds entries on its account and symbol from its send until a position
  not `inferred` was read after it.
- `exec_status` never blocks an exit.
- A message names the account it was decided on, never a newer one. What follows an
  `exec_account` belongs to that account, an `exec_snapshot` always included, except
  the answer to an amend, a cancel, a flatten or an `id` sent for an earlier one. After
  an `exec_account` the core refuses, it knows no account until it reads another: it
  sends nothing that names one, credits nothing but those answers, and tells the trader.
- A stop and a target are one set, never two, and no new set leaves before each order
  of the earlier one is final or acknowledged.
- Exits (close, flatten, the exit half of a reverse) leave one at a time per account
  and symbol.
- The kill switch sends a `flatten` for the contract shown and an
  `exec_snapshot_request` for every other contract of the symbol map.
- A plugin that declared `flatten_cancels: "all"` gets no entries, only exits; a
  flatten or the kill switch there still cancels orders placed by hand.
- `shutdown` comes after at most 6 s of waiting for a flatten's answer and 7 s for a
  waiting exit to go out and a close to be answered. No exit, stop or target follows it.

## Stated only here

Exits:

- From 6 s after the latest earlier exit was sent, the waiting one goes with the notice
  "an earlier close may still execute", never a question.
- One exit waits at a time. A flatten takes the place of one that is not a flatten; any
  other press changes nothing, and the trader reads "an exit is already on its way".
  The kill switch never waits, and drops the exit that does. A reverse pressed while
  an earlier exit is not finished always loses its entry half, and the trader is told.
- The kill switch flattens another contract at once if the core knew of an own order
  there.
- Every exit and every protective set is sized when it is sent, never larger than the
  position corrected by the reported fills it does not include. If that position is
  `inferred`, the trader reads that it may already be closed; without `net`, that it
  may be open. When `net` becomes unknown, a waiting exit that is not a flatten is
  dropped, and the trader is told. An exit that would not reduce the open position is
  not sent, except a flatten, which still cancels.
- When `exec_account` names another account, a waiting exit is dropped, and the trader
  is told.
- When the session ends, a waiting exit is dropped, and the trader is told. After
  `shutdown` a press is refused, and a set still owed goes in the next session.
- The core shows a `sent: false`, names the orders a `flatten_result` left, and says
  that an `"unknown"` one may still execute.

Protective sets:

- Whenever an order of a set, sent or held back, could fill more than the open position
  or is on the wrong side for it, whatever changed the position, the core cancels the
  set and, once that is final, sends one for what is open; at a flat position it sends
  none. For a set of two orders, which the venue may still be correcting, it acts when
  this still holds 2 s after the last report of that set. At an `inferred` 0 the stop is
  kept, and the notice stays while it is live. So it is at a 0 that no fill explains,
  after a lost link for one.
- A new size takes the stop away for a round trip. So the earlier set stays until an
  entry that adds to the position is final, unless it is larger than what is open. A
  close goes first: the set is cancelled once that is final and the position was read,
  and the new one follows at once. The target is cancelled before the stop; one whose
  cancel is refused or unanswered does not hold back that of a stop larger than the
  position.
- When the chart leaves a contract where a set rests beside an order that may close the
  position, the trader reads that the set can open one afterwards.
- A stop that triggered and rests is cancelled together with the close that leaves
  beside it. A position that turned loses the old set and inherits none of its levels.
  While an order on the wrong side still rests, the trader reads that it can add to the
  position, and no entry goes out.
- No set is sent while an exit waits, or while a sent one is unanswered or has an order
  that is not final, unless the trader acknowledged it. An acknowledgement given while a
  flatten is not answered, for 6 s at most, is not taken: it frees no set, shortens no
  wait and removes no notice, and has to be given again.
- An open position without a working stop is shown as unprotected; one whose working
  stops cover less than its size, or whose triggered stop rests unfilled, as not fully
  protected. If a cancel or a new set is refused or unanswered, or cannot be sent, the
  core says so and does not retry by itself.

## Accepted risks

- The account may change between the comparison and the broker (rule 13).
- An exit not known to have ended after 6 s, or one the kill switch did not wait for,
  may execute beside the next one and reverse the position. A flatten leaves out what
  that one covers for 12 s (rule 11), except one sent before a plugin restart that the
  plugin does not know of.
- A close is sized without the orders that rest: one that fills beside it on the same
  side may, together with it, exceed the position and reverse it.
- A protective order may fill beside a close until its cancel is confirmed, which may
  never happen.
- A flatten or the kill switch at a position without `net` cancels the orders rule 6
  lets it, stops included and, with `flatten_cancels: "all"`, those placed by hand
  too. Unless one broker call closes the whole position, it closes nothing: what is
  open then has no stop.
- What a flatten leaves to an earlier close stays open if that close never fills, until
  the next request. A close older than 12 s may still fill beside the new one and
  reverse the position.
- A plugin that infers a position of 0 while the account holds one: the core sends no
  close, and a flatten closes only what the plugin infers. That position can be
  closed only at the broker's own terminal, and the trader is told so.
- A core that ends within the 2 s of a flatten's cancels, or before it sends the set
  that replaces one, may leave the position without its stop. So may one that ends
  between the fill of an entry and its set: the levels are lost with it, and the next
  start shows a position without a stop, for that is all it knows.
- A stop whose cancel the venue refuses or never answers may rest with nothing open and
  open a position. The core asks once, names the order, says so, and sends no entry
  meanwhile.
- A position may include a fill that is reported later. When the core has taken a
  position as the plugin said it, it shows a later fill of an order it knew then and
  books nothing for it. The result is counted once, from the change of the position,
  at a price the core estimates. Fills on both sides before the next complete snapshot
  may be a round trip that the position does not show: the trader reads that a result
  could not be read and the day's loss may be higher. A round trip made elsewhere in
  that time is not seen at all.
- A core that restarts may forget an unknown order the broker does not list. If it
  executes later, it shows as a position nobody pressed for, or reverses one that is
  open by then.
