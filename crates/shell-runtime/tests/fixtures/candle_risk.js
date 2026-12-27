// The stop is taken to be the extreme of the last candles: their low for a
// buy, their high for a sell. Two contracts may risk one distance each, a
// single one more; whoever adds stays inside the total of two.
lock("Candle risk", { bars: { "1m": 5 } }, (ask) => {
  if (ask.kind === "position_stop" || ask.kind === "order_stop") {
    return { warn: "a moved stop is not measured here" };
  }
  const buy = ask.side === "buy";
  const candles = ask.bars["1m"];
  if (ask.position.unknown) return { refuse: `cannot measure the risk, position not known: ${ask.position.unknown}` };

  // Contracts that only close the position risk nothing, unless something
  // else on its way may close them first.
  const held = Number(ask.position.quantity);
  const opposite = held > 0 && ask.position.side !== ask.side;
  let closes = 0;
  if (opposite && !ask.orders.unknown && !ask.closing.unknown && ask.closing === 0) {
    const ahead = ask.orders.filter((order) => order.side === ask.side).reduce((sum, order) => sum + Number(order.quantity), 0);
    closes = Math.min(Math.max(held - ahead, 0), Number(ask.quantity));
  }
  const opens = Number(ask.quantity) - closes;
  if (opens === 0) return;

  for (const [what, fact] of [["price", ask.price], ["orders", ask.orders], ["candles", candles]]) {
    if (fact.unknown) return { refuse: `cannot measure the risk, ${what} not known: ${fact.unknown}` };
  }

  const price = Number(ask.price);
  const stop = buy
    ? Math.min(...candles.map((candle) => Number(candle.low)))
    : Math.max(...candles.map((candle) => Number(candle.high)));
  const away = buy ? price - stop : stop - price;
  if (away <= 0) return { refuse: `the price is already past ${stop}, the stop of the last ${candles.length} candles` };

  let used = 0;
  if (held > 0 && !opposite) {
    if (ask.position.stops.unknown) return { refuse: `the stop of the open position is not known: ${ask.position.stops.unknown}` };
    const risk = riskOf(buy, Number(ask.position.entry), held, ask.position.stops);
    if (risk === null) return { refuse: "the open position has contracts without a stop" };
    used += risk;
  }
  const adding = ask.orders.filter((order) => order.side === ask.side);
  for (const order of adding) {
    if (order.price.unknown) return { refuse: `an order on its way has no known price: ${order.price.unknown}` };
    const risk = riskOf(buy, Number(order.price), Number(order.quantity), order.stops);
    if (risk === null) return { refuse: "a resting order has contracts without a stop" };
    used += risk;
  }

  const total = contracts * most;
  const alone = used === 0 && (held === 0 || opposite) && adding.length === 0;
  const fits = (quantity) => (alone && quantity === 1 ? away <= mostAlone : used + quantity * away <= total);
  for (let quantity = opens; quantity >= 1; quantity--) {
    if (!fits(quantity)) continue;
    if (quantity === opens) return;
    return { trim: closes + quantity, reason: `the stop is ${away} points away: sending ${closes + quantity} of ${ask.quantity}` };
  }
  if (alone) return { refuse: `risk too high: the stop is ${away} points away, over ${mostAlone} for a single contract` };
  return { refuse: `risk too high: the stop is ${away} points away and only ${Math.max(total - used, 0)} points are left of ${total}` };
});

// How many contracts at the full distance the total holds, not a cap on their
// number.
const contracts = input.int("Contracts in the total", 2, { min: 1 });
const most = input.float("Most points, each contract", 250, { min: 0 });
const mostAlone = input.float("Most points, a single contract", 400, { min: 0 });

// Points at risk, `null` when a contract has no stop. A stop past the entry
// risks nothing.
function riskOf(buy, entry, quantity, stops) {
  let covered = 0;
  let risk = 0;
  for (const stop of stops) {
    covered += Number(stop.quantity);
    risk += Number(stop.quantity) * Math.max(buy ? entry - stop.price : stop.price - entry, 0);
  }
  return covered < quantity ? null : risk;
}
