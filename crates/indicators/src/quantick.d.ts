// The contract a JavaScript indicator, alarm or strategy is written against:
// Pine's model, in plain JavaScript.
//
// The script is a body the host runs once per closed bar, oldest first, as
// Pine runs a script. It opens with `indicator()` or `strategy()`, declares
// its inputs with `input.*` and its plots with `plot()`; the first run, over
// an empty window, reads those declarations, so call them on every bar,
// outside any `if`. Any script may call `alert()`: an alarm is a script armed
// on the alarm form, not a kind of its own. `lock()` is the one other kind: it
// runs over no bars and answers about one order, under a contract of its own.
//
//   indicator("SMA", { overlay: true });
//   const length = input.int("Length", 20, { min: 1, max: 500 });
//   plot(ta.sma(close, length), "SMA");

// Every kind of script.
//
// The sandbox has no clock, no randomness, no timers and no I/O; the body
// runs in strict mode. There is no `async`, `await` or `import`, and no `eval`
// or `Function`. Each bar, or each question to a lock, has a fixed work and
// memory budget. A script that throws, or calls something this file does not
// allow, stops with `CODE line N: why`; one that spends its budget stops with
// `JS_OUT_OF_FUEL` or `JS_OUT_OF_TIME`, which name no line. The chart keeps
// running.

type Side = "buy" | "sell";

/** A price or a quantity, exact: `"125430.5"`. */
type Decimal = string;

/** A colour, `"#RRGGBB"` or `"#RRGGBBAA"`. */
type Color = string;

/**
 * What only an input of a `lock()` also takes. `key`, 1 to 40 letters, digits,
 * `_` or `-`, is the name its value is kept and set under, so a new `title` or
 * place keeps the value; without one the title is that name. `hint` is a
 * sentence about it.
 */
type LockInput = { key?: string; hint?: string };
/**
 * Which way lets more orders through: `"up"` is a larger number, a later time or
 * `true`. While the lock counts, a change the other way starts at once, also on
 * a day with a trade; a change this way may wait for the next session date.
 * Without it, or for a text, every change counts as this way.
 */
type Looser = { looser?: "up" | "down" };
/** Written after the number, at most 12 characters: `"pts"`. */
type Unit = { unit?: string };

/**
 * Each input is a field of the script's edit form, titled `title`, and
 * returns the value the trader set; the default until they change it.
 */
declare const input: {
  int(title: string, defval: number, options?: { min?: number; max?: number } & LockInput & Looser & Unit): number;
  /** `step` is how far one drag moves the value. */
  float(title: string, defval: number, options?: { min?: number; max?: number; step?: number } & LockInput & Looser & Unit): number;
  bool(title: string, defval: boolean, options?: LockInput & Looser): boolean;
  string(title: string, defval: string, options?: LockInput): string;
  /**
   * A time of day, always `"HH:MM"`, such as `"09:30"`; any other text, `"9:30"`
   * too, is refused when it is set. It compares as text, in a lock with
   * `ask.clock`.
   */
  time(title: string, defval: string, options?: LockInput & Looser): string;
  /** The series the trader picks; `defval` names it. Not in a lock, which has none. */
  source(title: string, defval: SourceName): Series;
  /** Returns the colour as `"#RRGGBBAA"`. */
  color(title: string, defval: Color, options?: LockInput): Color;
};

// A script over bars.

/** Order-flow data a script reads only once it names it in `data`; `"events"` names `"book"` too. */
type DataKind = "footprint" | "prints" | "book" | "events";

/** What a new drawing does when its kind already holds 500: see `draw`. */
type AtLimit = "refuse" | "replace_oldest";

/** The options `indicator` and `strategy` read. */
type ScriptOptions = { overlay?: boolean; data?: DataKind[]; drawings?: AtLimit };

/**
 * Opens an indicator: it draws, and its alerts ring. `data` names the
 * order-flow data the script reads, such as `["footprint"]`; only what it
 * names is sent to it.
 */
declare function indicator(title: string, options?: ScriptOptions): void;

/**
 * Opens a strategy. `strategy.entry` is its entry intent: the host places it
 * as the instance is armed (quantity, stop and gain), through the trading
 * lock and the simulator-only rule, and `alert` only rings.
 *
 * In a `strategy()` whose code never names `strategy.entry` (comments and
 * strings do not count), an `alert` with a side is its entry intent, as it
 * was before `strategy.entry`.
 */
declare function strategy(title: string, options?: ScriptOptions): void;

