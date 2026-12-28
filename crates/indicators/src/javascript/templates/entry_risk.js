// Limits an entry by the points it puts at risk. Its stop is taken to belong at
// the extreme of the last candles, their low for a buy and their high for a sell,
// or at its own stop where that is farther. Too far for the full number, fewer
// contracts go; too far for a few, none, and it asks for a pause. Whoever adds
// stays inside the total: what is held and resting counts to its stops. The stop
// of an entry that fills becomes the whole position's, so each contract counts to
// the farthest stop that may become its own. It limits points at risk, never the
// number of contracts: near the extreme many go. It moves no stop, and says
// nothing of one that is moved.
lock("Entry risk by recent candles", { bars: { "1m": 10, "2m": 10, "5m": 10 } }, (ask) => {
  if (ask.kind === "position_stop" || ask.kind === "order_stop") return;
  const buy = ask.side === "buy";
  const quantity = Number(ask.quantity);
  const position = ask.position;
  if (position.unknown) return { refuse: `the position is not known: ${position.unknown}` };
  const held = Number(position.quantity);
  const against = held > 0 && position.side !== ask.side;
  const orders = ask.orders.unknown ? [] : ask.orders.filter((order) => order.side === ask.side);

  // An order no larger than the position always goes, unless a close is on its
  // way already: quantick asks again once it has nothing left to close.
  const reduces = against && ask.closing === 0 ? Math.min(held, quantity) : 0;
  if (reduces === quantity) return;
  // A larger one that rests may find the position gone, and open with all of it.
  const rests = ask.kind === "reprice" || ask.price.unknown || ask.last.unknown || Number(ask.price) !== Number(ask.last);
  const closes = rests ? 0 : reduces;
  const opens = round(quantity - closes);
  const no = (why, question) => {
    if (reduces > 0) return { trim: reduces, reason: `${why}: only what closes goes` };
    return question ? { refuse: why, question } : { refuse: why };
  };

  if (![1, 2, 5].includes(minutes)) return no(`it reads candles of 1, 2 or 5 minutes, not of ${minutes}`);
  const candles = ask.bars[`${minutes}m`];
  for (const [what, fact] of [["price is", ask.price], ["resting orders are", ask.orders], ["last candles are", candles]]) {
    if (fact.unknown) return no(`the ${what} not known: ${fact.unknown}`);
  }
  // The forming candle is one of them, as on the chart.
  const last = candles.slice(0, count);
  const extreme = `the ${buy ? "low" : "high"} of the last ${many(count, "candle")}`;
  if (last.some((candle) => candle.gap)) return no(`${extreme} is not known: the feed lost data in them`);

  // Points from `from` to `to` on the losing side.
  const lost = (from, to) => round(buy ? from - to : to - from);
  const price = Number(ask.price);
  const stop = buy
    ? Math.min(...last.map((candle) => Number(candle.low)))
    : Math.max(...last.map((candle) => Number(candle.high)));
  const toCandles = lost(price, stop);
  const toOwn = Math.max(...ask.stops.map((own) => lost(price, own.price)));
  if (toCandles < 0 && (toOwn <= 0 || sum(ask.stops) < quantity)) {
    return no(`its price is already past ${stop}, ${extreme}: give it a stop of its own`);
  }
  const away = Math.max(toCandles, toOwn);
  const where = `${toOwn > toCandles ? "its own stop" : extreme} is ${away} points away`;

  // The stops that the entries on their way, this one too, may give the position.
  const coming = [...ask.stops, ...orders.flatMap((order) => order.stops)];
  // One with stops for a part of it may leave held contracts without theirs.
  if (ask.stops.length > 0 && sum(ask.stops) < quantity) coming.push({ price: stop });
  const farthest = (from, stops) => Math.max(0, ...stops.map((one) => lost(from, one.price)));
  // The points at risk to its stops, the nearest first; `null` when a contract has none.
  const risk = (from, size, stops) => {
    let bare = size;
    let points = 0;
    for (const one of [...stops].sort((a, b) => lost(from, a.price) - lost(from, b.price))) {
      const part = Math.min(bare, Number(one.quantity));
      points += part * Math.max(lost(from, one.price), farthest(from, coming));
      bare = round(bare - part);
    }
    return bare > 0 ? null : points;
  };
  let used = 0;
  let there = orders.flatMap((order) => order.stops);
  if (held > 0 && !against) {
    if (position.stops.unknown) return no(`the stop of the position is not known: ${position.stops.unknown}`);
    const own = risk(Number(position.entry), held, position.stops);
    if (own === null) return no("the position has contracts without a stop, so its risk is not known");
    used += own;
    there = [...there, ...position.stops];
  }
  for (const order of orders) {
    if (order.price.unknown) return no(`the price of an order on its way is not known: ${order.price.unknown}`);
    const own = risk(Number(order.price), Number(order.quantity), order.stops);
    if (own === null) return no("a resting order has contracts without a stop, so its risk is not known");
    used += own;
  }

  if (away > mostAlone) {
    return no(`risk too high: ${where}, over ${mostAlone}`, {
      id: "pause", text: `Pause for ${many(pause, "minute")}?`, seconds,
      yes: "Pause", no: "Not now", onYes: { pause },
    });
  }
  const total = round(full * most);
  const left = round(total - used);
  const few = away > most;
  const set = farthest(price, there);
  const each = Math.max(away, set);
  // Only a first entry of the few may go past the total.
  const first = orders.length === 0 && (held === 0 || against);
  const room = Math.max(left > 0 ? round(left / each) : 0, first ? alone : 0);
  const fits = Math.min(few ? alone : opens, room);
  if (opens <= fits) return;
  const step = ask.step.unknown ? 1 : Number(ask.step);
  const goes = round(Math.floor(round(fits / step)) * step);
  const why = few && alone <= room
    ? `${where}, over ${most}`
    : `${set > away ? `the stop already set is ${set} points away` : where}, with ${Math.max(left, 0)} of ${total} points left to risk`;
  if (!(goes > 0) || round(closes + goes) <= reduces) return no(`risk too high: ${why}`);
  return { trim: round(closes + goes), reason: `risk too high: ${why}` };
});

