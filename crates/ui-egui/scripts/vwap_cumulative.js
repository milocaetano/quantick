// VWAP from the first loaded bar, not anchored to a session: activity bars
// have no sessions to anchor to.
indicator("VWAP (cumulative)", { overlay: true });
const typical = (high[0] + low[0] + close[0]) / 3;
state.priceVolume = (state.priceVolume ?? 0) + typical * volume[0];
state.volume = (state.volume ?? 0) + volume[0];
plot(state.priceVolume / state.volume, "vwap", { color: "#9C27B0", linewidth: 2 });