/**
 * A series, newest first: `close[0]` is the current closed bar, `close[1]`
 * the one before, up to `close[499]`. `NaN` is Pine's `na`, as before the
 * first bar or on a brick that held no trade. Read-only.
 */
type Series = readonly number[];

declare const open: Series;
declare const high: Series;
declare const low: Series;
declare const close: Series;
/** Buy plus sell volume. */
declare const volume: Series;
declare const buyVolume: Series;
declare const sellVolume: Series;
declare const trades: Series;
/** Market time the bar opened, in milliseconds since the Unix epoch. */
declare const time: Series;
/** The footprint's point of control; `NaN` without one. */
declare const poc: Series;
/** Cumulative volume delta: buy less sell volume, summed from the first bar. */
declare const cvd: Series;

/**
 * The current bar's ladder, with `data: ["footprint"]`: the rows that
 * traded, lowest first, as parallel arrays. `price` is each row's lower edge
 * and `row` the width of one row. A bar has at most 512 rows; past that,
 * rows merge in pairs until they fit, and `aggregated` is true, as it is when
 * the chart's own ladder was widened. Past bars are not kept: keep what the
 * script needs in `state`. Reading it without naming it in `data` stops the
 * script.
 *
 * `null` when the bar has no ladder of its own; `footprintMissing` says why.
 * An armed alarm or strategy reads `null`, `"not_given"`, on every bar.
 */
declare const footprint: null | {
  readonly price: readonly number[];
  readonly buy: readonly number[];
  readonly sell: readonly number[];
  readonly trades: readonly number[];
  readonly row: number;
  readonly aggregated: boolean;
};

/**
 * Why `footprint` is `null`, else `null`:
 * - `"no_ladder"`: the bar has no ladder, as while footprints are off or for
 *   a venue's history candles;
 * - `"approximated"`: its only ladder is spread from its summary, which is
 *   never given;
 * - `"not_given"`: the bar has a ladder that did not reach this run, as in an
 *   armed alarm or strategy.
 */
declare const footprintMissing: null | "no_ladder" | "approximated" | "not_given";

/**
 * The current bar's trades, with `data: ["prints"]`, in time order (a tie in
 * arrival order), as parallel arrays: `time` in epoch milliseconds, `price`,
 * `size` and the aggressor's `side`. A bar sends at most 2,048 prints, the
 * first to arrive; past that, `truncated` is true. `total` always counts every
 * print in the bar. Past bars are not kept: keep what the script needs in
 * `state`. Reading it without naming it in `data` stops the script.
 *
 * `null` when the bar has no prints to give; `printsMissing` says why.
 * The chart keeps past prints only while a script reads them, so a script
 * added later reads `"not_given"` on older bars until the chart rebuilds.
 */
declare const prints: null | {
  readonly time: readonly number[];
  readonly price: readonly number[];
  readonly size: readonly number[];
  readonly side: readonly Side[];
  readonly total: number;
  readonly truncated: boolean;
};

/**
 * Why `prints` is `null`, else `null`:
 * - `"candle"`: the bar is a venue's history candle, or merged with one, so
 *   it holds prints the chart never saw;
 * - `"not_given"`: the bar's prints did not reach this run, as in an armed
 *   alarm or strategy.
 */
declare const printsMissing: null | "candle" | "not_given";

/**
 * With `data: ["prints"]`: `true` when the feed lost data in the time the
 * bar answers for, after the print that closed the bar before it through
 * the print that closed this one (a time bar's is the next bar's first), so
 * its prints and volume are incomplete. A gap the feed reports late re-runs
 * the bars it touches. `null` where that is not known: a venue candle, or a
 * bar older than the gaps the chart still remembers (the newest 32) that none
 * of them touches.
 * Never `false` for an unknown bar.
 */
declare const gap: boolean | null;

/**
 * What book data there is for the bar; `book.final` says separately whether
 * it can still change:
 * - `"observed"`: synced, the book changed inside the bar, no gap;
 * - `"held"`: synced, but no change inside the bar: the values are the book
 *   as of `observedAt`, before the open, `heldMs` before the close;
 * - `"gap"`: the book lost data inside the bar (`gaps` says why): no values;
 * - `"evicted"`: recorded once, but retention or a memory cap removed it;
 * - `"unrecorded"`: before the book began, as every bar before a restart;
 * - `"none"`: this feed has no book, as a replay;
 * - `"pending"`: the forming bar, or a bar whose facts did not reach this run.
 */
type BookState = "observed" | "held" | "gap" | "evicted" | "unrecorded" | "none" | "pending";

