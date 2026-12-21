// Rings when a brick closes up after two bricks that closed up.
indicator("Three up closes");
const run = input.int("Run", 3, { min: 1, max: 500 });
let up = true;
for (let back = 0; back < run; back++) up = up && close[back] > open[back];
if (up) {
  state.rings = (state.rings ?? 0) + 1;
  alert(run + " up closes at " + close[0] + ", ring " + state.rings, { side: "buy" });
}
