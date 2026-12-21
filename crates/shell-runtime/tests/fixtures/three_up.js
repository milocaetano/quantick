// Rings when a bar closes up after two bars that closed up.
const meta = { kind: "alarm", title: "Three up closes", reads: { bars: 2 } };
const params = { run: 3 };

function onBar({ bar, bars, state, params }) {
  const up = (b) => Number(b.close) > Number(b.open);
  const rings = (state && state.rings) || 0;
  if (bars.length === params.run - 1 && bars.every(up) && up(bar)) {
    const text = `${params.run} up closes at ${bar.close}, ring ${rings + 1}`;
    return { state: { rings: rings + 1 }, ring: { side: "buy", text } };
  }
  return null;
}
