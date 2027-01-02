// A strategy: strategy.entry calls an entry, and alert() only rings. Quantity,
// stop and gain are set when it is armed (an entry may state its own stop and
// gain, used while the armed instance has neither), and every order passes
// the trading lock.
strategy("SMA cross");
const fast = ta.sma(close, input.int("Fast", 9, { min: 1, max: 500 }));
const slow = ta.sma(close, input.int("Slow", 21, { min: 2, max: 500 }));
const above = fast > slow;
if (state.above === false && above) strategy.entry("buy", { message: "fast SMA crossed above slow" });
if (state.above === true && !above) strategy.entry("sell", { message: "fast SMA crossed below slow" });
if (!isNaN(fast) && !isNaN(slow)) state.above = above;
