// The host prelude every JavaScript script runs on: Pine's names in plain
// JavaScript. `javascript.rs` loads it after the script's body, which it wraps
// in `__quantickBody`, and calls `__quantickDeclare` once, then
// `__quantickRun` with the bars to commit, or `__quantickAsk` with a lock's
// question. The contract is `quantick.d.ts`.

const __WINDOW = 500;

var open, high, low, close, volume, buyVolume, sellVolume, trades, time, poc, cvd;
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
let __entries = false;
let __paint = null;
let __preview = false;
// The recursive ta.* values carried from bar to bar, one slot per call in
// call order; `__slotKinds` is what the declaring run called.
let __slotKinds = [];
let __slots = [];
let __slotAt = 0;
// The order-flow data a script may name in `data`: each kind's globals at
// their empty values, from the host, and the current bar's.
let __flowKinds = {};
let __flowNow = {};
// Drawings by key (`draw.*`): the host's kinds and limits, and a mirror of
// the keys the host keeps, so a call answers at once whether it was kept.
// The host applies the same rules to the calls each bar returns.
var draw;
let __drawKinds = {};
let __drawLimits = { calls: 0, kept: 0, text: 0, key: 0 };
let __drawReplace = false;
let __drawn = new Map();
let __drawKept = {};
let __drawRefused = 0;
let __drawReplaced = 0;
// This bar's calls, how many it made, and the refusals no call carries.
let __drawCalls = [];
let __drawMade = 0;
let __drawDropped = 0;
// The committed mirror while a preview draws on a copy.
let __drawSaved = null;
// What `lock()` was given to answer with.
let __lockAnswer = null;
const __AREAS = ["trail", "tape", "both"];
const __AT_LIMIT = ["refuse", "replace_oldest"];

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
  cvd = __empty();
}

function __series() {
  return [open, high, low, close, volume, buyVolume, sellVolume, trades, time, poc, cvd];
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
    const use = allowed.length === 0 ? "it takes none here" : "use " + allowed.join(", ");
    if (!allowed.includes(key)) __fail(call + ": `" + key + "` is not an option; " + use);
  }
  return options;
}

function __first(call) {
  if (__declaring && __declared === null) {
    __fail(call + " comes after indicator(), strategy() or lock(), which opens the script");
  }
}

// Refuses a call that works on bars in a lock, which has none of its own.
function __barsOnly(call) {
  if (__declared !== null && __declared.kind === "lock") {
    __fail(call + " is not for a lock: it only answers nothing, { warn }, { trim, reason } or { refuse }");
  }
}

function __declare(kind, title, options) {
  if (!__declaring) return;
  if (__declared !== null) __fail(kind + "(): a script declares itself once");
  if (typeof title !== "string" || title === "") __fail(kind + '("Title"): the title must be a non-empty string');
  const { overlay = false, data = [], drawings = "refuse" } = __options(kind + "()", options, ["overlay", "data", "drawings"]);
  if (typeof overlay !== "boolean") __fail(kind + "(): overlay must be true or false");
  if (!__AT_LIMIT.includes(drawings)) __fail(kind + "(): drawings must be " + __AT_LIMIT.join(" or "));
  __drawReplace = drawings === "replace_oldest";
  const known = Object.keys(__flowKinds);
  if (!Array.isArray(data)) __fail(kind + "(): data must be a list such as [\"" + known[0] + "\"]");
  for (const name of data) {
    if (!known.includes(name)) __fail(kind + '(): "' + name + '" is not data a script can read; use ' + known.join(", "));
  }
  if (new Set(data).size !== data.length) __fail(kind + "(): data names each kind once");
  // `events` fills a field of `book`.
  const implied = data.includes("events") && !data.includes("book") ? ["book"] : [];
  __declared = { kind, title, overlay, data: [...data, ...implied], drawings };
}

// Each kind's globals read the current bar's value once the script names
// the kind in `data`, and stop the script with the fix otherwise.
function __defineFlow(kinds) {
  for (const kind of Object.keys(kinds)) __frozen(__flowGlobals(kinds[kind]));
  __flowKinds = kinds;
  for (const kind of Object.keys(kinds)) {
    for (const name of Object.keys(kinds[kind])) {
      Object.defineProperty(globalThis, name, {
        configurable: true,
        get() {
          __barsOnly(name);
          if (__declared === null || !__declared.data.includes(kind)) {
            const more = kind === "book" ? ', or ["events"] for book.events' : "";
            __fail(name + ' is order-flow data: name it in indicator(title, { data: ["' + kind + '"] })' + more);
          }
          return name in __flowNow ? __flowNow[name] : kinds[kind][name];
        },
      });
    }
  }
}

// `book.sizeAt(when, price, width, side)`: the resting size in the buckets
// whose lower edge lies in [price, price + width), or null when the book at
// `when` is not known, the range leaves the buckets it kept, or it splits a
// bucket, whose size cannot be divided.
const __BOOK = {
  sizeAt(when, price, width, side) {
    if (when !== "open" && when !== "close") __fail('book.sizeAt: when must be "open" or "close"');
    if (side !== "bid" && side !== "ask") __fail('book.sizeAt: side must be "bid" or "ask"');
    if (!Number.isFinite(price) || !Number.isFinite(width) || !(width > 0)) {
      __fail("book.sizeAt: price must be a number and width a number above 0");
    }
    const at = this[when];
    if (at === null || !Number.isFinite(at.from) || !Number.isFinite(at.to)) return null;
    if (price < at.from || price + width > at.to) return null;
    const onEdge = (x) => {
      const steps = (x - at.from) / at.bucket;
      return Math.abs(steps - Math.round(steps)) < 1e-6;
    };
    if (!(at.bucket > 0) || !onEdge(price) || !onEdge(price + width)) return null;
    let size = 0;
    for (const level of side === "bid" ? at.bids : at.asks) {
      if (level.price >= price && level.price < price + width) size += level.size;
    }
    return size;
  },
};

const __EVENT_SIDES = ["buy", "sell", "bid", "ask"];

// The list of the bar being run, left out of the freeze, which would add
// about a third to the cost of a full one: a script that writes to it changes
// only what it reads itself, on that bar.
let __listed;

