// The contract a JavaScript alarm, strategy or indicator is written against.
//
// A script is three parts: `meta`, `params` and hooks. The host reads `meta`
// and `params` once, when the script is loaded, and refuses a script whose
// declarations this file does not allow. It then calls a hook with the facts
// the script declared and acts on what the hook returns. A hook has no side
// effects: it returns data.
//
// The sandbox has no clock, no randomness, no timers and no I/O. Time arrives
// in the facts, as market time in milliseconds since the Unix epoch. Prices
// and quantities are decimal strings, never numbers, so nothing rounds them.
// Each load and each hook call has a fixed work and memory budget; a script
// that spends it, throws, or returns something this file does not allow is
// disarmed with the reason, and the chart keeps running. An indicator that
// does shows the reason on its pane, as a Pine compile error does.

/** A price or a quantity, exact: `"125430.5"`. */
type Decimal = string;

type Side = "buy" | "sell";

interface Meta {
  /** An alarm rings; a strategy returns order intents. */
  kind: "alarm" | "strategy";
  /** The name the trader sees; the file name when absent. */
  title?: string;
  /** The facts every hook call receives beyond the time, params and state. */
  reads?: {
    /**
     * How many closed bars of the chart's own series, before the one being
     * judged, `onBar` receives as `bars`; 0 to 500. Other timeframes and
     * indicator values are not offered yet, and are refused.
     */
    bars?: number;
    /** Whether `position` arrives. */
    position?: boolean;
  };
  /**
   * `onTimer`'s period in milliseconds of market time. Required with
   * `onTimer`, refused without it.
   */
  timer?: { everyMs: number };
}

/** Any JSON object; each value is shown to the trader as written. */
type Params = Record<string, unknown>;

interface Bar {
  openTime: number;
  closeTime: number;
  open: Decimal;
  high: Decimal;
  low: Decimal;
  close: Decimal;
  buyVolume: Decimal;
  sellVolume: Decimal;
  trades: number;
  /** The footprint's point of control; on the judged bar only, when known. */
  poc?: Decimal;
}

/** The position this script's own orders opened. */
interface Position {
  side: Side | "flat";
  quantity: Decimal;
  entry: Decimal | null;
}

/** One fill of this script's own entry, or of the position it opened. */
interface Fill {
  side: Side;
  price: Decimal;
  quantity: Decimal;
  time: number;
  role: "entry" | "stop_loss" | "take_profit" | "close" | "reset";
}

/** What every hook receives. */
interface Facts<P extends Params, S> {
  /** Market time of what is being judged. */
  time: number;
  params: P;
  /** What the last hook returned as `state`; `null` until one does. */
  state: S | null;
  /** Present when `meta.reads.position` is true. */
  position?: Position;
}

interface BarFacts<P extends Params, S> extends Facts<P, S> {
  bar: Bar;
  /** The closed bars before `bar`, oldest first, at most `meta.reads.bars`. */
  bars: Bar[];
}

interface FillFacts<P extends Params, S> extends Facts<P, S> {
  fill: Fill;
}

/**
 * What a hook returns: nothing, or an object with any of these keys.
 * `state` replaces the state the next call receives.
 */
interface AlarmResult<S> {
  state?: S;
  /** Ring the alarm. Only an alarm returns it. */
  ring?: { side: Side; text: string };
}

interface StrategyResult<S> {
  state?: S;
  /**
   * Enter on `side`. The host places it as the instance is armed (quantity,
   * stop and gain), on the closed bar, through the trading lock and the
   * simulator-only rule. Only a strategy returns it. An intent for the side
   * the instance is not armed to hunt, on a bar outside its placement, or
   * while the account is not flat places nothing.
   */
  order?: { side: Side; text?: string };
}

type Result<S> = AlarmResult<S> | StrategyResult<S> | null | undefined;

declare const meta: Meta | IndicatorMeta;
declare const params: Params;

/** A bar of the chart's series closed. */
declare function onBar(facts: BarFacts<Params, unknown>): Result<unknown>;

/**
 * A boundary of `meta.timer.everyMs` passed in market time. Called as a bar
 * closes, at most once per bar and before `onBar`; the first bar only sets
 * the phase. Its intents are judged with that bar.
 */
declare function onTimer(facts: Facts<Params, unknown>): Result<unknown>;

/** One of this script's own fills. Its intents are judged with the next closed bar. */
declare function onFill(facts: FillFacts<Params, unknown>): Result<unknown>;

// Reserved for trading locks, which come next; never called yet:
//   onOrder(facts): judges an order before it reaches the account.
//   status(facts): what the lock tells the trader.

// An indicator: `meta.kind` is "indicator". It draws plots on the chart, the
// same way an imported Pine indicator does, and never rings or orders.

interface IndicatorMeta {
  kind: "indicator";
  /** The name the trader sees; the file name when absent. */
  title?: string;
  /** Draw over the price chart; `false`, the default, draws in a pane below. */
  overlay?: boolean;
  /** The plots' names, in legend order; one at least. */
  plots: string[];
}

/**
 * Each param becomes an input the trader can change: a whole number a
 * whole-number input, any other number a decimal one, a boolean a checkbox,
 * a string a text field. Other values are refused.
 */
type IndicatorParams = Record<string, number | boolean | string>;

interface IndicatorFacts<P extends IndicatorParams, S> {
  /** The bar's index in the series, from 0. */
  index: number;
  /** Market time the bar closed. */
  time: number;
  /** A closed bar, or the forming bar as it stands. */
  bar: Bar;
  /** The params as the trader set them. */
  params: P;
  /**
   * What the call for the closed bar before returned as `state`; `null` on
   * the first bar. What a call for the forming bar returns is discarded.
   */
  state: S | null;
}

interface IndicatorResult<S> {
  state?: S;
  /** A value per plot name; a missing or `null` value draws nothing there. */
  plots?: Record<string, number | null>;
}

/**
 * An indicator's only hook: once per closed bar, oldest first, and again for
 * the forming bar each time it changes.
 */
declare function onBar(
  facts: IndicatorFacts<IndicatorParams, unknown>,
): IndicatorResult<unknown> | null | undefined;
