// Simple moving average: the mean of the last `Length` values.
indicator("Simple Moving Average", { overlay: true });
const length = input.int("Length", 20, { min: 1, max: 500 });
const source = input.source("Source", "close");
plot(ta.sma(source, length), "Simple Moving Average", { color: "#FF9800" });