const count = input.int("Candles", 5, { key: "candles", unit: "candles", min: 1, max: 10, looser: "down", perAsset: true, hint: "How many candles the low or high is taken from, the forming one included." });
const minutes = input.int("Candle length", 1, { key: "minutes", unit: "min", min: 1, max: 5, looser: "down", perAsset: true, hint: "1, 2 or 5 minutes." });
const full = input.float("Contracts in the total", 2, { key: "full", unit: "contracts", min: 0, looser: "up", perAsset: true, hint: "Times the most points for each: the most points at risk in all, but for a first entry of the contracts allowed beyond. It is no cap on contracts." });
const most = input.float("Most points, each contract", 250, { key: "most", unit: "pts", min: 0, looser: "up", perAsset: true });
const alone = input.float("Contracts allowed beyond that", 1, { key: "alone", unit: "contracts", min: 0, looser: "up", perAsset: true, hint: "In one order. Adding is limited by the total." });
const mostAlone = input.float("Most points, those contracts", 400, { key: "mostAlone", unit: "pts", min: 0, looser: "up", perAsset: true, hint: "Farther than this no entry goes, and it asks for the pause." });
const pause = input.int("Pause", 15, { key: "pause", unit: "min", min: 1, max: 240, looser: "down", perAsset: true });
const seconds = input.int("Time to answer", 10, { key: "seconds", unit: "s", min: 3, max: 30, looser: "down", perAsset: true });

// 0.3 - 0.1 is not exactly 0.2.
function round(value) {
  return Number(value.toFixed(8));
}

function sum(parts) {
  return round(parts.reduce((all, part) => all + Number(part.quantity), 0));
}

function many(count, word) {
  return `${count} ${word}${count === 1 ? "" : "s"}`;
}
