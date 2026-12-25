// Renko POC flip: rings when a renko brick closes in the opposite colour to
// the brick before it and its point of control moved the same way.
//
//   Bull flip: an up brick after a down brick, POC above the previous POC.
//   Bear flip: a down brick after an up brick, POC below the previous POC.
//
// A brick without footprint data has no POC (NaN) and never flips.
indicator("Renko POC flip", { overlay: true });
const up = (back) => close[back] > open[back];
const down = (back) => close[back] < open[back];
if (up(0) && down(1) && poc[0] > poc[1]) alert("Bull flip", { side: "buy" });
if (down(0) && up(1) && poc[0] < poc[1]) alert("Bear flip", { side: "sell" });
