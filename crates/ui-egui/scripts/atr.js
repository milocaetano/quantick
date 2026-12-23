// Average true range: the Wilder-smoothed true range, price gaps included.
indicator("Average True Range", { overlay: false });
const length = input.int("Length", 14, { min: 1, max: 500 });
plot(ta.atr(length), "ATR", { color: "#FF9800" });
