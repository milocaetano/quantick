// Cumulative volume delta: buy volume less sell volume, summed from the
// first loaded bar.
indicator("CVD (script)");
plot(cvd[0], "cvd", { color: "#00BCD4", linewidth: 2 });
