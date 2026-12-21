// Buys the first up close while flat.
strategy("Buy an up close");
if (position.side === "flat" && close[0] > open[0]) alert("up close", { side: "buy" });
