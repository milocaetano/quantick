// An indicator: draws a line on the chart.
indicator("SMA", { overlay: true });
const length = input.int("Length", 20, { min: 1, max: 500 });
plot(ta.sma(close, length), "SMA");
