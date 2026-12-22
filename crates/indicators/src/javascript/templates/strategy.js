// A strategy: an alert with a side is an entry. Quantity, stop and gain are
// set when it is armed, and every order passes the trading lock.
strategy("SMA cross");
const fast = ta.sma(close, input.int("Fast", 9, { min: 1, max: 500 }));
const slow = ta.sma(close, input.int("Slow", 21, { min: 2, max: 500 }));
const above = fast > slow;
if (state.above === false && above) alert("fast SMA crossed above slow", { side: "buy" });
if (state.above === true && !above) alert("fast SMA crossed below slow", { side: "sell" });
if (!isNaN(fast) && !isNaN(slow)) state.above = above;