// `book.events` from the flat rows it crosses as: time, side, price, size,
// id and whether it is tied.
function __events({ truncated, bucket, precision, rows }) {
  const list = [];
  for (let at = 0; at < rows.length; at += 6) {
    const time = rows[at];
    const side = __EVENT_SIDES[rows[at + 1]];
    const price = rows[at + 2];
    const size = rows[at + 3];
    const tied = rows[at + 5] === 1;
    list.push(rows[at + 1] < 2
      ? { time, stream: "trade", id: rows[at + 4], price, size, side, tied }
      : { time, stream: "depth_change", price, size, side, leftView: size === null, tied });
  }
  __listed = list;
  return { order: "by_time", truncated, bucket, precision, list };
}

// A kind's globals for one bar, with the methods JSON cannot carry.
function __flowGlobals(globals) {
  if (globals.book !== undefined && globals.book !== null) {
    if (globals.book.events !== null) globals.book.events = __events(globals.book.events);
    Object.setPrototypeOf(globals.book, __BOOK);
  }
  return globals;
}

// `value` and everything in it, read-only. A list of numbers is frozen
// whole, without a visit per number.
function __frozen(value) {
  if (value === null || typeof value !== "object" || value === __listed) return value;
  if (!Array.isArray(value) || (value.length > 0 && typeof value[0] === "object")) {
    for (const inner of Object.values(value)) __frozen(inner);
  }
  return Object.freeze(value);
}

// The mirror of the host's keys, from what it sends after a fresh load.
function __drawRestore(drawn) {
  __drawn = new Map(drawn.keys);
  __drawKept = {};
  for (const kind of __drawn.values()) __drawKept[kind] = (__drawKept[kind] ?? 0) + 1;
  __drawRefused = drawn.refused;
  __drawReplaced = drawn.replaced;
}

function __drawRefuse() {
  __drawRefused++;
  __drawDropped++;
  return false;
}

// Whether this bar may make one more call; a call past the limit is refused.
function __drawBudget() {
  if (__drawMade >= __drawLimits.calls) return false;
  __drawMade++;
  return true;
}

// A preview changes a copy of the mirror, dropped when the preview ends.
function __drawWrite() {
  if (__preview && __drawSaved === null) {
    __drawSaved = [__drawn, __drawKept];
    __drawn = new Map(__drawn);
    __drawKept = Object.assign({}, __drawKept);
  }
}

function __drawKey(call, key) {
  if (typeof key !== "string" || key === "" || key.length > __drawLimits.key) {
    __fail(call + ": the key must be a string of 1 to " + __drawLimits.key + " characters");
  }
}

// `[barsAgo, time, price]` of a point, or null when it is NaN or lies
// before the bars the script sees.
function __drawPoint(where, point) {
  const shape = where + " must be { time, price } or { barsAgo, price }";
  if (point === null || typeof point !== "object" || Array.isArray(point)) __fail(shape);
  for (const key of Object.keys(point)) if (!["time", "barsAgo", "price"].includes(key)) __fail(shape);
  if (("time" in point) === ("barsAgo" in point)) __fail(shape);
  if (typeof point.price !== "number") __fail(where + ".price must be a number");
  if (!Number.isFinite(point.price)) return null;
  if ("barsAgo" in point) {
    const back = point.barsAgo;
    if (!Number.isInteger(back) || back < 0 || back >= __WINDOW) __fail(where + ".barsAgo must be a whole number from 0 to " + (__WINDOW - 1));
    return Number.isNaN(time[back]) ? null : [back, time[back], point.price];
  }
  if (typeof point.time !== "number") __fail(where + ".time must be a time in milliseconds");
  if (!Number.isFinite(point.time)) return null;
  if (!Number.isSafeInteger(point.time)) __fail(where + ".time must be a whole number of milliseconds");
  const back = time.findIndex((open) => open <= point.time);
  return back < 0 ? null : [back, point.time, point.price];
}

// The spec checked against the kind's fields, every optional field filled;
// null when a point or a text is past what the host keeps.
function __drawSpec(call, fields, spec) {
  const names = Object.keys(fields);
  __options(call, spec ?? {}, ["area"].concat(names));
  const given = spec ?? {};
  const area = given.area ?? "trail";
  if (!__AREAS.includes(area)) __fail(call + ": area must be " + __AREAS.join(", "));
  const values = {};
  let kept = true;
  for (const name of names) {
    const field = fields[name];
    const where = call + ": " + name;
    let value = given[name];
    if (value === undefined) {
      if (!("default" in field)) __fail(where + " is required");
      value = field.default;
    }
    if (field.type === "point") {
      value = __drawPoint(where, value);
      kept = kept && value !== null;
    } else if (field.type === "color") {
      value = __color(where, value);
    } else if (field.type === "number") {
      if (typeof value !== "number" || !(value >= field.min && value <= field.max)) {
        __fail(where + " must be a number from " + field.min + " to " + field.max);
      }
    } else if (field.type === "bool") {
      if (typeof value !== "boolean") __fail(where + " must be true or false");
    } else if (field.type === "text") {
      if (typeof value !== "string") __fail(where + " must be a string");
      kept = kept && value.length <= __drawLimits.text;
    } else if (!field.options.includes(value)) {
      __fail(where + " must be " + field.options.join(", "));
    }
    values[name] = value;
  }
  return kept ? [area, values] : null;
}

// The declaring run reads no bar: a call there only answers true.
function __drawPut(kind, key, spec) {
  if (__declaring) return true;
  __drawKey("draw." + kind + "(key, spec)", key);
  const checked = __drawSpec("draw." + kind + '("' + key + '")', __drawKinds[kind], spec);
  if (!__drawBudget() || checked === null) return __drawRefuse();
  const was = __drawn.get(key);
  if (was !== kind && (__drawKept[kind] ?? 0) >= __drawLimits.kept) {
    if (!__drawReplace) return __drawRefuse();
    __drawWrite();
    for (const [oldest, oldKind] of __drawn) {
      if (oldKind !== kind) continue;
      __drawn.delete(oldest);
      __drawKept[kind]--;
      __drawReplaced++;
      break;
    }
  }
  __drawWrite();
  if (was !== undefined && was !== kind) __drawKept[was]--;
  if (was !== kind) __drawKept[kind] = (__drawKept[kind] ?? 0) + 1;
  __drawn.set(key, kind);
  __drawCalls.push([kind, key, checked[0], checked[1]]);
  return true;
}

