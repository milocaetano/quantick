// A lock: asked about one order, it answers nothing, `warn`, `trim` or
// `refuse`. The stop is taken to be the extreme of the last candles: their low
// for a buy, their high for a sell. A far one allows the smallest quantity the
// market trades, a farther one none. It looks at this order alone, not at what is held already.
// `ask` also has the position, the other orders, the local time and the day with each of its closes.
lock("Stop distance", { bars: { "1m": 5 } }, (ask) => {
  if (ask.kind === "position_stop" || ask.kind === "order_stop") return;
  const bars = ask.bars["1m"];
  if (bars.unknown) return { refuse: `the last candles are not known: ${bars.unknown}` };
  if (ask.price.unknown) return { refuse: `the price is not known: ${ask.price.unknown}` };

  // Prices and quantities are text: Number() before adding or comparing.
  const price = Number(ask.price);
  const distance = ask.side === "buy"
    ? price - Math.min(...bars.map((bar) => Number(bar.low)))
    : Math.max(...bars.map((bar) => Number(bar.high))) - price;
  // Rounded, as 0.3 - 0.1 is not exactly 0.2.
  const away = Number(distance.toFixed(8));

  if (away <= most) return;
  if (away > mostAlone) return { refuse: `risk too high: the stop is ${away} points away, over ${mostAlone}` };
  const least = ask.step.unknown ? 1 : Number(ask.step);
  if (Number(ask.quantity) <= least) return;
  return { trim: least, reason: `the stop is ${away} points away, over ${most}: only ${least} goes` };
});

const most = input.float("Most points", 40, { key: "most", unit: "pts", looser: "up", min: 0, max: 100000 });
const mostAlone = input.float("Most points, smallest quantity", 80, { key: "mostAlone", unit: "pts", looser: "up", min: 0, max: 100000 });
