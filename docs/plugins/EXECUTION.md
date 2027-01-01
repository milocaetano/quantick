# Quantick Execution Plugins

The [protocol](PROTOCOL.md) owns transport, arguments, manifest and market data;
[what a plugin sees of the core](CORE.md) is the other side.

## Execution extension

The protocol version stays `1`. In this section, the core is the Quantick host.
`hello` gains an optional `execution` object:

| Field | Type |
| --- | --- |
| `version` | `1` |
| `venue` | `String` |
| `stops` | `"market"` or `"limit"` |
| `linked_exits` | `bool` |
| `flatten_cancels` | `"own"` or `"all"` |

- `hello.execution` alone turns execution on, and the core also requires
  `"execution"` in the manifest's `capabilities`. Without either, the plugin never
  receives or sends an execution message. `order_routing` keeps its market-data
  meaning and grants nothing here.
- An `execution` the core cannot read refuses the whole `hello`. The core also
  refuses a session whose `execution.version` it does not support. `null` is the
  same as no `execution`.
- `stops` says what a triggered stop becomes at the venue: a market or a limit order.
- `flatten_cancels: "all"` says a flatten also cancels orders the core did not send.
- In the messages this section adds, a `Decimal` is a JSON string, never a number:
  a number may pass through a float. It has no sign but `-`, no separator, no
  leading zero, and a digit on each side of a point. 28 significant digits with 28
  decimal places always fit; a longer one may be refused, and is never rounded. A
  plugin rounds an average price to fit. The older `quote_reference`
  accepts both; an execution plugin sends strings, and an execution session holds
  its `last` to this rule. A market-data session still accepts a number and rounds
  a longer string.
- Every price and quantity the core sends is above zero, and so is the `last` of an
  execution session. A `symbol` or `id` is not blank and has no white space around it.
- A reader drops a line it refuses, logs it and goes on. It answers when the line
  names an `id` or a `request`. A core asks for a snapshot, so that a lost fill is
  seen; if it refuses that one too, it tells the trader.
- After a line the core cannot read, but for a `quote_reference`, it sends no entry
  until it has read a new snapshot. If that line may have been an `exec_account`,
  `exec_link` or `exec_status`, the plugin has to say it again first.

An execution session is started by the core's connector with the usual arguments
and secret. A session is one connection. `request` numbers increase across sessions
and are never used again: a core starts above both the time in milliseconds and the
last number it stored, if it stores one. The plugin sends `exec_link` after
its `hello`, and again when the link changes.

### Core → Plugin

| `type` | Fields | Description |
| --- | --- | --- |
| `exec_watch` | `symbol: String` | Execution symbol to report on. |
| `order_place` | `account: AccountName`, `id: String`, `symbol: String`, `side: OrderSide`, `kind: OrderKind`, `role: OrderRole`, `quantity: Decimal`, `price?: Decimal`, `stop_price?: Decimal`, `stop_limit?: Decimal` | Create one order. `role` is `"entry"` or `"close"` only. `kind` decides the prices, and no other is sent: `"market"` none; `"limit"` `price`; `"stop"` `stop_price`, plus `stop_limit` when the plugin declared `stops: "limit"`. |
| `protect_place` | `account: AccountName`, `stop_id?: String`, `target_id?: String`, `symbol: String`, `side: OrderSide`, `quantity: Decimal`, `stop_price?: Decimal`, `stop_limit?: Decimal`, `target_price?: Decimal` | The protective set of `symbol`; at most one exists at a time, but for rule 9. `stop_id` comes with `stop_price`, plus `stop_limit` when the plugin declared `stops: "limit"`; `target_id` comes with `target_price`. With both ids the two orders are linked: one fills, the other is cancelled by the venue. A part that fills cancels nothing: the other order stays, or is reported with a smaller `quantity`. A plugin with `linked_exits: false` refuses the two-id form. |
| `order_amend` | `account: AccountName`, `request: u64`, `id: String`, `price?: Decimal`, `stop_price?: Decimal`, `stop_limit?: Decimal` | Change the prices of a working order, never its quantity. An omitted price stays as it is, and at least one is present: a plugin answers an amend without a price with `ok: false`. `stop_limit` is refused at a plugin that declared `stops: "market"`. A new size is a cancel, its confirmation, then a new order. |
| `order_cancel` | `account: AccountName`, `request: u64`, `id: String` | Cancel an order. The other one of a linked pair should stay. |
| `flatten` | `account: AccountName`, `request: u64`, `symbol: String` | Close the account's whole net position on `symbol`, by rules 11, 12 and 14. |
| `exec_snapshot_request` | `request: u64`, `symbol: String` | Ask for an `exec_snapshot`. |