// `draw`, from the host's kinds: one call per kind, plus remove, clear and
// status.
function __defineDraw(catalogue) {
  __drawKinds = catalogue.kinds;
  __drawLimits = catalogue.limits;
  const calls = {};
  for (const kind of Object.keys(__drawKinds)) calls[kind] = (key, spec) => __drawPut(kind, key, spec);
  calls.remove = (key) => {
    if (__declaring) return;
    __drawKey("draw.remove(key)", key);
    if (!__drawBudget()) {
      __drawRefuse();
      return;
    }
    const was = __drawn.get(key);
    if (was === undefined) return;
    __drawWrite();
    __drawn.delete(key);
    __drawKept[was]--;
    __drawCalls.push(["remove", key]);
  };
  calls.clear = () => {
    if (__declaring) return;
    if (!__drawBudget()) {
      __drawRefuse();
      return;
    }
    if (__drawn.size === 0) return;
    __drawWrite();
    __drawn = new Map();
    __drawKept = {};
    __drawCalls.push(["clear"]);
  };
  Object.defineProperty(calls, "status", {
    get() {
      return Object.freeze({ kept: __drawn.size, limit: __drawLimits.kept, refused: __drawRefused, replaced: __drawReplaced });
    },
  });
  draw = Object.freeze(calls);
}

function indicator(title, options) {
  __declare("indicator", title, options);
}

function strategy(title, options) {
  __declare("strategy", title, options);
}

strategy.entry = __entry;

// A lock reads nothing but its question. What a script over bars reads is
// taken away, so touching it stops the lock instead of reading as empty or flat.
function __onlyTheQuestion() {
  const none = (name, fields = []) =>
    __stops("a lock has no `" + name + "` of its own: read its question, such as ask.bars or ask.position", fields);
  open = none("open");
  high = none("high");
  low = none("low");
  close = none("close");
  volume = none("volume");
  buyVolume = none("buyVolume");
  sellVolume = none("sellVolume");
  trades = none("trades");
  time = none("time");
  poc = none("poc");
  cvd = none("cvd");
  position = none("position", ["side", "quantity", "entry"]);
  fills = none("fills");
  state = draw = undefined;
}

function lock(title, reads, answer) {
  if (__declaring ? __declared !== null : __lockAnswer !== null) __fail("lock(): a script declares itself once");
  if (typeof title !== "string" || title.trim() === "" || title.length > 200) {
    __fail('lock("Title", reads, answer): the title must be a string of 1 to 200 characters');
  }
  const { bars = {}, standing = false } = __options("lock()", reads, ["bars", "standing"]);
  if (typeof standing !== "boolean") __fail("lock(): standing must be true or false");
  if (bars === null || typeof bars !== "object" || Array.isArray(bars)) {
    __fail('lock(): bars must be an object such as { "1m": 5 }');
  }
  if (typeof answer !== "function") __fail("lock(title, reads, answer): the answer must be a function such as (ask) => { ... }");
  if (__declaring) __declared = { kind: "lock", title, bars: Object.entries(bars), standing, data: [] };
  __lockAnswer = answer;
  __onlyTheQuestion();
}

// The lock in one line, `{key}` standing for that input's value.
function summary(text) {
  if (!__declaring) return;
  __first("summary()");
  if (__declared.kind !== "lock") __fail("summary(): only a lock() has one");
  if (typeof text !== "string" || text.trim() === "" || text.length > 200) __fail("summary(text): a text of 1 to 200 characters");
  __declared.summary = text;
}

function __input(type, title, defval, options, valid, what) {
  const call = "input." + type + '("' + title + '")';
  const key = options?.key ?? title;
  if (!__declaring) {
    if (!(key in __values)) {
      __fail(call + " was not declared on the first run: declare inputs at the top of the script, outside any if");
    }
    // The host's JSON has no NaN; `null` would compare as 0.
    if (__values[key] === null && __declared.kind === "lock") __fail(call + ": its value is not a finite number");
    return __values[key];
  }
  __first("input." + type + "()");
  if (typeof title !== "string" || title === "") __fail("input." + type + "(title, default): the title must be a non-empty string");
  if (__inputs.some((input) => input.title === title)) __fail(call + ": two inputs share this title");
  if (!valid(defval)) __fail(call + ": the default must be " + what);
  const numeric = type === "int" || type === "float";
  const allowed = type === "float" ? ["min", "max", "step"] : numeric ? ["min", "max"] : [];
  if (__declared.kind === "lock") {
    // `perAsset` is taken and ignored: kept texts name it.
    allowed.push("key", "hint", "perAsset");
    if (numeric) allowed.push("unit");
    // A text or a colour has no order, so neither way lets more through.
    if (type !== "string" && type !== "color") allowed.push("looser");
  }
  const { min, max, step, unit, hint, looser } = __options(call, options, allowed);
  if (options?.key !== undefined && !(typeof options.key === "string" && /^[A-Za-z0-9_-]{1,40}$/.test(options.key))) {
    __fail(call + ": key must be 1 to 40 letters, digits, _ or -");
  }
  if (__inputs.some((input) => input.key === key)) __fail(call + ": two inputs share the key " + key);
  const words = (value, most) => value === undefined || (typeof value === "string" && value.trim() !== "" && value.length <= most);
  if (!words(unit, 12)) __fail(call + ": unit must be a text of 1 to 12 characters");
  if (!words(hint, 200)) __fail(call + ": hint must be a text of 1 to 200 characters");
  if (looser !== undefined && looser !== "up" && looser !== "down") {
    __fail(call + ': looser must be "up" or "down", the way that lets more through');
  }
  if (step !== undefined && !(valid(step) && step > 0)) __fail(call + ": step must be " + what + " above 0");
  for (const bound of [min, max]) {
    if (bound !== undefined && !valid(bound)) __fail(call + ": min and max must be " + what);
  }
  if ((min !== undefined && defval < min) || (max !== undefined && defval > max)) {
    __fail(call + ": the default must lie between min and max");
  }
  const text = (value) => (value === undefined ? null : String(value));
  __inputs.push({ type, title, key, default: numeric ? String(defval) : defval, min: text(min), max: text(max), step: text(step), unit, hint, looser });
  return defval;
}

