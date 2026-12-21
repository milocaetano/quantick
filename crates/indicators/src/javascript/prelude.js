// The host prelude every JavaScript script runs on: Pine's names in plain
// JavaScript. `javascript.rs` loads it after the script's body, which it wraps
// in `__quantickBody`, and calls `__quantickDeclare` once, then
// `__quantickRun` with the bars to commit. The contract is `quantick.d.ts`.

const __WINDOW = 500;

var open, high, low, close, volume, buyVolume, sellVolume, trades, time, poc;
var state = {};
var position = { side: "flat", quantity: "0", entry: null };
var fills = [];

let __declaring = false;
let __declared = null;
let __inputs = [];
let __values = {};
let __plots = [];
let __row = [];
let __alerts = [];

function __fail(message) {
  throw new TypeError(message);
}

function __empty() {
  return new Array(__WINDOW).fill(NaN);
}

function __clearSeries() {
  open = __empty();
  high = __empty();
  low = __empty();
  close = __empty();
  volume = __empty();
  buyVolume = __empty();
  sellVolume = __empty();
  trades = __empty();
  time = __empty();
  poc = __empty();
}

function __series() {
  return [open, high, low, close, volume, buyVolume, sellVolume, trades, time, poc];
}

// Makes `row` the newest bar of every series; returns the values that fell
// off the window's far end.
function __push(row) {
  const series = __series();
  const dropped = [];
  for (let i = 0; i < series.length; i++) {
    series[i].unshift(row[i] === null ? NaN : row[i]);
    dropped.push(series[i].pop());
  }
  return dropped;
}

function __unpush(dropped) {
  const series = __series();
  for (let i = 0; i < series.length; i++) {
    series[i].shift();
    series[i].push(dropped[i]);
  }
}

function __options(call, options, allowed) {
  if (options === undefined) return {};
  if (options === null || typeof options !== "object" || Array.isArray(options)) {
    __fail(call + ": the options must be an object");
  }
  for (const key of Object.keys(options)) {
    if (!allowed.includes(key)) __fail(call + ": `" + key + "` is not an option; use " + allowed.join(", "));
  }
  return options;
}

function __first(call) {
  if (__declaring && __declared === null) {
    __fail(call + " comes after indicator() or strategy(), which opens the script");
  }
}

function __declare(kind, title, options) {
  if (!__declaring) return;
  if (__declared !== null) __fail(kind + "(): a script declares itself once");
  if (typeof title !== "string" || title === "") __fail(kind + '("Title"): the title must be a non-empty string');
  const { overlay = false } = __options(kind + "()", options, ["overlay"]);
  if (typeof overlay !== "boolean") __fail(kind + "(): overlay must be true or false");
  __declared = { kind, title, overlay };
}

function indicator(title, options) {
  __declare("indicator", title, options);
}

function strategy(title, options) {
  __declare("strategy", title, options);
}

function __input(type, title, defval, options, valid, what) {
  const call = "input." + type + '("' + title + '")';
  if (!__declaring) {
    if (!(title in __values)) {
      __fail(call + " was not declared on the first run: declare inputs at the top of the script, outside any if");
    }
    return __values[title];
  }
  __first("input." + type + "()");
  if (typeof title !== "string" || title === "") __fail("input." + type + "(title, default): the title must be a non-empty string");
  if (__inputs.some((input) => input.title === title)) __fail(call + ": two inputs share this title");
  if (!valid(defval)) __fail(call + ": the default must be " + what);
  const numeric = type === "int" || type === "float";
  const { min, max } = __options(call, options, numeric ? ["min", "max"] : []);
  for (const bound of [min, max]) {
    if (bound !== undefined && !valid(bound)) __fail(call + ": min and max must be " + what);
  }
  if ((min !== undefined && defval < min) || (max !== undefined && defval > max)) {
    __fail(call + ": the default must lie between min and max");
  }
  const text = (value) => (value === undefined ? null : String(value));
  __inputs.push({ type, title, default: numeric ? String(defval) : defval, min: text(min), max: text(max) });
  return defval;
}

const input = Object.freeze({
  int: (title, defval, options) => __input("int", title, defval, options, Number.isInteger, "a whole number"),
  float: (title, defval, options) =>
    __input("float", title, defval, options, (value) => typeof value === "number" && Number.isFinite(value), "a finite number"),
  bool: (title, defval, options) => __input("bool", title, defval, options, (value) => typeof value === "boolean", "true or false"),
  string: (title, defval, options) => __input("string", title, defval, options, (value) => typeof value === "string", "a string"),
});

