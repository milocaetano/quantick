// Relative strength index: Wilder-smoothed gains against losses.
indicator("Relative Strength Index", { overlay: false });
const length = input.int("Length", 14, { min: 1, max: 500 });
const source = input.source("Source", "close");
plot(ta.rsi(source, length), "RSI", { color: "#9C27B0" });
