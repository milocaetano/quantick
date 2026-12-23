# Open Fast (Fast Trade) reference

Facts for `crates/broker-openfast`, see [ADR 0006](../architecture/decisions/0006-plugins-and-execution-venues.md). Each is marked `manual` (vendor manual), `observed` (read-only probes on the trader's PC, 2026-12-22 and 2026-12-23) or `unverified`. `#` below stands for the separator SOH (0x01). Portuguese server strings are verbatim fixture text.

Rules for anyone touching this: tests use a fake server on an ephemeral port and never port 557; nobody but the trader sends a real order.

## Transport
- `manual`: TCP on localhost port 557; Fast Trade must be running and connected. One client connection at a time. No authentication described.
- `observed`: it listens on 0.0.0.0:557 and [::]:557.
- `manual`: first command `OPENFAST`.
- `observed`: the answer is `version#2.0` (the manual shows 1.0), then `BROKER_STATUS#conectado#<login>#<broker>` (broker `CLEAR`). Later changes arrive as `BROKER_STATUS#desconectado#...` or `#conectando#...`.
- `observed`: commands in upper case, ended CRLF, work. Lines arrive LF or CRLF ended. Bytes are Latin-1; an accented server text came back as `?`.
- `manual`: heartbeat, a line `SYN` every 15 s.
- `observed`: without the order module: `BROKER_STATUS#sem permissao`, `ORDERMASS#ALL#sem permissao`, `SIGNORDERS#sem permissao`. Quotes can work while orders are refused. Modules: 152 real broker orders, 153 simulator, 151 quotes.
- `manual`: safety limit of 2 order sends per second.

## Sending
Fields in order; `*` = required, others sent empty. All `manual`, all sending `unverified`.
- `on#ORDERSEND#` *id (unique in the day) # *symbol # *quantity # *price # *account # *side (1 buy, 2 sell) # *duration (0 day, 1 GTC, 3 fill-or-cancel, 6 until date) # expiry date # displayed qty # minimum qty # label # operation (`DT` or `POSITION`). Manual example: `on#ORDERSEND#OpenFast171525#WINM23#5#160000#9900249160#1#0####ROTULO##`.
- `on#ORDERSENDMKT#` *id # *symbol # *quantity # *account # *side # label # operation. Market; the remainder rests as a limit.
- `on#ORDERSENDSTOP#` *id # *symbol # *quantity # *trigger price # *limit price # *account # *side # *duration # expiry # displayed # minimum # label # operation.
- `on#ORDERSENDOCO#` *limit id # *stop id # *symbol # *quantity # *limit price (gain) # *stop trigger # *stop limit # *account # *side # *duration # expiry # displayed # minimum # label # operation. Two linked orders.
- `on#ORDERSENDOSO#` *id # *symbol # *quantity # *entry price # *entry type (1 limit, 2 stop-limit) # *full-filled (1/0) # *price type (t ticks, p points) # *gain # *loss # *stop offset # *account # *side # *duration # expiry # displayed # minimum # label # operation. Only the entry price can be edited later.
- `on#ORDEREDIT#ID#QTY#PRICE#STOPX`: STOPX is the new trigger for a stop; a limit needs only PRICE; an OCO's quantity cannot change.
- `on#ORDERCANCEL#ID`.
- `on#POSFLATTEN#ACCOUNT#SYMBOL`: zeroes the position opened today (not custody from earlier days) and cancels open orders. Never repeat it blindly (see the ADR); a repeat only after a fresh `ORDERMASS` and `POS` read shows the position still open and nothing closing it.

## Reading
- `manual`: `on#SIGNORDERS` streams every order status change. `on#ORDERQUERY#ID` returns one order. `on#ORDERMASS#ALL|OPEN` returns the day's list.
- `observed`: the list ends with `ORDERMASS#ALL#E`.
- `manual`: row fields after the service name (ORDERMASS adds the type `ALL`/`OPEN` first): ORDERID # date-time `yyyyMMdd hh:mm:ss.zzz` # CLORDID # ORDSTATUS # LOGIN # ACCOUNT # SYMBOL # SIDE # ORDERQTY # LASTQTY # CUMQTY # LEAVESQTY # PRICE # LASTPX # AVGPX # MARKET # ORDERTAG # TEXT # order type (1 market, 2 limit, 4 stop) # StopPX # validity # ClOrdLink.
- `manual`: ORDSTATUS: R received, A pending new, 0 new, 1 partially filled, 2 filled, 6 pending cancel, 4 cancelled, 5 replaced, E pending replace, 8 rejected, C expired, H trade cancel.
- `observed` row (ids masked, label text omitted): `ORDERMASS#ALL#<orderid>#<yyyyMMdd hh:mm:ss.zzz>#<clordid>#2#<login>#<account>#WING27#2#1#1#1#0#0#168385#168385#XBMF#CT[<label>]##K#0##`.
- `observed`: filled = 2, cancelled = 4, rejected = 8 with the risk reason in TEXT. Order type `K` occurs and is not in the manual. An order the server made itself (TEXT `Cedro/OMS: Liquidacao automatica.`) carries a CLORDID the client never sent.
- `manual`: the SIGNORDERS example omits the date-time field: `SIGNORDERS#20230927213310878#digao4_183309013#0#DIGAO4#9900249160#WINV23#1#2#0#0#2#200000#0#0#XBMF###`. The live field order is `unverified`.
- `manual`: `on#POS#ACCOUNT#SYMBOL` (stream): POS # account # symbol # avg buy price # avg sell price # open quantity # avg price of the open position # open P/L # closed P/L # total P/L # sold quantity # bought quantity. Example: `POS#9900249160#WINV23#114970#114947.5#4#114970#0#-18#-18#4#8#`.
- `manual`: `on#SQT#SYMBOL#FIELD` (stream, one field per command; `LAST`, `BID`, `ASK`, `TIME`, ...) answers `SQT#symbol#FIELD#value`, symbol in lower case in the manual's example.

## Unverified
Never assumed in code; each gets a label or a refusal.
- Sending, editing, cancelling, OCO, OSO, POS, POSFLATTEN and every SIGNORDERS event.
- The simulator; reconnect.
- What a duplicate id does.
- Whether the rate limit counts cancels and flattens, and what happens past it.
- Whether POS answers when flat.
- ClOrdLink and OCO child rows.
- The maximum id length.
- What `BROKER_STATUS` reports on the simulator.
- A second connection.
- Where a stop rests, and whether it survives Fast Trade closing.
- Behaviour when price gaps through a stop's limit.
- Whether SQT works without module 151.