const __SOURCES = ["open", "high", "low", "close", "hl2", "hlc3", "ohlc4", "hlcc4", "volume", "delta", "buy_volume", "sell_volume", "trade_count", "cvd"];

// The series an `input.source` names; the computed ones are built per bar.
function __source(name) {
  const each = (f) => Array.from({ length: __WINDOW }, (_, back) => f(back));
  switch (name) {
    case "open": return open;
    case "high": return high;
    case "low": return low;
    case "close": return close;
    case "hl2": return each((b) => (high[b] + low[b]) / 2);
    case "hlc3": return each((b) => (high[b] + low[b] + close[b]) / 3);
    case "ohlc4": return each((b) => (open[b] + high[b] + low[b] + close[b]) / 4);
    case "hlcc4": return each((b) => (high[b] + low[b] + close[b] + close[b]) / 4);
    case "volume": return volume;
    case "delta": return each((b) => buyVolume[b] - sellVolume[b]);
    case "buy_volume": return buyVolume;
    case "sell_volume": return sellVolume;
    case "trade_count": return trades;
    case "cvd": return cvd;
  }
  __fail('input.source: "' + name + '" is not a series; use one of ' + __SOURCES.join(", "));
}

// A colour as "#RRGGBBAA", upper case; "#RRGGBB" is opaque.
function __color(call, value) {
  if (typeof value !== "string" || !/^#([0-9a-fA-F]{6}|[0-9a-fA-F]{8})$/.test(value)) {
    __fail(call + ': a colour is a string "#RRGGBB" or "#RRGGBBAA"');
  }
  return (value.length === 7 ? value + "FF" : value).toUpperCase();
}

const input = Object.freeze({
  int: (title, defval, options) => __input("int", title, defval, options, Number.isInteger, "a whole number"),
  float: (title, defval, options) =>
    __input("float", title, defval, options, (value) => typeof value === "number" && Number.isFinite(value), "a finite number"),
  bool: (title, defval, options) => __input("bool", title, defval, options, (value) => typeof value === "boolean", "true or false"),
  string: (title, defval, options) => __input("string", title, defval, options, (value) => typeof value === "string", "a string"),
  // The form `InputSpec::Time` takes: "9:30" would come after "12:00".
  time: (title, defval, options) =>
    __input("time", title, defval, options, (value) => typeof value === "string" && /^([01][0-9]|2[0-3]):[0-5][0-9]$/.test(value), 'a time of day from "00:00" to "23:59", such as "09:30"'),
  source: (title, defval) => {
    __barsOnly("input.source()");
    return __source(__input("source", title, defval, undefined, (value) => __SOURCES.includes(value), "one of " + __SOURCES.join(", ")));
  },
  // Only a lock's takes options; elsewhere they were always passed over.
  color: (title, defval, options) =>
    __input("color", title, __color('input.color("' + title + '")', defval), __declared?.kind === "lock" ? options : undefined, (value) => typeof value === "string", "a colour"),
});

const __STYLES = ["line", "histogram"];
const __SHAPES = ["triangleup", "triangledown"];
const __LOCATIONS = ["abovebar", "belowbar"];

function plot(value, title, options) {
  __barsOnly("plot()");
  if (typeof title !== "string" || title === "") __fail('plot(value, "Title"): the title must be a non-empty string');
  if (typeof value !== "number") __fail('plot(value, "' + title + '"): the value must be a number, or NaN to draw nothing');
  __draw(value, title, () => {
    const call = 'plot(value, "' + title + '")';
    const { color, linewidth, style = "line" } = __options(call, options, ["color", "linewidth", "style"]);
    if (linewidth !== undefined && !(typeof linewidth === "number" && linewidth > 0 && linewidth <= 10)) {
      __fail(call + ": linewidth must be a number above 0, at most 10");
    }
    if (!__STYLES.includes(style)) __fail(call + ": style must be " + __STYLES.join(" or "));
    return { title, color: color === undefined ? null : __color(call, color), linewidth: linewidth ?? null, style, marker: null };
  });
}

// A marker above or below the bar wherever `condition` holds.
function plotshape(condition, title, options) {
  __barsOnly("plotshape()");
  if (typeof title !== "string" || title === "") __fail('plotshape(condition, "Title"): the title must be a non-empty string');
  if (typeof condition !== "boolean") __fail('plotshape(condition, "' + title + '"): the condition must be true or false');
  __draw(condition ? 1 : NaN, title, () => {
    const call = 'plotshape(condition, "' + title + '")';
    const { style = "triangleup", location = "abovebar", color } = __options(call, options, ["style", "location", "color"]);
    if (!__SHAPES.includes(style)) __fail(call + ": style must be " + __SHAPES.join(" or "));
    if (!__LOCATIONS.includes(location)) __fail(call + ": location must be " + __LOCATIONS.join(" or "));
    return { title, color: color === undefined ? null : __color(call, color), linewidth: null, style: "line", marker: { style, location } };
  });
}

// Paints this bar's candle; NaN leaves the chart's own colours. The last
// call of a bar wins.
function barcolor(color) {
  __barsOnly("barcolor()");
  __first("barcolor()");
  __paint = typeof color === "number" && Number.isNaN(color) ? null : __color("barcolor(color)", color);
}

const barstate = Object.freeze({
  get isconfirmed() {
    __barsOnly("barstate");
    return !__preview;
  },
});

function __draw(value, title, declare) {
  if (__declaring) {
    __first("plot()");
    if (__plots.some((plot) => plot.title === title)) __fail('plot "' + title + '" is drawn twice on one bar');
    __plots.push(declare());
    return;
  }
  const at = __plots.findIndex((plot) => plot.title === title);
  if (at < 0) {
    __fail('plot "' + title + '" was not drawn on the first run: call plot() on every bar, outside any if, with NaN to draw nothing');
  }
  if (__row[at] !== undefined) __fail('plot "' + title + '" is drawn twice on one bar');
  __row[at] = value;
}