/**
 * The book in the bar's price range at one instant, as price buckets (each
 * `price` is a bucket's lower edge, `bucket` wide): bids best first, asks
 * best first. Every bucket whose lower edge lies in `[from, to)` is listed or
 * holds nothing.
 */
type BookLevels = {
  readonly bids: readonly { readonly price: number; readonly size: number }[];
  readonly asks: readonly { readonly price: number; readonly size: number }[];
  readonly from: number;
  readonly to: number;
  readonly bucket: number;
};

/**
 * One entry of `book.events`. `tied` is `true` when the other stream has an
 * event in the same millisecond: which came first is not known.
 *
 * A `"depth_change"` is a price bucket's new total: `price` is the bucket's
 * lower edge, `size` is 0 only when the book reported it empty, and `null`
 * with `leftView: true` when it slid out of a ladder that shows a limited
 * number of levels, so what rests there is not known. In such a ladder a size
 * can also appear only because its level came into view.
 */
type BookEvent =
  | {
      readonly time: number;
      readonly stream: "trade";
      readonly id: number;
      readonly price: number;
      readonly size: number;
      readonly side: Side;
      readonly tied: boolean;
    }
  | {
      readonly time: number;
      readonly stream: "depth_change";
      readonly price: number;
      readonly size: number | null;
      readonly side: "bid" | "ask";
      readonly leftView: boolean;
      readonly tied: boolean;
    };

/**
 * The bar's trades and recorded depth changes one by one, in its price range,
 * with `data: ["events"]`.
 *
 * - **By time, never market order.** The two streams share no sequence
 *   number, and some venues' depth is stamped on arrival. In one millisecond
 *   trades come first, by id, then depth by side and price: a fixed order, not
 *   what happened first.
 * - **Not every book update.** A bucket (`bucket` wide) is listed when its
 *   total appears, vanishes or moves by more than `precision`, a fraction of
 *   the larger, since its last listed size. Smaller moves are not recorded.
 *   A bucket that empties and refills in one millisecond does not list the
 *   emptying, nor the refill where that is the size it had.
 * - **Changes only.** The book at the open is `book.open`, which already holds
 *   what changed in the open's own millisecond: such a change is not listed,
 *   but still makes that millisecond's trades `tied`.
 * - **Between two bars.** A bar ends at its last print: a depth change between
 *   it and the next bar's first print is in neither list, and only its net
 *   effect shows in the next `book.open`.
 * - **By time stamp.** Two bars that share a millisecond may both list a trade
 *   of that millisecond.
 * - At most 4,096 entries, the first by time; past that, `truncated` is true:
 *   on a busy bar the list covers only its start.
 * - The list is this call's own copy and not frozen: sort `[...list]`. Keep the
 *   numbers you need in `state`, not the list: some 3,000 entries there can
 *   spend the script's memory.
 */
type BookEvents = {
  readonly order: "by_time";
  readonly truncated: boolean;
  readonly bucket: number;
  readonly precision: number;
  readonly list: readonly BookEvent[];
};

/**
 * The book facts of the current bar's time span, with `data: ["book"]`, read
 * from the book's own history by event time. Never `null`: values the state
 * cannot give are `null`, never 0. A closed bar waits for its facts to be
 * final, at most about a second of market time; `final: false` then says a
 * rebuild may read them differently. At most 32 levels a side and 512 drops,
 * each cut flagged.
 *
 * `drops` are falls in displayed depth, never "cancel" or "fill": `evidence`
 * is `"with_trades"` or `"depth_only"` only where prints were recorded near
 * the drop, else `"unknown"`. `gaps` lists the holes touching the bar.
 * `sizeAt` sums the buckets in `[price, price + width)` and answers `null`
 * when the book is not known, the range leaves `[from, to)`, or either end
 * splits a bucket.
 */
