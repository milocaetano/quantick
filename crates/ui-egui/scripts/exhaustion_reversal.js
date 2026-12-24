// Exhaustion reversal: the small arrow where a push ran out of buyers.
//
// A force bar is a bar whose body beats the average body of the bars before
// it AND that reaches the extreme of the last N bars. It arms one side; the
// first give-back inside its window marks it and spends it:
//
//   the run    several opposite candles in a row, with price back a set
//              fraction of the force bar by the close of the last of them.
//   the cover  one opposite candle whose body covers most of the force bar.
//
// Red above a bar: a buying push at a new high was given back. Teal below:
// the mirror. A close past the force bar's far end kills the setup. Marks
// appear on closed bars only, 1 to 5 bars after the extreme at the defaults.
// Inputs keep their order: a saved preset binds by position, so new inputs
// go at the end. Section 5's paint shows which bars armed a push.
indicator("Exhaustion reversal", { overlay: true });

const bodyLength = input.int("1 Force bar: body average window (bars)", 20, { min: 1, max: 499 });
const bodyFactor = input.float("1 Force bar: min body (×average)", 1.5, { min: 0.1, max: 20.0, step: 0.1 });
const extremeLength = input.int("1 Force bar: reaches the extreme of (bars)", 10, { min: 1, max: 499 });
const needDirection = input.bool("1 Force bar: must close in the direction of the push", true);

const useRun = input.bool("2 Run: mark a give-back by consecutive candles", true);
const runLength = input.int("2 Run: opposite candles in a row", 3, { min: 1, max: 20 });
const windowLength = input.int("2 Run: window after the force bar (bars)", 5, { min: 1, max: 100 });
const coverage = input.float("2 Run: min give-back of the force bar", 0.7, { min: 0.05, max: 3.0, step: 0.05 });

const useCover = input.bool("3 Cover: mark a give-back by one opposite candle", true);
const coverWindow = input.int("3 Cover: window after the force bar (bars)", 5, { min: 1, max: 100 });
const coverFraction = input.float("3 Cover: min overlap with the force bar", 0.7, { min: 0.05, max: 1.0, step: 0.05 });

const showTop = input.bool("4 Display: mark top reversals (sell side)", true);
const showBottom = input.bool("4 Display: mark bottom reversals (buy side)", true);

const minRangePoints = input.float("5 Calibration: min force-bar candle range (points, 0 = off)", 0.0, { min: 0.0, step: 1.0 });
const runBodyOnly = input.bool("5 Calibration: run measures the body, not the range", true);
const coverBodyOnly = input.bool("5 Calibration: cover measures the body, not the range", true);
const paintForce = input.bool("5 Calibration: paint the bars that arm a push", false);

const invalidateBeyond = input.bool("6 Invalidation: a close past the force bar's far end kills the setup", true);

// ---------------------------------------------------------------- measures

const body = (back) => Math.abs(close[back] - open[back]);
let bodySum = 0;
for (let back = 1; back <= bodyLength; back++) bodySum += body(back);
const averageBefore = bodySum / bodyLength;
const highBefore = ta.highest(high.slice(1), extremeLength);
const lowBefore = ta.lowest(low.slice(1), extremeLength);

// The window holds at least the run, and a push stays armed for the longer
// of the two windows whichever shape is switched on.
const runWindow = Math.max(windowLength, runLength);
const armWindow = Math.max(runWindow, coverWindow);

const bigEnough = averageBefore > 0 && body(0) >= bodyFactor * averageBefore && high[0] - low[0] >= minRangePoints;
const newHigh = high[0] >= highBefore;
const newLow = low[0] <= lowBefore;
const bullBar = close[0] > open[0];
const bearBar = close[0] < open[0];

// A doji breaks a run: it is a pause, not a give-back.
state.bearRun = bearBar ? (state.bearRun ?? 0) + 1 : 0;
state.bullRun = bullBar ? (state.bullRun ?? 0) + 1 : 0;

const topAnchor = bigEnough && newHigh && (!needDirection || bullBar);
const bottomAnchor = bigEnough && newLow && (!needDirection || bearBar);

// ------------------------------------------------------------------- state

// One armed force bar per side, with the rulers measured when it armed.
state.top ??= { armed: false, age: 0 };
state.bottom ??= { armed: false, age: 0 };
const top = state.top;
const bottom = state.bottom;

// Age first, test second, arm last: the force bar cannot fade itself.
for (const side of [top, bottom]) {
  if (side.armed) {
    side.age += 1;
    if (side.age > armWindow) side.armed = false;
  }
}

// ----------------------------------------------------------------- signals

const topKilled = invalidateBeyond && top.armed && close[0] < top.barLow;
const bottomKilled = invalidateBeyond && bottom.armed && close[0] > bottom.barHigh;

const sellRun = useRun && top.armed && top.age >= runLength && top.age <= runWindow && state.bearRun >= runLength &&
  top.runRange > 0 && (top.runHigh - close[0]) / top.runRange >= coverage;
const buyRun = useRun && bottom.armed && bottom.age >= runLength && bottom.age <= runWindow && state.bullRun >= runLength &&
  bottom.runRange > 0 && (close[0] - bottom.runLow) / bottom.runRange >= coverage;

// The overlap of this body with the force bar, as a share of the force bar.
const sellCover = useCover && top.armed && top.age <= coverWindow && bearBar && top.coverRange > 0 &&
  (Math.min(open[0], top.coverHigh) - Math.max(close[0], top.coverLow)) / top.coverRange >= coverFraction;
const buyCover = useCover && bottom.armed && bottom.age <= coverWindow && bullBar && bottom.coverRange > 0 &&
  (Math.min(close[0], bottom.coverHigh) - Math.max(open[0], bottom.coverLow)) / bottom.coverRange >= coverFraction;

const sellSignal = (sellRun || sellCover) && !topKilled;
const buySignal = (buyRun || buyCover) && !bottomKilled;
if (sellSignal || topKilled) top.armed = false;
if (buySignal || bottomKilled) bottom.armed = false;

function arm(side) {
  side.armed = true;
  side.age = 0;
  side.runHigh = runBodyOnly ? Math.max(open[0], close[0]) : high[0];
  side.runLow = runBodyOnly ? Math.min(open[0], close[0]) : low[0];
  side.runRange = side.runHigh - side.runLow;
  side.coverHigh = coverBodyOnly ? Math.max(open[0], close[0]) : high[0];
  side.coverLow = coverBodyOnly ? Math.min(open[0], close[0]) : low[0];
  side.coverRange = side.coverHigh - side.coverLow;
}
if (topAnchor) {
  arm(top);
  top.barLow = low[0];
}
if (bottomAnchor) {
  arm(bottom);
  bottom.barHigh = high[0];
}

// ------------------------------------------------------------------- marks

// Closed bars only: the forming bar's preview is rolled back.
plotshape(showTop && sellSignal && barstate.isconfirmed, "Exhaustion reversal: sell", {
  style: "triangledown",
  location: "abovebar",
  color: "#F23645",
});
plotshape(showBottom && buySignal && barstate.isconfirmed, "Exhaustion reversal: buy", {
  style: "triangleup",
  location: "belowbar",
  color: "#00897B",
});

let paint = NaN;
if (paintForce && topAnchor) paint = "#FF9800";
else if (paintForce && bottomAnchor) paint = "#2962FF";
barcolor(paint);