function alert(message, options) {
  __barsOnly("alert()");
  if (typeof message !== "string") __fail("alert(message, { side }): the message must be a string");
  const { side } = __options("alert()", options, ["side"]);
  if (side !== "buy" && side !== "sell") __fail('alert(message, { side }): side must be "buy" or "sell"');
  __first("alert()");
  if (__declaring) return;
  // In a script that never names `strategy.entry`, a strategy's alert is its entry.
  if (__declared.kind === "strategy" && !__entries) __alerts.push([message, side]);
  else __alerts.push([message, side, false]);
}

// Whether the body's code names `strategy.entry`, comments and strings aside.
const __NOT_CODE = /\/\/[^\n]*|\/\*[\s\S]*?\*\/|"(?:\\[\s\S]|[^"\\\n])*"|'(?:\\[\s\S]|[^'\\\n])*'|`(?:\\[\s\S]|[^`\\])*`/g;
const __namesEntry = (body) => /\bstrategy\s*\.\s*entry\b/.test(String(body).replace(__NOT_CODE, " "));

function __entry(side, options = {}) {
  __barsOnly("strategy.entry()");
  __first("strategy.entry()");
  if (__declared.kind !== "strategy") __fail("strategy.entry belongs to strategy(): an indicator() only rings");
  // A call the host could not see left the script's alerts entering too.
  if (!__entries) __fail("write the call as strategy.entry(side, options)");
  if (side !== "buy" && side !== "sell") __fail('strategy.entry(side, options): side must be "buy" or "sell"');
  const { message = "" } = __options("strategy.entry()", options, ["message", "stop", "gain"]);
  if (typeof message !== "string") __fail("strategy.entry(): the message must be a string");
  if (__declaring) return;
  // A key that is there asks for a leg, also when it holds `undefined`.
  if (!("stop" in options) && !("gain" in options)) __alerts.push([message, side]);
  else __alerts.push([message, side, __distances(options)]);
}

// An entry's `[stop, gain]` as text to 8 places, "0" for the one it leaves out;
// `null`, which places no order, when one is not a number above zero.
function __distances(options) {
  const text = (name) => {
    if (!(name in options)) return "0";
    const value = options[name];
    return typeof value === "number" && value >= 1e-8 && value <= 1e12 ? value.toFixed(8) : null;
  };
  const both = [text("stop"), text("gain")];
  return both.includes(null) ? null : both;
}

// Refuses a lock's list that holds decimal text, which compares letter by letter: "99" is
// above "100".
function __numbers(name, source) {
  if (__declared !== null && __declared.kind === "lock" && Array.isArray(source) && source.some((value) => typeof value !== "number")) {
    __fail("ta." + name + ": the source holds a value that is not a number; turn decimal text into one with Number()");
  }
}

function __length(name, source, length, most) {
  if (!Array.isArray(source)) __fail("ta." + name + "(source, length): the source must be a series such as close");
  __numbers(name, source);
  // A read past the source's end would be `undefined`, not `NaN`.
  most = Math.min(most, source.length - (__WINDOW - most));
  if (!Number.isInteger(length) || length < 1 || length > most) {
    __fail("ta." + name + ": the length must be a whole number from 1 to " + most);
  }
}

function __at(value, back) {
  if (typeof value === "number") return value;
  if (Array.isArray(value)) return back < value.length ? value[back] : NaN;
  __fail("ta.crossover(a, b) and ta.crossunder(a, b) take series or numbers");
}

// The value of `source` on this bar: a number, or a series' newest value.
function __now(name, source) {
  if (typeof source === "number") return source;
  if (Array.isArray(source)) return source[0];
  __fail("ta." + name + ": the source must be a series such as close, or a number");
}

function __recursiveLength(name, length) {
  if (!Number.isInteger(length) || length < 1) __fail("ta." + name + ": each length must be a whole number of at least 1");
}

// This call's carried numbers, `size` of them, NaN at first. The calls must
// come in the order of the declaring run, each with the lengths it first had.
function __slot(name, lengths, size) {
  __barsOnly("ta." + name + "()");
  const at = __slotAt++;
  if (__declaring) {
    __slotKinds.push(name);
    return new Array(size).fill(NaN);
  }
  if (__slotKinds[at] !== name) {
    __fail("ta." + name + " was called in another order than on the first run: call ta.ema, ta.rsi, ta.atr and ta.macd on every bar, outside any if");
  }
  if (__slots[at] === undefined) __slots[at] = { lengths, values: new Array(size).fill(NaN) };
  if (__slots[at].lengths !== lengths) __fail("ta." + name + ": the lengths cannot change between bars");
  return __slots[at].values;
}

// Exponential smoothing at `slot[at..at + 3]` (value, seed sum, seed count):
// seeded with the SMA of the first `length` numbers, as Pine; NaN gives NaN
// and keeps the value.
function __smooth(slot, at, x, length, alpha) {
  if (Number.isNaN(x)) return NaN;
  if (Number.isNaN(slot[at])) {
    slot[at + 1] = (Number.isNaN(slot[at + 1]) ? 0 : slot[at + 1]) + x;
    slot[at + 2] = (Number.isNaN(slot[at + 2]) ? 0 : slot[at + 2]) + 1;
    if (slot[at + 2] === length) slot[at] = slot[at + 1] / length;
    return slot[at];
  }
  slot[at] = alpha * x + (1 - alpha) * slot[at];
  return slot[at];
}