declare const book: {
  readonly state: BookState;
  readonly final: boolean;
  readonly observedAt: number | null;
  readonly heldMs: number | null;
  /** How far a size may be from the live book, as a fraction of the larger; `null` unless observed or held. */
  readonly precision: number | null;
  readonly open: BookLevels | null;
  readonly close: BookLevels | null;
  readonly gaps: readonly {
    readonly from: number;
    readonly to: number | null;
    readonly reason: "lost_event" | "disconnect" | "snapshot" | "worker_down" | "prints_off";
  }[];
  readonly drops: null | readonly {
    readonly time: number;
    readonly price: number;
    readonly side: "bid" | "ask";
    readonly before: number;
    readonly after: number;
    readonly evidence: "depth_only" | "with_trades" | "unknown";
  }[];
  readonly levelsTruncated: boolean;
  readonly dropsTruncated: boolean;
  /**
   * `null` unless `data` names `"events"` and both streams were recorded for
   * the whole bar, and on the declaring run; `eventsMissing` says why. An empty
   * `list` means both were recorded and nothing changed. So guard it:
   *
   *   for (const event of book.events?.list ?? []) { ... }
   *
   * On the forming bar it is what had arrived by the preview before, and it is
   * provisional: the closed bar reads its own whole list.
   */
  readonly events: BookEvents | null;
  /**
   * Why `events` is `null`; `null` when there is a list. A bar the trade
   * feed lost data in reads `"trades_lost"` before any other reason, except
   * where the feed has no book or the chart has dropped the bar's facts.
   *
   * - `"not_named"`: `data` does not name `"events"`, or this is the declaring
   *   run;
   * - `"trades_lost"`: the trade feed lost data in the time the bar answers
   *   for, so trades are missing; a loss the feed does not report cannot be
   *   seen here;
   * - `"trades_unknown"`: whether trades were lost is not known: a venue
   *   candle, or a bar older than the feed gaps the chart still remembers;
   * - `"prints_off"`: trades were not recorded for the whole bar;
   * - `"pending"`: the events had not arrived for the whole bar, or on the
   *   forming bar none had yet; an armed alarm or strategy reads it on every
   *   bar, and a forming bar does on a feed with no book;
   * - `"evicted"`: also where the chart kept the bar's book but not its events;
   * - else the book has no whole record of the bar, as `BookState` says.
   */
  readonly eventsMissing:
    | null
    | "not_named"
    | "trades_lost"
    | "trades_unknown"
    | "prints_off"
    | "pending"
    | "gap"
    | "evicted"
    | "unrecorded"
    | "none";
  sizeAt(when: "open" | "close", price: number, width: number, side: "bid" | "ask"): number | null;
};

/** What `input.source` can name; `delta` is buy less sell volume. */
type SourceName =
  | "open" | "high" | "low" | "close" | "hl2" | "hlc3" | "ohlc4" | "hlcc4"
  | "volume" | "delta" | "buy_volume" | "sell_volume" | "trade_count" | "cvd";

/**
 * What the script keeps across bars, as Pine's `var`: `{}` on the first bar,
 * then what the last bar left. It must stay JSON.
 */
declare let state: any;

/** The position this script's own orders opened; flat on the chart. */
declare const position: {
  readonly side: Side | "flat";
  readonly quantity: Decimal;
  readonly entry: Decimal | null;
};

/** This script's own fills since the bar before, oldest first. */
declare const fills: readonly {
  readonly side: Side;
  readonly price: Decimal;
  readonly quantity: Decimal;
  readonly time: number;
  readonly role: "entry" | "stop_loss" | "take_profit" | "close" | "reset";
}[];

/**
 * Draws `value` on this bar as the plot `title`; `NaN` draws nothing. The
 * options are read on the first run: the colour (else the palette's), the
 * width in points (1.5 by default) and `"line"` or `"histogram"`.
 */
declare function plot(
  value: number,
  title: string,
  options?: { color?: Color; linewidth?: number; style?: "line" | "histogram" },
): void;

/** Draws a marker above or below each bar where `condition` holds. */
declare function plotshape(
  condition: boolean,
  title: string,
  options?: {
    style?: "triangleup" | "triangledown";
    location?: "abovebar" | "belowbar";
    color?: Color;
  },
): void;

/** Paints this bar's candle; `NaN` leaves the chart's colours. The last call wins. */
declare function barcolor(color: Color | number): void;

/** `isconfirmed` is false while the forming bar is previewed, true on a closed bar. */
declare const barstate: { readonly isconfirmed: boolean };

/** Where a drawing shows: the candle side, the right-hand tape, or both. */
type Area = "trail" | "tape" | "both";

/**
 * A point of a drawing: a price at an instant in milliseconds, which lands
 * on the bar open at that instant, or at a bar, `barsAgo` 0 to 499 back.
 * The bar is fixed when the call is made. A point at a `NaN` price or time,
 * or before the 500 bars the script sees, is refused.
 */
type Point = ({ time: number } | { barsAgo: number }) & { price: number };

