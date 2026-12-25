// Absorption: a level that took heavy aggression and held.
//
// For a bid at row P (the ask is the mirror), inside one closed bar:
//
//   large   sellers hit P with at least `factor` times the bar's median
//           row volume.
//   stuck   price went at most `maxRows` rows below P.
//   held    the resting bid at P at the close is at least `kept` times the
//           bid at P at the open.
//
// A full circle is an absorption the book confirmed, with its final facts.
// A hollow circle is one the tape shows but the book cannot confirm yet:
// "book not final" while its facts may still change, "book not recorded"
// when the book has no answer (no book on this feed, a gap, before the
// book began), "depth unknown at this level" when the book was recorded but
// cannot give this row's depth (outside the levels kept, or a row that
// splits a book bucket). An unknown book is never read as a level that gave way.
// The forming bar's marks are hollow and may change until it closes.
indicator("Absorption", { overlay: true, data: ["footprint", "book"] });

// A saved value is not checked against the bounds: clamp each one here.
const clamp = (value, min, max) => Math.min(Math.max(value, min), max);
const factor = clamp(input.float("Large volume (x median row)", 3, { min: 1, step: 0.5 }), 1, Infinity);
const maxRows = clamp(input.int("Most progress past the level (rows)", 2, { min: 0, max: 20 }), 0, 20);
const kept = clamp(input.float("Depth that must remain (fraction)", 0.5, { min: 0, max: 1, step: 0.05 }), 0, 1);

const fp = footprint;
if (fp !== null && fp.price.length > 0) {
  const sorted = fp.price.map((_, i) => fp.buy[i] + fp.sell[i]).sort((a, b) => a - b);
  const median = sorted[sorted.length >> 1];
  const known = book.state === "observed" || book.state === "held";
  for (let i = 0; i < fp.price.length; i++) {
    const p = fp.price[i];
    for (const side of ["bid", "ask"]) {
      const hit = side === "bid" ? fp.sell[i] : fp.buy[i];
      const stuck = side === "bid" ? low[0] >= p - maxRows * fp.row
                                   : high[0] < p + (maxRows + 1) * fp.row;
      if (!(hit > 0) || hit < factor * median || !stuck) continue;
      const before = known ? book.sizeAt("open", p, fp.row, side) : null;
      const after = known ? book.sizeAt("close", p, fp.row, side) : null;
      const unknown = before === null || after === null;
      // No resting depth at the open: nothing was there to absorb the hits.
      if (before !== null && !(before > 0)) continue;
      if (!unknown && after < kept * before) continue;
      const full = !unknown && book.final;
      const label = full ? "absorbed " + Math.round(hit * 1e8) / 1e8
        : known && unknown && book.final ? "depth unknown at this level"
        : known || book.state === "pending" ? "book not final"
        : "book not recorded";
      const key = "abs:" + time[0] + ":" + side + ":" + p;
      draw.circle(key, { area: "both", at: { time: time[0], price: p + fp.row / 2 },
        radius: 6, color: side === "bid" ? "#2ECC71" : "#E74C3C", filled: full });
      draw.text(key + ":t", { at: { time: time[0], price: p }, text: label, size: "small",
        anchor: side === "bid" ? "below" : "above" });
    }
  }
}
