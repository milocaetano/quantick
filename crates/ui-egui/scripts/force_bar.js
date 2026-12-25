// Force bar: paints the candles the tape had to work for. A bar wears at
// most one colour, in this order:
//
//   biggest     its range (high - low) is the widest of the last N bars.
//   exhaustion  its body is more than `factor` times the average body of
//               the bars before it.
//   force       its body is between the min and max multiples of the
//               average body, itself included.
//
// The first colour of each pair is the bullish bar (close >= open). No bar
// is painted before its averages have their window. The forming bar may
// change colour until it closes; a closed bar's colour never changes.
indicator("Force bar", { overlay: true });

const showForce = input.bool("1 Force: paint force bars", true);
const forceLength = input.int("1 Force: average body window (bars)", 20, { min: 1, max: 500 });
const forceMin = input.float("1 Force: min body (×average)", 1.5, { min: 0.1, max: 20.0, step: 0.1 });
const forceMax = input.float("1 Force: max body (×average)", 2.5, { min: 0.1, max: 20.0, step: 0.1 });
const forceBull = input.color("1 Force: bullish colour", "#FFFFFF");
const forceBear = input.color("1 Force: bearish colour", "#FDD835");

const showExhaustion = input.bool("2 Exhaustion: paint exhaustion bars", true);
const exhaustionLength = input.int("2 Exhaustion: average body window (bars)", 20, { min: 1, max: 499 });
const exhaustionFactor = input.float("2 Exhaustion: min body (×average)", 2.5, { min: 0.1, max: 20.0, step: 0.1 });
const exhaustionBull = input.color("2 Exhaustion: bullish colour", "#00BCD4");
const exhaustionBear = input.color("2 Exhaustion: bearish colour", "#9C27B0");

const showBiggest = input.bool("3 Biggest: paint the widest bar", true);
const biggestLength = input.int("3 Biggest: window (bars)", 20, { min: 2, max: 500 });
const biggestBull = input.color("3 Biggest: bullish colour", "#B2B5BE");
const biggestBear = input.color("3 Biggest: bearish colour", "#787880");

const body = (back) => Math.abs(close[back] - open[back]);

// The mean body of `length` bars from `from` back; NaN until they exist.
function averageBody(from, length) {
  let sum = 0;
  for (let back = from; back < from + length; back++) sum += body(back);
  return sum / length;
}

function widestRange(length) {
  let widest = -Infinity;
  for (let back = 0; back < length; back++) {
    const range = high[back] - low[back];
    if (Number.isNaN(range)) return NaN;
    widest = Math.max(widest, range);
  }
  return widest;
}

const average = averageBody(0, forceLength);
const averageBefore = averageBody(1, exhaustionLength);
// A min above the max is read the other way round, not as "never".
const forceLow = Math.min(forceMin, forceMax);
const forceHigh = Math.max(forceMin, forceMax);
const forceRatio = average > 0 ? body(0) / average : NaN;
const exhaustionRatio = averageBefore > 0 ? body(0) / averageBefore : NaN;

const isForce = showForce && forceRatio >= forceLow && forceRatio <= forceHigh;
const isExhaustion = showExhaustion && exhaustionRatio > exhaustionFactor;
// NaN until `biggestLength` bars exist, so the first bars are never the widest.
const isBiggest = showBiggest && high[0] - low[0] >= widestRange(biggestLength);
const bullish = close[0] >= open[0];

let paint = NaN;
if (isBiggest) paint = bullish ? biggestBull : biggestBear;
else if (isExhaustion) paint = bullish ? exhaustionBull : exhaustionBear;
else if (isForce) paint = bullish ? forceBull : forceBear;
barcolor(paint);