### Plugin → Core

| `type` | Fields | Description |
| --- | --- | --- |
| `exec_account` | `login: u64`, `server: String`, `company: String`, `trade_mode: TradeMode`, `margin_mode: MarginMode`, `balance?: Decimal`, `currency: String` | The broker account. `server` is not blank and has no white space around it; the core refuses an `exec_account` that breaks this. Sent after `hello`, and again when `login`, `server` or `trade_mode` changes, by rule 15. |
| `exec_link` | `up: bool`, `sentence?: String` | The plugin's link to the broker. |
| `exec_status` | `entries: "allowed" \| "blocked"`, `sentence?: String` | Whether the plugin takes new entries. |
| `order_report` | `id?: String`, `own: bool`, `venue_ref?: String`, `symbol: String`, `side: OrderSide`, `kind: OrderKind`, `role?: OrderRole`, `status: OrderStatus`, `quantity: Decimal`, `filled: Decimal`, `avg_price?: Decimal`, `price?: Decimal`, `stop_price?: Decimal`, `triggered?: bool`, `reason?: RefusalReason`, `text?: String` | State of one order. `filled` is cumulative; with `status: "unknown"` it is what the plugin has seen, not a final amount. `price` is the limit price, of a limit order or of a stop that has one. `triggered: true` says that a stop became a limit order and rests: a plugin with `stops: "limit"` reports it as soon as it sees that. The orders of a `protect_place` have the role `"stop"` and `"target"`. `own: true` requires an `id`. The closing orders of a flatten are reported `own: false`, `role: "close"`, with the `id` of rule 12; no other foreign order has that role. |
| `position_report` | `symbol: String`, `net?: Decimal`, `avg_price?: Decimal`, `inferred: bool` | Net position on `symbol`, negative when short. It includes every fill reported before it. A plugin that cannot assure that, or has no link to the broker, says `inferred: true`. Without `net` (absent or null) the position is unknown, never zero; that needs `inferred: true` and no `avg_price`. |
| `request_result` | `request: u64`, `ok: bool`, `reason?: RefusalReason`, `text?: String` | Result of the `order_amend` or `order_cancel` that carried `request`. |
| `flatten_result` | `request: u64`, `sent: bool`, `orders: order_report[]`, `reason?: RefusalReason`, `text?: String` | Answer to `flatten`, by rules 12 and 14. |
| `exec_snapshot` | `request: u64`, `symbol: String`, `orders: order_report[]`, `position: position_report`, `complete: bool` | Response to `exec_snapshot_request`. Nested objects carry no `type`. `complete: false` says an order or the position may be missing; a plugin without its link to the broker always says so. An absent `net` alone does not make it `false`. The core refuses a snapshot whose `position` names another symbol. `orders` lists, on the account last named, every order on the symbol not known to be final, own or foreign and of any day, `"unknown"` included, and every final order of the trading day the plugin received from the core or sent for a flatten. After a plugin restart, an order it never sent to the broker may be missing. |
| `quote_reference` | [as for market data](PROTOCOL.md#plugin--host-plugintohostmsg) | The existing message, carrying the watched symbol's last price. |

### Execution Enumerations

- `AccountName`: the object `{ login: u64, server: String, trade_mode: TradeMode }`, all
  three as `exec_account` named them. A login alone names no account: two brokers, or a
  simulator and the real one, may share it. A `trade_mode` of `"unknown"` is a value
  like the others and does not make the account unknown.
- `OrderSide`: `"buy"`, `"sell"`.
- `OrderKind`: `"market"`, `"limit"`, `"stop"`.
- `OrderRole`: `"entry"`, `"close"`, `"stop"`, `"target"`.
- `OrderStatus`: `"queued"`, `"working"`, `"partially_filled"`, `"filled"`,
  `"cancelled"`, `"rejected"`, `"expired"`, `"unknown"`.
- `TradeMode`: `"demo"`, `"contest"`, `"real"`, `"unknown"`.
- `MarginMode`: `"netting"`, `"exchange"`, `"hedging"`, `"unknown"`.
- `RefusalReason`: `"account_mismatch"`, by rule 13. A reader takes any other value as a
  refusal without a known reason.

### Rules a Plugin Must Keep

1. An `id` is sent to the broker at most once. For a repeated `id` the plugin sends
   nothing to the broker and reports that order's current state again, or
   `status: "unknown"` if it does not know it. This check comes before every other
   rule, 8 and 9 included: a repeat is reported `"rejected"` only when that is
   already the order's known final state, because the first send may be live at the
   broker. A `protect_place` that repeats either id is a repeat as a whole, and
   nothing of it is sent. If its other id is new, that one is reported
   `"rejected"` with a `text` when the plugin knows it never sent it, and
   `"unknown"` when it cannot know, as when the repeated id was sent before a
   plugin restart.
2. The broker-side id is derived from `id` and back without stored state, so
   reports name `id` after a plugin restart.
3. `order_cancel` and `flatten` are never queued behind `order_place`.
4. While `entries` is `blocked`, `order_cancel`, `flatten`, `order_amend`,
   `protect_place` and a `role: "close"` order are still carried out.
5. On `shutdown` or end of file from the core: send nothing more to the broker,
   cancel nothing, exit.
6. Orders it did not receive from the core are reported with `own: false` and
   never touched. A `flatten` alone may cancel them: the closing orders of earlier
   flattens, and every order at a plugin that declared `flatten_cancels: "all"`.
7. Unknown is said, never guessed: `status: "unknown"`, `inferred: true`, no `net`.
8. A refused `order_place` or `protect_place` is answered with an `order_report`
   of `status: "rejected"` and a `text`, one for each `id` it carried. They carry
   no `request`, so no `request_result` follows.
9. A `protect_place` with new ids is refused while an order of the symbol's earlier
   set is known to be live. `"unknown"` does not refuse it: the core decides that. A
   stop alone beside a live target, or a target alone beside a live stop, should be
   taken: the live one stays, and the core cancels one when the other closed the
   position. A plugin that cannot do this refuses it and touches nothing.
10. An `order_cancel` of an order the plugin has queued and not sent drops it and is
    answered `ok: true`. A dropped order is reported `"cancelled"`, `filled: "0"`. A
    `role: "close"` order and a `flatten` are never queued: what does not reach the
    broker within 6 s of its arrival is refused and never sent.

### Flatten: What a Plugin Does

11. Each new `flatten` request is carried out once, whatever else is running. The
    same `request` again sends nothing and repeats the answer, if there is one. The
    plugin drops its queued orders of the symbol and cancels those rule 6 lets it.
    Once the cancels are answered, or after 2 s, it closes what is then open, never
    more than the position the broker shows, or the last one it stated since the
    plugin started, in both cases corrected by the fills the plugin has seen that
    this does not include. One venue call for all of this is fine. A flatten that
    arrives before an earlier one of the symbol has sent its closing orders replaces
    it: the earlier one sends none and answers `sent: false`. The 2 s still count
    from the arrival of the first flatten replaced this way. If `net` is unknown when
    it would close, "Position Without `net`" applies.

    What an earlier close still on its way may take is left out of the new one: the
    unfilled rest of every close that would reduce the position, is not final and was
    sent less than 12 s before, counted from the plugin's start when it does not know.
    The answer is then `sent: false` and lists that close: with its own status when the
    broker shows it, as `"unknown"` when its end is not known. After 12 s nothing is left
    out for it any more. The plugin never sends anything again by itself: a new request
    closes the rest. One venue call for the whole position cannot leave a part out. It
    is not made within 12 s of an earlier close or such a call that has not ended, and
    the answer is `sent: false`, unless the venue itself cancels or counts that one.
12. The closing orders of a flatten have the ids `flatten-<request>`,
    `flatten-<request>-2` and so on, by rule 2; no `id` of the core starts that way.
    Within 6 s of the flatten's arrival an unanswered one, or an unanswered venue
    call, is reported `"unknown"` under its id, and `flatten_result` is sent.
    `sent: false` says that part of the position may have got no close; with nothing
    to close it is `true` only when the broker itself shows that. `orders` lists
    every order of the symbol still working or `"unknown"`, foreign ones included.
    Only a position report says that the position is flat.

### Account: What a Plugin Does

13. Every message that can send something names its `account`. The plugin compares
    `login`, `server` and `trade_mode` with the broker's own right before each send, a
    queued order's included. If one differs, or the account is not known at that moment,
    it sends nothing and refuses with `reason: "account_mismatch"`: `status: "rejected"`
    for each `id`, or `ok: false`. That is final: nothing was sent. When one order of a
    protective set was already sent, that one is `"unknown"` instead. Rule 1 still comes
    first. The account may change between this comparison and the broker: a plugin whose
    send call can name the account does so.
14. A `flatten` compares on arrival, and before each cancel and each close. Refused on
    arrival, it drops nothing and replaces no other. On a mismatch it sends nothing more
    and answers `sent: false` with that `reason`, unless it sent a close and has none
    left to send, when rule 12 applies. `orders` then lists the orders whose cancel it
    sent and saw confirmed, as `"cancelled"`, and every other order of the symbol on the
    named account not known to be final, as `"unknown"`.
15. Another `login`, `server` or `trade_mode` is another account; one not known is not,
    and no `exec_account` is sent until it is known. On another account the plugin
    refuses its queued orders and stops its flattens, by rules 13 and 14, and reports
    every order not known to be final as `"unknown"`. Then it sends the new
    `exec_account`, and after that nothing of the old account but the answer to an
    amend, a cancel, a flatten or an `id`. Nothing read from the new account is sent
    before: a plugin that polls checks the account after reading and before reporting.
    It forgets the position: what the broker stated before the change no longer counts.
    Back on an account it left, the plugin counts the orders of that account again.

### Position Without `net`

- A plugin leaves `net` out when it cannot work it out from a position it knew plus
  the fills it does not include: the broker has not stated one since the plugin
  started; the sign is not known; an order was changed outside the plugin after a
  fill and the broker does not show the position; or a known fill may or may not be
  included. This holds on a simulator too, and a plugin never adds up the day's
  orders instead.
- After the plugin's link to its broker was down, the last stated position no longer
  counts. `net` is left out until the broker states the position again, or until a
  complete list of the orders after the reconnect shows every fill the plugin missed.
- `net` is sent as soon as it is known. Only a report with `net` ends this, never
  fills alone. A position that only lacks known fills is corrected and sent with
  `inferred: true`, as in rule 11.
- Unless one broker call closes the whole position, which is still used by rule 11 and
  answered by rule 12, a flatten then cancels, closes nothing and is answered
  `sent: false`.
  Its `text` says so, and that a stop was cancelled too.
- Meanwhile the core sends no entry, close, reverse or protective set on that account
  and symbol. Protective orders already there stay, and a cancel, a flatten and the
  kill switch still go.
- After a position line it refuses, the core treats the position as unknown until it
  reads another: never as the old number, never as zero. If the line's symbol cannot
  be read, that goes for every symbol of the session.

### The Kill Switch After a Restart

The app sends the flatten first and then writes the press to its own data folder,
with the accounts it is for. At the next start the switch stands until the trader
clears it: no entry goes to those accounts, every account while the press named
none, and the app sends no flatten by itself. Nothing is then being closed: what is
open is the trader's to close. A halt of an earlier run may be cleared from another
account. A plugin has nothing to keep for this.

### Conformance

`crates/plugin-conformance` checks a running plugin against these rules. A plugin's
own tests implement its `Broker` trait over a fake broker and run every scenario with
the default limits, which are the ones above; `fake-exec-plugin` in that crate passes
them all.

Passing is not proof of every rule. No scenario covers:

- a position already open when the session starts;
- a closing order of a flatten that the broker rejects;
- an exit not sent within 6 s of its arrival while the link is up (rule 10);
- `stop_limit` in an amend at a plugin with `stops: "market"`;
- the cancels and closing orders inside a venue's own flatten call, or a second such
  call beside an earlier one;
- a return to an account the plugin left before;
- an order missing from a snapshot after the link returns, a lagging position that is
  inferred but not corrected, or a repeated `flatten_result` whose content changed.

A limit of 6 s is judged with 2 s to spare.

### Examples

One session in order, one line per message; repetitive reports are left out and
`request` numbers are short.

```json
{"type":"hello","protocol":1,"plugin_id":"example-broker","version":"0.1.0","secret":"per-run-secret","execution":{"version":1,"venue":"Example Broker","stops":"limit","linked_exits":true,"flatten_cancels":"own"}}
{"type":"exec_link","up":true}
{"type":"exec_account","login":100200,"server":"example-server","company":"Example Broker","trade_mode":"demo","margin_mode":"netting","balance":"10000.00","currency":"BRL"}
{"type":"exec_status","entries":"allowed"}
{"type":"exec_watch","symbol":"WINZ26"}
{"type":"position_report","symbol":"WINZ26","inferred":true}
{"type":"position_report","symbol":"WINZ26","net":"0","inferred":false}
{"type":"quote_reference","symbol":"WINZ26","timestamp_ms":1798000000000,"last":"168050"}
{"type":"order_place","account":{"login":100200,"server":"example-server","trade_mode":"demo"},"id":"k7f2-1","symbol":"WINZ26","side":"buy","kind":"limit","role":"entry","quantity":"2","price":"168000"}
{"type":"order_report","id":"k7f2-1","own":true,"venue_ref":"998876","symbol":"WINZ26","side":"buy","kind":"limit","role":"entry","status":"partially_filled","quantity":"2","filled":"1","avg_price":"168000","price":"168000"}
{"type":"order_cancel","account":{"login":100200,"server":"example-server","trade_mode":"demo"},"request":1,"id":"k7f2-1"}
{"type":"order_report","id":"k7f2-1","own":true,"venue_ref":"998876","symbol":"WINZ26","side":"buy","kind":"limit","role":"entry","status":"filled","quantity":"2","filled":"2","avg_price":"168000","price":"168000"}
{"type":"request_result","request":1,"ok":false,"text":"Order already filled."}
{"type":"position_report","symbol":"WINZ26","net":"2","avg_price":"168000","inferred":false}
{"type":"protect_place","account":{"login":100200,"server":"example-server","trade_mode":"demo"},"stop_id":"k7f2-2","target_id":"k7f2-3","symbol":"WINZ26","side":"sell","quantity":"2","stop_price":"167800","stop_limit":"167750","target_price":"168400"}
{"type":"order_amend","account":{"login":100200,"server":"example-server","trade_mode":"demo"},"request":2,"id":"k7f2-2","stop_price":"167900","stop_limit":"167850"}
{"type":"request_result","request":2,"ok":true}
{"type":"exec_snapshot_request","request":3,"symbol":"WINZ26"}
{"type":"exec_snapshot","request":3,"symbol":"WINZ26","orders":[{"id":"k7f2-2","own":true,"venue_ref":"998877","symbol":"WINZ26","side":"sell","kind":"stop","role":"stop","status":"working","quantity":"2","filled":"0","price":"167850","stop_price":"167900","triggered":false},{"id":"k7f2-3","own":true,"venue_ref":"998878","symbol":"WINZ26","side":"sell","kind":"limit","role":"target","status":"working","quantity":"2","filled":"0","price":"168400"}],"position":{"symbol":"WINZ26","net":"2","avg_price":"168000","inferred":false},"complete":true}
{"type":"flatten","account":{"login":100200,"server":"example-server","trade_mode":"demo"},"request":4,"symbol":"WINZ26"}
{"type":"order_report","id":"k7f2-2","own":true,"venue_ref":"998877","symbol":"WINZ26","side":"sell","kind":"stop","role":"stop","status":"cancelled","quantity":"2","filled":"0","price":"167850","stop_price":"167900","triggered":false}
{"type":"flatten_result","request":4,"sent":true,"orders":[{"id":"flatten-4","own":false,"venue_ref":"998879","symbol":"WINZ26","side":"sell","kind":"market","role":"close","status":"working","quantity":"2","filled":"0"}]}
{"type":"order_report","id":"flatten-4","own":false,"venue_ref":"998879","symbol":"WINZ26","side":"sell","kind":"market","role":"close","status":"filled","quantity":"2","filled":"2","avg_price":"168100"}
{"type":"position_report","symbol":"WINZ26","net":"0","inferred":false}
{"type":"exec_status","entries":"blocked","sentence":"Order entry is not available."}
{"type":"order_place","account":{"login":100200,"server":"example-server","trade_mode":"demo"},"id":"k7f2-4","symbol":"WINZ26","side":"buy","kind":"stop","role":"entry","quantity":"2","stop_price":"168500","stop_limit":"168550"}
{"type":"order_report","id":"k7f2-4","own":true,"symbol":"WINZ26","side":"buy","kind":"stop","role":"entry","status":"rejected","quantity":"2","filled":"0","price":"168550","stop_price":"168500","text":"Order entry is not available."}
{"type":"shutdown"}
```