/**
 * Drawings the host keeps by key across bars, at prices and bars, never at
 * pixels; sizes are in points. Drawing a key again updates it where it
 * stands; `area` is `"trail"` unless named. On the forming bar a drawing
 * lasts until the next preview, as plots do. Shapes only, no images.
 *
 * `line`, `box`, `text` and `circle` return `false` when refused, and every refusal is
 * counted in `status` and on the chart: past 64 calls on one bar, a text
 * longer than 200 UTF-16 units (an emoji counts 2), a point that is refused (see `Point`), or a
 * new key when its kind already holds 500. With `drawings: "replace_oldest"`
 * in `indicator()`, that last one removes the kind's oldest drawing instead,
 * counted apart in `status.replaced`. A key is a string of 1 to 64 characters.
 *
 * Drawings on the tape are kept but not shown yet.
 */
declare const draw: {
  line(key: string, spec: {
    area?: Area; from: Point; to: Point; color?: Color;
    /** 0.5 to 10, 1 by default. */
    width?: number; dashed?: boolean;
  }): boolean;
  box(key: string, spec: { area?: Area; from: Point; to: Point; border?: Color; fill?: Color }): boolean;
  text(key: string, spec: {
    area?: Area; at: Point; text: string; color?: Color;
    size?: "small" | "normal" | "large";
    /** Where the text sits against `at`, `"center"` by default. */
    anchor?: "above" | "below" | "center";
  }): boolean;
  circle(key: string, spec: {
    area?: Area; at: Point;
    /** 1 to 50, 4 by default. */
    radius?: number; color?: Color;
    /** True by default; false draws the outline only. */
    filled?: boolean;
  }): boolean;
  remove(key: string): void;
  clear(): void;
  /**
   * Drawings kept, of every kind; `limit`, the most of one kind; every
   * refusal since the first bar; and every drawing `"replace_oldest"`
   * removed to make room since the first bar.
   */
  readonly status: {
    readonly kept: number; readonly limit: number; readonly refused: number; readonly replaced: number;
  };
};

/** Rings with `message` on this bar, naming the side it calls. */
declare function alert(message: string, options: { side: Side }): void;

declare namespace strategy {
  /**
   * Calls an entry on `side` on this bar, in a `strategy()` alone. The entry
   * is also the bar's signal: an armed instance rings it with `message`, so
   * no `alert` is needed for it.
   *
   * `stop` and `gain` may state the protective distances, in price, from this
   * bar's close, such as `{ stop: 2 * (high[0] - low[0]) }`. They are kept to
   * 8 decimal places and the one left out places no leg. A stop or gain set on
   * the armed instance wins over both: these count only while the instance has
   * neither. A `stop` or `gain` that is written and is not a number from 1e-8
   * to 1e12, `undefined` too, places no order; the signal still rings. The
   * first entry of the side on a bar is the one read.
   */
  function entry(side: Side, options?: { message?: string; stop?: number; gain?: number }): void;
}

/**
 * Pine's helpers. A `length` runs from 1 to 500. A window helper is `NaN`
 * while any value it reads is `NaN`, and reads only the window, so it is safe
 * inside an `if`. A length longer than its source stops the script:
 * `high.slice(1)` holds 499 bars.
 *
 * `ema`, `rsi`, `atr` and `macd` are recursive, as in Pine: each carries its
 * value from the first bar, seeded with the SMA of the first `length`
 * numbers, and a `NaN` input gives `NaN` and keeps the value. So call each on
 * every bar, outside any `if`, in the same order: a bar that calls them
 * otherwise stops the script. Their `source` is a series or a number.
 *
 * An armed alarm or strategy first runs every closed bar the chart shows, so
 * these values and `cvd` read as the chart's copy does. Older history loaded
 * after the arm reaches only the chart's copy.
 */
declare const ta: {
  sma(source: Series, length: number): number;
  /** Population standard deviation. */
  stdev(source: Series, length: number): number;
  ema(source: Series | number, length: number): number;
  rsi(source: Series | number, length: number): number;
  /** Wilder-smoothed true range; the first bar's is its high less its low. */
  atr(length: number): number;
  /** `[line, signal, histogram]`. */
  macd(source: Series | number, fast: number, slow: number, signal: number): [number, number, number];
  highest(source: Series, length: number): number;
  lowest(source: Series, length: number): number;
  /**
   * `a` crossed above `b` on this bar. Each is a series or a number; to cross
   * a value the script computes, keep its last value in `state` and pass
   * `[now, before]`.
   */
  crossover(a: Series | number, b: Series | number): boolean;
  crossunder(a: Series | number, b: Series | number): boolean;
  /** `source[0] - source[length]`; `length` 1 to 499, 1 by default. */
  change(source: Series, length?: number): number;
};

