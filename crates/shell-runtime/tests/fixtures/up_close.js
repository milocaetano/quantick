// Buys the first up close while flat.
const meta = { kind: "strategy", title: "Buy an up close", reads: { position: true } };

function onBar({ bar, position }) {
  if (position.side === "flat" && Number(bar.close) > Number(bar.open)) {
    return { order: { side: "buy", text: "up close" } };
  }
}