// The pure helpers read only the window, so each is safe inside an if. The
// recursive ones (ema, rsi, atr, macd) carry their value from the first bar,
// as Pine does, so each must run on every bar.
const ta = Object.freeze({
  sma(source, length) {
    __length("sma", source, length, __WINDOW);
    let sum = 0;
    for (let back = length - 1; back >= 0; back--) sum += source[back];
    return sum / length;
  },
  // Population standard deviation of the last `length` values.
  stdev(source, length) {
    __length("stdev", source, length, __WINDOW);
    const mean = ta.sma(source, length);
    let sum = 0;
    for (let back = 0; back < length; back++) sum += (source[back] - mean) * (source[back] - mean);
    return Math.sqrt(sum / length);
  },
  ema(source, length) {
    __recursiveLength("ema", length);
    const x = __now("ema", source);
    return __smooth(__slot("ema", String(length), 3), 0, x, length, 2 / (length + 1));
  },
  // Wilder-smoothed gains over losses of `source` from bar to bar.
  rsi(source, length) {
    __recursiveLength("rsi", length);
    const x = __now("rsi", source);
    const slot = __slot("rsi", String(length), 7);
    if (Number.isNaN(x)) return NaN;
    if (Number.isNaN(slot[0])) {
      slot[0] = x;
      return NaN;
    }
    const change = x - slot[0];
    slot[0] = x;
    const up = __smooth(slot, 1, Math.max(change, 0), length, 1 / length);
    const down = __smooth(slot, 4, Math.max(-change, 0), length, 1 / length);
    return 100 - 100 / (1 + up / down);
  },
  // Wilder-smoothed true range; the first bar's is its high minus its low.
  atr(length) {
    __recursiveLength("atr", length);
    const slot = __slot("atr", String(length), 4);
    const before = slot[0];
    const range = Number.isNaN(before)
      ? high[0] - low[0]
      : Math.max(high[0] - low[0], Math.abs(high[0] - before), Math.abs(low[0] - before));
    if (!Number.isNaN(close[0])) slot[0] = close[0];
    return __smooth(slot, 1, range, length, 1 / length);
  },
  // [line, signal, histogram]: the fast EMA less the slow one, its EMA, and
  // the difference.
  macd(source, fast, slow, signal) {
    for (const length of [fast, slow, signal]) __recursiveLength("macd", length);
    const x = __now("macd", source);
    const slot = __slot("macd", [fast, slow, signal].join(","), 9);
    const line = __smooth(slot, 0, x, fast, 2 / (fast + 1)) - __smooth(slot, 3, x, slow, 2 / (slow + 1));
    const average = __smooth(slot, 6, line, signal, 2 / (signal + 1));
    return [line, average, line - average];
  },
  highest(source, length) {
    __length("highest", source, length, __WINDOW);
    let best = -Infinity;
    for (let back = 0; back < length; back++) {
      if (source[back] === undefined || Number.isNaN(source[back])) return NaN;
      if (source[back] > best) best = source[back];
    }
    return best;
  },
  lowest(source, length) {
    __length("lowest", source, length, __WINDOW);
    let best = Infinity;
    for (let back = 0; back < length; back++) {
      if (source[back] === undefined || Number.isNaN(source[back])) return NaN;
      if (source[back] < best) best = source[back];
    }
    return best;
  },
  crossover(a, b) {
    for (const side of [a, b]) __numbers("crossover", side);
    return __at(a, 0) > __at(b, 0) && __at(a, 1) <= __at(b, 1);
  },
  crossunder(a, b) {
    for (const side of [a, b]) __numbers("crossunder", side);
    return __at(a, 0) < __at(b, 0) && __at(a, 1) >= __at(b, 1);
  },
  change(source, length = 1) {
    __length("change", source, length, __WINDOW - 1);
    return source[0] - source[length];
  },
});

function __quantickDeclare(input) {
  __defineFlow(input.data);
  __defineDraw(input.draw);
  __flowNow = {};
  __clearSeries();
  state = {};
  __declaring = true;
  __slotKinds = [];
  __slotAt = 0;
  __entries = __namesEntry(__quantickBody);
  try {
    __quantickBody();
  } finally {
    __declaring = false;
  }
  if (__entries && __declared?.kind === "indicator") __fail("strategy.entry belongs to strategy(): an indicator() only rings");
  state = {};
  return { declared: __declared, inputs: __inputs, plots: __plots };
}

// Commits `input.bars`, or previews the one bar without keeping it. The state
// and the recursive ta.* slots cross as one JSON text on every bar, so a
// batch, one bar per call and a fresh load all give the same rows, and a
// preview keeps nothing. JSON writes NaN as null, so a slot reads it back.
function __quantickRun(input) {
  if (input.window !== undefined) {
    __clearSeries();
    for (const row of input.window) __push(row);
  }
  __values = input.inputs;
  __preview = input.preview;
  position = Object.freeze(input.position ?? { side: "flat", quantity: "0", entry: null });
  let pending = Object.freeze(input.fills ?? []);
  let text = input.state;
  if (input.drawn !== undefined) __drawRestore(input.drawn);
  const results = [];
  for (let at = 0; at < input.bars.length; at++) {
    const dropped = __push(input.bars[at]);
    __flowNow = input.flow === undefined ? {} : __frozen(__flowGlobals(input.flow[at]));
    fills = pending;
    pending = Object.freeze([]);
    const [kept, slots] = text === null ? [{}, []] : JSON.parse(text);
    state = kept;
    __slots = slots.map(({ lengths, values }) => ({ lengths, values: values.map((value) => (value === null ? NaN : value)) }));
    __slotAt = 0;
    __row = new Array(__plots.length);
    __alerts = [];
    __paint = null;
    __drawCalls = [];
    __drawMade = 0;
    __drawDropped = 0;
    const refusedBefore = __drawRefused;
    const replacedBefore = __drawReplaced;
    __quantickBody();
    if (__slotAt !== __slotKinds.length) {
      __fail("this bar called ta.ema, ta.rsi, ta.atr or ta.macd fewer times than the first run: call them on every bar, outside any if");
    }
    if (input.preview) {
      __unpush(dropped);
      if (__drawSaved !== null) [__drawn, __drawKept] = __drawSaved;
      __drawSaved = null;
      __drawRefused = refusedBefore;
      __drawReplaced = replacedBefore;
    } else {
      const json = JSON.stringify(state);
      if (json === undefined) __fail("state must stay JSON: an object, array, number, string or boolean");
      text = "[" + json + "," + JSON.stringify(__slots) + "]";
    }
    const plots = Array.from(__row, (value) => (value === undefined ? "NaN" : String(value)));
    const drawn = __drawCalls.length > 0 || __drawDropped > 0 ? [__drawCalls, __drawDropped] : null;
    results.push([plots, __alerts, __paint, drawn]);
  }
  // Let go before the next call's data is read into the same heap.
  __flowNow = {};
  __listed = undefined;
  // A preview before the first closed bar has no state yet; its text is not kept.
  return { state: text ?? "", results };
}