// A lock.

/**
 * A lock: a script asked about one order before it is sent.
 *
 *   lock("Stop too far", { bars: { "1m": 5 } }, (ask) => {
 *     const bars = ask.bars["1m"];
 *     if (bars.unknown) return { refuse: "the last bars are not known: " + bars.unknown };
 *     if (ask.price.unknown) return { refuse: "the price is not known: " + ask.price.unknown };
 *     const low = Math.min(...bars.map((bar) => Number(bar.low)));
 *     if (ask.side === "buy" && ask.price - low > most) return { refuse: "the low is too far" };
 *   });
 *   const most = input.float("Most points", 250);
 *
 * Loading reads the title (at most 200 characters), the inputs and `bars`, and
 * does not call `answer`; each question then calls it once. It keeps nothing between questions: the
 * script starts afresh for each, so the same question gives the same answer.
 * A lock reads its question and its `input.*` only. It has no series, state,
 * position, fills, plots, drawings, alerts or `barstate`, no `input.source()`,
 * and no `ta.ema`, `ta.rsi`, `ta.atr` or `ta.macd`; `ta.sma`, `ta.stdev`,
 * `ta.highest` and `ta.lowest` take a list of numbers and a length.
 *
 * It answers nothing, or exactly one of the shapes in `LockAnswer`. Anything
 * else is a fault, not an answer: another shape, a list, `null`, a
 * sentence without a letter or a digit, or a `trim` that is not above zero, is more than `ask.quantity` or,
 * where `ask.step` is known, is not a whole number of it. A sentence is cut at
 * 200 characters. Always write `return { ... }`: `(ask) => { refuse: "no" }`
 * and a `return` alone on its line are JavaScript for answering nothing.
 *
 * **Before any order.** With `{ standing: true }` the same function is also asked
 * `ask.kind === "standing"`: does it stand against any new entry now? A lock that
 * counts (`trade.lock.script.count`) and answers `{ refuse }` then has the entry
 * buttons of the chart in view held and says why there; `{ warn }` is said on
 * them. Leave `standing` out when the rule needs an order to answer. There is no
 * order in that question, so reading `side`, `quantity`, `price` or `stops` stops
 * the lock, and `{ trim }` is a fault. It is only a hint: a fault or a late answer
 * holds no button, and every order is still asked about. It is asked again when a
 * field of `ask` it read changed, at most once a second, and once a minute while
 * it ends on `JS_OUT_OF_FUEL`. A rule on entries alone leaves out the two kinds of
 * moved stop, not every kind but `"entry"`:
 *
 *   if (ask.kind === "position_stop" || ask.kind === "order_stop") return;
 *
 * **Decimals.** Every price and quantity is exact decimal text. `-`, `*` and
 * `/` read it as a number, and so does comparing it with a number. Turn it
 * into one with `Number()` before `+`, which joins texts (`"1" + "1"` is
 * `"11"`), and before comparing two of them, which goes letter by letter
 * (`"99" > "100"`). Numbers round as JavaScript's do: `0.3 - 0.1` is not
 * exactly `0.2`.
 *
 * **Facts that are not known.** Any field typed `Known<T>` may be
 * `{ unknown: "why" }` instead, never 0 or an empty list: check `.unknown`
 * first. Calculating with it, or reading a field or an item of it, stops the
 * lock with a sentence that names it, which is a fault; a `try` hides it. What
 * only compares, counts or asks for the kind of value cannot stop it: `===`,
 * `==` between two facts, `switch`, `includes`, a `Set`, `typeof`,
 * `Array.isArray`, `Number.isFinite` and the like, `Object.keys`,
 * `JSON.stringify` with a list of names, `new Array(fact)`, `flat`, which keeps
 * an unknown list as one item, and `if (fact)`. Do not decide with those alone.
 *
 * **Names it does not have.** Reading a field that `ask`, or a part of it,
 * does not have stops the lock too, naming the nearest one it has: a misspelt
 * name never reads as nothing to say. So does a name that no text, number or
 * boolean has, such as `ask.price.value`, also on one the script made itself.
 * `"name" in ask` asks without reading; an item before the first or past the
 * last of a known list is `undefined`; and `.unknown` may be read on any of
 * them. An object the script builds is its own: `({ ...ask }).nme` is
 * `undefined`.
 *
 * **Checking one.** `script.check` asks it sample questions with its inputs at
 * their defaults: a new order, a moved order, and a stop moved away or taken
 * off, buy and sell, flat and holding; a new order on a day with no close, up,
 * down, and back up after a loss, around noon and midnight; then a new order
 * and the position's moved stop with one fact not known at a time (of the
 * timeframes, the first 8). It answers what the lock said to each, and which
 * facts stop it when they are not known. A lock that throws by itself over such
 * a fact should put its `.unknown` in the message, or the check takes it for an
 * error. The figures are made up, 2 contracts in steps of 1: it shows that the lock answers, not
 * that its rule is right, and a line no sample reaches is not checked. A trim
 * to a part of a contract is a fault there, so take it from `ask.step` when known.
 */