function plot(value, title) {
  if (typeof title !== "string" || title === "") __fail('plot(value, "Title"): the title must be a non-empty string');
  if (typeof value !== "number") __fail('plot(value, "' + title + '"): the value must be a number, or NaN to draw nothing');
  if (__declaring) {
    __first("plot()");
    if (__plots.includes(title)) __fail('plot "' + title + '" is drawn twice on one bar');
    __plots.push(title);
    return;
  }
  const at = __plots.indexOf(title);
  if (at < 0) {
    __fail('plot "' + title + '" was not drawn on the first run: call plot() on every bar, outside any if, with NaN to draw nothing');
  }
  if (__row[at] !== undefined) __fail('plot "' + title + '" is drawn twice on one bar');
  __row[at] = value;
}

function alert(message, options) {
  if (typeof message !== "string") __fail("alert(message, { side }): the message must be a string");
  const { side } = __options("alert()", options, ["side"]);
  if (side !== "buy" && side !== "sell") __fail('alert(message, { side }): side must be "buy" or "sell"');
  __first("alert()");
  if (!__declaring) __alerts.push([message, side]);
}

function __length(name, source, length, most) {
  if (!Array.isArray(source)) __fail("ta." + name + "(source, length): the source must be a series such as close");
  if (!Number.isInteger(length) || length < 1 || length > most) {
    __fail("ta." + name + ": the length must be a whole number from 1 to " + most);
  }
}

function __at(value, back) {
  if (typeof value === "number") return value;
  if (Array.isArray(value)) return back < value.length ? value[back] : NaN;
  __fail("ta.crossover(a, b) and ta.crossunder(a, b) take series or numbers");
}

// Pure helpers over the window: no hidden state, so each is safe inside an if.
const ta = Object.freeze({
  sma(source, length) {
    __length("sma", source, length, __WINDOW);
    let sum = 0;
    for (let back = length - 1; back >= 0; back--) sum += source[back];
    return sum / length;
  },
  // Seeded with the SMA of the oldest `length` values of the newest run of
  // numbers in the window, then smoothed toward the current bar.
  ema(source, length) {
    __length("ema", source, length, __WINDOW);
    let run = 0;
    while (run < source.length && !Number.isNaN(source[run])) run++;
    if (run < length) return NaN;
    const alpha = 2 / (length + 1);
    let value = 0;
    for (let back = run - 1; back >= run - length; back--) value += source[back];
    value /= length;
    for (let back = run - length - 1; back >= 0; back--) value = alpha * source[back] + (1 - alpha) * value;
    return value;
  },
  highest(source, length) {
    __length("highest", source, length, __WINDOW);
    let best = -Infinity;
    for (let back = 0; back < length; back++) {
      if (Number.isNaN(source[back])) return NaN;
      if (source[back] > best) best = source[back];
    }
    return best;
  },
  lowest(source, length) {
    __length("lowest", source, length, __WINDOW);
    let best = Infinity;
    for (let back = 0; back < length; back++) {
      if (Number.isNaN(source[back])) return NaN;
      if (source[back] < best) best = source[back];
    }
    return best;
  },
  crossover(a, b) {
    return __at(a, 0) > __at(b, 0) && __at(a, 1) <= __at(b, 1);
  },
  crossunder(a, b) {
    return __at(a, 0) < __at(b, 0) && __at(a, 1) >= __at(b, 1);
  },
  change(source, length = 1) {
    __length("change", source, length, __WINDOW - 1);
    return source[0] - source[length];
  },
});

function __quantickDeclare() {
  __clearSeries();
  state = {};
  __declaring = true;
  try {
    __quantickBody();
  } finally {
    __declaring = false;
  }
  state = {};
  return { declared: __declared, inputs: __inputs, plots: __plots };
}

// Commits `input.bars`, or previews the one bar without keeping it. The state
// crosses as JSON text on every bar, so a batch, one bar per call and a fresh
// load all give the same rows.
function __quantickRun(input) {
  if (input.window !== undefined) {
    __clearSeries();
    for (const row of input.window) __push(row);
  }
  __values = input.inputs;
  position = Object.freeze(input.position ?? { side: "flat", quantity: "0", entry: null });
  let pending = Object.freeze(input.fills ?? []);
  let text = input.state;
  const results = [];
  for (const row of input.bars) {
    const dropped = __push(row);
    fills = pending;
    pending = Object.freeze([]);
    state = text === null ? {} : JSON.parse(text);
    __row = new Array(__plots.length);
    __alerts = [];
    __quantickBody();
    if (input.preview) {
      __unpush(dropped);
    } else {
      text = JSON.stringify(state);
      if (text === undefined) __fail("state must stay JSON: an object, array, number, string or boolean");
    }
    const plots = Array.from(__row, (value) => (value === undefined ? "NaN" : String(value)));
    results.push([plots, __alerts]);
  }
  return { state: text, results };
}
