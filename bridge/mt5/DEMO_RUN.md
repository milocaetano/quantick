# Close probes on a B3 demo account

Run only at a time agreed with the trader and with no real position open, since
probe 4 cuts the network. Use a **B3 netting demo**
account, never on REAL and not on forex (its fills and account type differ).
One contract at a time; end flat. Note the terminal build and the server name,
never the login or balances.

Every 20 ms, log in one line with one timestamp: `orders_get()` (ticket, type,
state, `volume_current`, `comment`), `positions_get()` (`ticket`, `identifier`, `magic`,
type, volume, `time_update_msc`) and the newest `history_deals_get` rows
(ticket, order, position id, volume, `time_msc`).

| # | Do | Read from the log |
|---|----|-------------------|
| 1 | Open 1 and close it from Quantick | Does the order leave `orders_get` before `positions_get` drops? How long is neither showing the fill? Is the deal there first? |
| 2 | Same with a pending target filling | The same three times |
| 3 | Long 1: `order_send` a close naming the position with volume 2 | Refused, clamped to 1, or short 1 afterwards? |
| 4 | Long 2: send a close of 1 and cut its answer off: disconnect the network right after `order_send`, reconnect after 10 s, then after 60 s | What does `order_send` answer, and `last_error`? Where does the close appear, and when? What do the three lookups answer for a ticket that does not exist: empty or `None`? |
| 5 | Open 1 from Quantick, add 1 by hand, reduce 1 by hand, then sell 2 by hand | After each step: ticket, identifier, magic. Does the reversal change the magic? |
| 6 | Log the terminal out while flat, then in again | What `account_info`, `positions_get` and `orders_get` return meanwhile: `None` or empty? |
| 7 | Buy 1 by hand, then add 1 from Quantick | The same three fields |

What the answers decide:

- **1, 2:** a deal newer than a position's `time_update_msc` means a stale
  position. The bridge gets that check only if this gap is seen.
- **3:** if it opens the other side, a close can never be sent larger than what
  is open on the strength of the terminal alone.
- **4:** the bridge finds a timed-out close by its `comment`. Does the broker keep
  it unchanged?
- **6:** if a logout answers like a failed read, the two cannot be told apart by
  the lists.
- **5, 7:** if the magic changes, the trading lock no longer sees a position
  reversed by hand, and its popup must say "or reversed there".