declare function lock(
  title: string,
  reads: { bars?: { readonly [timeframe: string]: number }; standing?: boolean },
  answer: (ask: Ask) => LockAnswer,
): void;

/**
 * The lock in one line, shown beside it with the values it has: `{key}` stands
 * for the input of that name. After `lock()`.
 *
 *   summary("No entry after {losses} losses in a row");
 */
declare function summary(text: string): void;

/**
 * `meter: [now, of]` may go beside any answer, or alone: how far the rule is
 * from holding, shown from the answer without an order.
 * `trim` is the quantity to send in place of the one asked, a number or
 * decimal text, not how much to cut. `reason`, `warn` and `refuse` are what the
 * trader reads, on a strip at the top of the chart that sent the order.
 */
type LockAnswer =
  | void
  | ((
      | {}
      | { warn: string; question?: Question }
      | { trim: number | Decimal; reason: string }
      | { refuse: string; question?: Question }
    ) & { meter?: [number, number] });

/**
 * One question with two buttons, on the strip below the sentence beside it. The
 * order is already decided and neither button sends it. Left alone, the question
 * goes and changes nothing, as a no does; `ask.answers` tells the two apart.
 *
 *   return {
 *     refuse: "three losses in a row",
 *     question: { id: "pause", text: "Pause for 15 minutes?", seconds: 10,
 *       yes: "Pause", no: "Not now", onYes: { pause: 15 } },
 *   };
 *
 * A yes only takes something away: `pause`, no new entries for that many minutes,
 * 1 to 240, or `lockDay`, none until the next session date. Both hold on the
 * account the chart trades, for this market's asset, and stand after a restart;
 * closing and reducing still go, and nothing ends them sooner. A pause ends with the day too, and runs on the market's time while a
 * recording plays.
 *
 * It is asked when its lock counts and its sentence is the one shown: of several
 * locks that refuse, the first one's; of several that warn, the first that asks.
 * On one chart one question stands at a time, and the same `id` of the same lock
 * is asked at most once a minute; one not asked leaves no answer. Asked before any order
 * (`"standing"`) or about a strategy's order, it is left out. All six fields are
 * needed, and a wrong one is a fault, not an answer.
 */
type Question = {
  /** The script's own name for it, at most 40 characters: `ask.answers` has it. */
  id: string;
  /** At most 200 characters. */
  text: string;
  /** How long it stands: a whole number, 3 to 30. */
  seconds: number;
  /** The two buttons, at most 24 characters each. */
  yes: string;
  no: string;
  onYes: { pause: number } | { lockDay: true };
};

/** A fact, or why it is not known. A known one has no `unknown`. */
type Known<T> = (T & { readonly unknown?: undefined }) | { readonly unknown: string };

/** The contracts one stop closes, and where. */
type Stop = { readonly quantity: Decimal; readonly price: Decimal };

type LockBar = {
  readonly time: number;
  readonly open: Decimal;
  readonly high: Decimal;
  readonly low: Decimal;
  readonly close: Decimal;
  readonly volume: Decimal;
  readonly buyVolume: Decimal;
  readonly sellVolume: Decimal;
  /** Not closed yet: the first of the list, when there is one. */
  readonly forming: boolean;
  /** The feed lost data inside it, so its range may be too small. */
  readonly gap: boolean;
};

/** One close, and how the day stood from it until the next one. */
type DayClose = {
  /** The local time it was counted at, written as `ask.clock` is. */
  readonly time: string;
  /**
   * The latest local time told before the next close; of the last one, until
   * now. Setting the clock back does not lower it.
   */
  readonly until: string;
  /** What this close alone added, in the units of `day.result`. */
  readonly result: Decimal;
  /** The day's result right after it. */
  readonly dayResult: Decimal;
  /**
   * What the position this close was of had made by then: all its closed parts
   * together. A part closed at a loss reads as a loss while the rest of the
   * position is still open.
   */
  readonly positionResult: Decimal;
};

