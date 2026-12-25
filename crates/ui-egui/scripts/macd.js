// MACD: the fast EMA less the slow one, its signal EMA, and the difference.
indicator("MACD", { overlay: false });
const fast = input.int("Fast length", 12, { min: 1, max: 500 });
const slow = input.int("Slow length", 26, { min: 1, max: 500 });
const signal = input.int("Signal length", 9, { min: 1, max: 500 });
const [line, average, histogram] = ta.macd(close, fast, slow, signal);
plot(line, "MACD", { color: "#2962FF" });
plot(average, "Signal", { color: "#FF9800" });
plot(histogram, "Histogram", { color: "#787880", style: "histogram" });
