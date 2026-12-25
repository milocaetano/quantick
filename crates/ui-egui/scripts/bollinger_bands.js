// Bollinger bands: an SMA with bands a number of population standard
// deviations away.
indicator("Bollinger Bands", { overlay: true });
const length = input.int("Length", 20, { min: 1, max: 500 });
const multiplier = input.float("Standard deviations", 2.0, { min: 0.0, max: 20.0 });
const basis = ta.sma(close, length);
const width = multiplier * ta.stdev(close, length);
plot(basis, "Basis", { color: "#FF9800" });
plot(basis + width, "Upper", { color: "#2962FF" });
plot(basis - width, "Lower", { color: "#2962FF" });
