// An alarm: rings when its condition holds on a closed bar. How often it
// may ring is set when it is armed, not here.
indicator("POC flip", { overlay: true });
if (!isNaN(poc[0]) && !isNaN(poc[1])) {
  const up = close[0] > open[0];
  if (up && poc[0] < poc[1]) alert("POC flip down " + poc[0], { side: "sell" });
  if (!up && poc[0] > poc[1]) alert("POC flip up " + poc[0], { side: "buy" });
}