// Why each value that stands for something missing stops the script.
const __missing = new Map();
let __trap = null;

// An object that stops the script whichever way it is used as a number, a
// text or a list, so using it can never come out as "allowed". The `fields` the
// real value has, or its items do, stop it too, and so does a first item: as
// its own, so a copy, a walk or a flattened list cannot lose them.
function __stops(why, fields) {
  if (__trap === null) {
    const stop = {
      get() {
        __fail(__missing.get(this) ?? "a missing value was used");
      },
    };
    const names = [String, Number, Array].flatMap((type) => Object.getOwnPropertyNames(type.prototype));
    const keys = new Set([Symbol.toPrimitive, Symbol.iterator, Symbol.isConcatSpreadable, ...names]);
    __trap = {};
    for (const key of keys) Object.defineProperty(__trap, key, stop);
    for (let at = 0; at < __WINDOW; at++) Object.defineProperty(__trap, at, stop);
    Object.setPrototypeOf(__trap, __guard(Object));
  }
  const value = Object.create(__trap);
  __missing.set(value, why);
  for (const key of [0, ...fields]) Object.defineProperty(value, key, { get: () => __fail(why), enumerable: true });
  return value;
}

// The prelude's alone: a script has no `Proxy`.
const __Proxy = Proxy;
delete globalThis.Proxy;

// Each part of the question and the name a script reads it by.
const __named = new Map();
let __listGuard = null;
let __partGuard = null;

// Where a read that finds nothing ends: the prototype of each part of the
// question. A field a part does not have stops the script, and one it has
// never comes this far, so it costs nothing.
function __guard(type) {
  return new __Proxy(Object.create(type.prototype), {
    get(own, key, part) {
      return typeof key === "symbol" || key in own ? Reflect.get(own, key, part) : __noField(key, part);
    },
  });
}

// A text, a number or a boolean of the question is a plain value with no
// prototype of its own, so the guard goes behind every one the script reads.
function __guardValues() {
  const guard = __guard(Object);
  for (const type of [String, Number, Boolean]) Object.setPrototypeOf(type.prototype, guard);
}

function __noField(key, part) {
  // How a script asks whether a fact is known, and what JSON.stringify() asks for.
  if (key === "unknown" || key === "toJSON") return undefined;
  const plain = part === null || typeof part !== "object";
  const list = typeof part === "string" || Array.isArray(part);
  const why = __missing.get(part);
  if (/^-?\d+$/.test(key)) {
    // An item before the first or past the last is none, as in any list.
    if (list) return undefined;
    if (why !== undefined) __fail(why);
  }
  const name = plain ? "a " + typeof part + " (" + String(part).slice(0, 40) + ")" : __named.get(part);
  if (name === undefined) return why === undefined ? undefined : __fail(why);
  const says = name + " has no `" + key.slice(0, 40) + "`";
  if (Array.isArray(part) && part.length > 0 && Object.hasOwn(part[0], key)) {
    __fail(says + ": it is a list, so read an item of it, such as " + name + "[0]." + key);
  }
  // A question's part answers by its fields, a list or a plain value by what JavaScript gives it.
  const own = plain || list ? [] : Object.keys(part).filter((field) => field !== "0" && field !== "unknown");
  if (name === "ask.bars") __fail(says + ": it has only the timeframes lock() names in `bars`: " + own.join(", "));
  const given = plain || list ? Object.getOwnPropertyNames(plain ? Object(part).constructor.prototype : Array.prototype) : [];
  const near = __nearest(key, [...own, ...given, "unknown"]);
  const has = own.length === 0 ? "" : "; it has " + own.join(", ");
  __fail(says + (near === null ? "" : ": the nearest name is `" + near + "`") + has);
}

// The one of `names` a misspelt `key` most likely meant, or `null`. A name `key`
// starts goes first (`stop` is `stops`, not `step`), and a short word with
// another letter is another word: `size` is not `side`.
function __nearest(key, names) {
  let fewest = Math.max(1, Math.floor((key.length + 1) / 3)) + 1;
  let nearest = null;
  if (key.length > 24) return nearest;
  for (const name of names) {
    if (Math.abs(name.length - key.length) >= fewest) continue;
    const [wrote, meant] = [key.toLowerCase(), name.toLowerCase()];
    const letters = (word) => [...word].sort().join("");
    if (key.length <= 4 && name.length === key.length && letters(wrote) !== letters(meant)) continue;
    const slips = __slips(wrote, meant) - (meant.startsWith(wrote) ? 0.5 : 0);
    if (slips < fewest) [fewest, nearest] = [slips, name];
  }
  return nearest;
}

// How many letters to add, drop, change or swap with the next to turn `a` into `b`.
function __slips(a, b) {
  let before = [];
  let row = Array.from({ length: b.length + 1 }, (_, at) => at);
  for (let i = 1; i <= a.length; i++) {
    const next = [i];
    for (let j = 1; j <= b.length; j++) {
      next[j] = Math.min(row[j] + 1, next[j - 1] + 1, row[j - 1] + (a[i - 1] === b[j - 1] ? 0 : 1));
      if (i > 1 && j > 1 && a[i - 1] === b[j - 2] && a[i - 2] === b[j - 1]) next[j] = Math.min(next[j], before[j - 2] + 1);
    }
    before = row;
    row = next;
  }
  return row[b.length];
}

// A fact the host does not know: `{ unknown: why }`, and `__stops` for the rest.
function __unknown(name, { unknown, fields }) {
  const why = name + " is not known: " + unknown + ". Check " + name + ".unknown before using it";
  const fact = __stops(why, fields);
  fact.unknown = unknown;
  __named.set(fact, name);
  return Object.freeze(fact);
}

// The question as the script reads it: read-only, `name` naming each part, and
// a field it does not have stopping the script.
function __facts(name, value) {
  __listGuard ??= __guard(Array);
  __partGuard ??= __guard(Object);
  return __part(name, value);
}

