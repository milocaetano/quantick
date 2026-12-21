// The contract a JavaScript indicator, alarm or strategy is written against:
// Pine's model, in plain JavaScript.
//
// The script is a body the host runs once per closed bar, oldest first, as
// Pine runs a script. It opens with `indicator()` or `strategy()`, declares
// its inputs with `input.*` and its plots with `plot()`; the first run, over
// an empty window, reads those declarations, so call them on every bar,
// outside any `if`. Any script may call `alert()`: an alarm is a script armed
// on the alarm form, not a kind of its own.
//
//   indicator("SMA", { overlay: true });
//   const length = input.int("Length", 20, { min: 1, max: 500 });
//   plot(ta.sma(close, length), "SMA");
//
// The sandbox has no clock, no randomness, no timers and no I/O; the body
// runs in strict mode. Each bar has a fixed work and memory budget. A script
// that throws, or calls something this file does not allow, stops with
// `CODE line N: why`; one that spends its budget stops with `JS_OUT_OF_FUEL`
// or `JS_OUT_OF_TIME`, which name no line. The chart keeps running.

type Side = "buy" | "sell";

/** A price or a quantity, exact: `"125430.5"`. */
type Decimal = string;

/** Opens an indicator: it draws, and its alerts ring. */
declare function indicator(title: string, options?: { overlay?: boolean }): void;

/**
 * Opens a strategy. Until `strategy.entry` lands, an `alert` with a side is
 * its entry intent: the host places it as the instance is armed (quantity,
 * stop and gain), through the trading lock and the simulator-only rule.
 */
declare function strategy(title: string, options?: { overlay?: boolean }): void;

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
 * Each input is a field of the script's edit form, titled `title`, and
 * returns the value the trader set; the default until they change it.
 */
declare const input: {
  int(title: string, defval: number, options?: { min?: number; max?: number }): number;
  float(title: string, defval: number, options?: { min?: number; max?: number }): number;
  bool(title: string, defval: boolean): boolean;
  string(title: string, defval: string): string;
};

/** Draws `value` on this bar as the line `title`; `NaN` draws nothing. */
declare function plot(value: number, title: string): void;

/** Rings with `message` on this bar, naming the side it calls. */
declare function alert(message: string, options: { side: Side }): void;

/**
 * Pine's helpers, pure over the window: no hidden state, so each is safe
 * inside an `if`. A `length` runs from 1 to 500. A helper is `NaN` while any
 * value it reads is `NaN`.
 */
declare const ta: {
  sma(source: Series, length: number): number;
  /**
   * Seeded with the SMA of the oldest `length` values of the window's newest
   * run of numbers. Pine seeds once, at the first bar of all history; this
   * equals Pine to display precision when `length` is well under 500.
   */
  ema(source: Series, length: number): number;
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