/** One order about to be sent, read-only. */
type Ask = {
  /**
   * `"entry"`: a new order. `"reprice"`: a resting order given another price, or
   * an exit still resting once the position it reduced is gone, cancelled if
   * refused. `"position_stop"` and `"order_stop"`: the stop of the open position,
   * or of a resting order, moved away or taken off; these cannot be trimmed.
   * `"order_stop"` can also be a first stop farther than the one its fill would
   * replace. Not every move is asked about: `trade.lock.script.count` says which
   * are not. `"standing"`: no order yet, only for a lock with `standing: true`.
   */
  readonly kind: "entry" | "reprice" | "position_stop" | "order_stop" | "standing";
  readonly symbol: string;
  readonly side: Side;
  readonly quantity: Decimal;
  /** The smallest quantity step this market trades. */
  readonly step: Known<Decimal>;
  /** The order's price; the last one for a market order; the entry for the position's stop. */
  readonly price: Known<Decimal>;
  /** The stops asked for with it; empty is none. */
  readonly stops: readonly Stop[];
  readonly last: Known<Decimal>;
  /** Market time of `last`, in epoch milliseconds. */
  readonly time: Known<number>;
  /**
   * The local time of day, `"HH:MM"` in the app's time zone, told by quantick:
   * the one its own cutoff goes by. It compares as text: `ask.clock >= "12:00"`.
   */
  readonly clock: Known<string>;
  /**
   * The open position; `side` is `"flat"` without one, and also for an order that
   * fills only while flat, as a strategy's may, against the position open now. Its
   * stop may close it before another opposite order fills, a market one too: one
   * larger than it then opens with all of it.
   */
  readonly position: Known<{
    readonly side: Side | "flat";
    readonly quantity: Decimal;
    /** The average entry price; `null` when flat. */
    readonly entry: Decimal | null;
    /** The stops as they stand now; empty is known to have none. */
    readonly stops: Known<readonly Stop[]>;
  }>;
  /** The other entries resting or on their way, never the one asked about. */
  readonly orders: Known<readonly {
    readonly side: Side;
    readonly quantity: Decimal;
    readonly price: Known<Decimal>;
    readonly stops: readonly Stop[];
  }[]>;
  /** How many closes, or other actions that may change the position, are on their way. */
  readonly closing: Known<number>;
  /**
   * The trading day so far of this account and asset, `date` its session date:
   * closed trades only, never the open position, in points times contracts
   * before fees. `lost` is the losing closes as a positive sum, `best` the
   * highest `result` has been, 0 before any gain. On a demo or real account
   * these are the closes quantick counted for it today: one made while quantick
   * was not running may be missing.
   */
  readonly day: Known<{
    readonly date: string;
    readonly result: Decimal;
    readonly lost: Decimal;
    readonly best: Decimal;
    readonly losingStreak: number;
    /**
     * Every close of the day, oldest first, a part of a position one too. Not
     * known while one may be missing, or over 200. Whether the day was
     * negative at any moment since 12:00:
     * `closes.some((c) => c.until >= "12:00" && Number(c.dayResult) < 0)`.
     */
    readonly closes: Known<readonly DayClose[]>;
  }>;
  /**
   * The day's closed money on every asset of the same money: real accounts
   * together, demo together, the simulator alone, a recording's own day apart.
   * `closed` is in `currency`, the one of this symbol; `others` names the other
   * currencies with a close today, which are not in it. Closed trades only,
   * before fees: an open position counts when it closes, and `ask.position`
   * tells this asset's. Closes made while quantick was not running may be
   * missing.
   */
  readonly money: Known<{
    readonly currency: string;
    readonly closed: Known<Decimal>;
    readonly others: readonly string[];
  }>;
  /**
   * What the trader answered this lock's own questions on `day.date`, oldest first,
   * since quantick started: the last 20. `"none"` is no answer in time. `time` is
   * written as `clock` is. Not to ask again after a no:
   * `ask.answers.some((a) => a.id === "pause" && a.answer === "no")`.
   */
  readonly answers: readonly {
    readonly id: string;
    readonly answer: "yes" | "no" | "none";
    readonly time: string;
  }[];
  /**
   * Each timeframe named in `bars`, with exactly as many bars as asked, newest
   * first, the forming one included. While there are fewer it is not known.
   * All timeframes together hold at most 500 bars. Reading one not named stops the lock.
   */
  readonly bars: { readonly [timeframe: string]: Known<readonly LockBar[]> };
};