function __part(name, value) {
  if (value === null || typeof value !== "object") return value;
  if (value.unknown !== undefined) return __unknown(name, value);
  for (const key of Object.keys(value)) {
    if (value[key] === null || typeof value[key] !== "object") continue;
    const plain = !Array.isArray(value) && /^[a-z]\w*$/i.test(key);
    const inner = Array.isArray(value) ? "[" + key + "]" : plain ? "." + key : "[" + JSON.stringify(key) + "]";
    value[key] = __part(name + inner, value[key]);
  }
  __named.set(value, name);
  return Object.freeze(Object.setPrototypeOf(value, Array.isArray(value) ? __listGuard : __partGuard));
}

// The answer as `[kind, ...]` for the host, which checks the numbers and the
// words, or `["fault", why]`.
function __answered(answer) {
  const say = "; answer nothing, { warn }, { trim, reason } or { refuse }";
  if (answer === undefined) return ["nothing"];
  if (answer === null || typeof answer !== "object" || Array.isArray(answer)) {
    const what = answer === null ? "null" : Array.isArray(answer) ? "a list" : "a " + typeof answer;
    return ["fault", "the lock answered " + what + say];
  }
  if ("then" in answer && typeof answer.then === "function") return ["fault", "the lock answered a promise" + say];
  // Asked with `in`: a part of `ask` handed back stops at a name it does not have.
  const question = "question" in answer ? answer.question : undefined;
  const asks = question !== undefined;
  const metered = "meter" in answer;
  if (metered && !(Array.isArray(answer.meter) && answer.meter.length === 2 && answer.meter.every(Number.isFinite))) {
    return ["fault", "the lock's `meter` must be [now, of], two numbers"];
  }
  const keys = Object.keys(answer).filter((key) => (asks || key !== "question") && key !== "meter").sort();
  const text = (key, value) =>
    typeof value === "string" ? null : ["fault", "the lock's `" + key + "` must be a sentence, not " + (value === null ? "null" : typeof value)];
  switch (keys.join()) {
    case "":
      if (metered) return ["nothing"];
      break;
    case "warn":
      return text("warn", answer.warn) ?? ["warn", answer.warn];
    case "refuse":
      return text("refuse", answer.refuse) ?? ["refuse", answer.refuse];
    case "question,warn":
      return text("warn", answer.warn) ?? __question(question) ?? ["warn", answer.warn, question];
    case "question,refuse":
      return text("refuse", answer.refuse) ?? __question(question) ?? ["refuse", answer.refuse, question];
    case "reason,trim": {
      const { trim, reason } = answer;
      if (typeof trim !== "number" && typeof trim !== "string") {
        return ["fault", "the lock's `trim` must be the quantity to send, a number or decimal text"];
      }
      return text("reason", reason) ?? ["trim", String(trim), reason];
    }
  }
  const told = "the lock answered { " + keys.slice(0, 8).join(", ") + " }";
  const words = ["warn", "trim", "reason", "refuse", "question"];
  for (const key of keys) {
    const near = words.includes(key) ? null : __nearest(key, words);
    // The host finds the line that writes `key`.
    if (near !== null) return ["fault", told + ": the nearest name to `" + key + "` is `" + near + "`" + say, key];
  }
  return ["fault", told + (asks ? ": a `question` goes beside `warn` or `refuse` alone" : "") + say];
}

// Why the host cannot ask `question`, as `["fault", why]`, or null. The host
// checks the numbers and the lengths.
function __question(question) {
  const shape = (name, value, words) => {
    const say = "; it takes { " + words.join(", ") + " }";
    if (value === null || typeof value !== "object" || Array.isArray(value)) {
      const what = value === null ? "null" : Array.isArray(value) ? "a list" : typeof value;
      return ["fault", "the lock's `" + name + "` is " + what + say];
    }
    for (const key of Object.keys(value)) {
      if (words.includes(key)) continue;
      const near = __nearest(key, words);
      return ["fault", "the lock's `" + name + "` has `" + key + "`" + (near === null ? "" : ": the nearest name is `" + near + "`") + say, key];
    }
    return null;
  };
  const wrong = shape("question", question, ["id", "text", "seconds", "yes", "no", "onYes"]);
  if (wrong !== null) return wrong;
  const kinds = { id: "string", text: "string", seconds: "number", yes: "string", no: "string", onYes: "object" };
  for (const [key, kind] of Object.entries(kinds)) {
    const value = question[key];
    const what = value === undefined ? "missing" : typeof value;
    if (what !== kind) return ["fault", "the lock's `question." + key + "` must be " + (kind === "string" ? "text" : "a " + kind) + ", and it is " + what];
  }
  const { onYes } = question;
  const does = shape("question.onYes", onYes, ["pause", "lockDay"]);
  if (does !== null) return does;
  const { pause, lockDay } = onYes;
  const one = lockDay === undefined ? typeof pause === "number" : lockDay === true && pause === undefined;
  return one ? null : ["fault", "the lock's `question.onYes` must be { pause: minutes } or { lockDay: true }"];
}

// `ask` without an order: a field of one stops the script, whatever it is used
// for, and each other field notes in `read` that it was read.
function __standing(ask, read) {
  const asked = Object.create(__partGuard);
  for (const key of Object.keys(ask)) {
    const get = () => {
      read.add(key);
      return ask[key];
    };
    Object.defineProperty(asked, key, { get, enumerable: true });
  }
  for (const key of ["side", "quantity", "price", "stops"]) {
    const get = () => __fail("ask." + key + ' was read, and there is no order yet: answer ask.kind "standing" before that line');
    Object.defineProperty(asked, key, { get, enumerable: true });
  }
  __named.set(asked, "ask");
  return Object.freeze(asked);
}

// One question to a lock. The host loads the script again for each, so nothing
// a script keeps reaches the next one.
function __quantickAsk(input) {
  __values = input.inputs;
  __declared = { kind: "lock", data: [] };
  __onlyTheQuestion();
  __guardValues();
  __quantickBody();
  if (__lockAnswer === null) __fail("lock() was not called: call it at the top of the script, outside any if");
  const ask = __facts("ask", input.ask);
  if (input.standing !== true) return __answered(__lockAnswer(ask));
  const read = new Set();
  const answer = __lockAnswer(__standing(ask, read));
  const said = __answered(answer);
  return { said, meter: said[0] === "fault" ? null : (answer?.meter ?? null), read: [...read] };
}
