// Exponential moving average: seeded with the SMA of the first `Length`
// values, then smoothed by 2 / (Length + 1) on every bar from the first.
indicator("EMA", { overlay: true });
const length = input.int("Length", 9, { min: 1 });
const source = input.source("Source", "close");
plot(ta.ema(source, length), "ema", { color: "#FF9800", linewidth: 2 });
