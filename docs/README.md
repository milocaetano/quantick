# Documentation index

Each document here is a contract or a guide for the code as it is today.
Finished plans, audits and evidence records live in git history. For what
exists, ask the code: the control registry is authoritative, and the generated
files below are rendered from it. New here? Read [`../README.md`](../README.md),
[`START_HERE.md`](START_HERE.md), [`architecture.md`](architecture.md),
[`handover.md`](handover.md) and [`../CONTRIBUTING.md`](../CONTRIBUTING.md);
an AI agent starts at [`../AGENTS.md`](../AGENTS.md).

| Area | Documents |
| --- | --- |
| Building and changing the code | [`development.md`](development.md), [`dev-machine.md`](dev-machine.md), [`architecture/sizes.md`](architecture/sizes.md), [ADRs](architecture/decisions/) |
| Working with agents | [`agentic-development.md`](agentic-development.md), [`workflow/delivery.md`](workflow/delivery.md), [`ui-harness/hook-prose.md`](ui-harness/hook-prose.md), [`ui-harness/report-scroll.md`](ui-harness/report-scroll.md) |
| Control plane and MCP | [`control-plane/README.md`](control-plane/README.md) (its own index and precedence): contract, transport ADR, threat model, schema compatibility, text notes; generated [capability inventory](control-plane/capability-inventory.md), [retry matrix](control-plane/retry-matrix.md) and [UI behaviour matrix](control-plane/ui-behaviour-matrix.md). Wire schemas: [`../schemas/control/`](../schemas/control/) |
| Feeds, replay and plugins | [`plugins/PROTOCOL.md`](plugins/PROTOCOL.md), [`design/deal-recording.md`](design/deal-recording.md), [`market-replay.md`](market-replay.md), [`liquidity-map.md`](liquidity-map.md) |
| Scripting and indicators | [`pine-dialect.md`](pine-dialect.md), [`pine-parity.md`](pine-parity.md), [`indicators/pine-library.md`](indicators/pine-library.md), [`indicators/pine-library-editor.md`](indicators/pine-library-editor.md), [`strategy-describe.md`](strategy-describe.md) |
| Appearance and chart surfaces | [`appearance.md`](appearance.md), [`design/appearance-inventory.md`](design/appearance-inventory.md), [tab strip colour decision](ux/layout-appearance-2026-11-06/README.md), [`candle-appearance.md`](candle-appearance.md), [`ux/native-market-titlebar.md`](ux/native-market-titlebar.md), [`ux/paper-trading.md`](ux/paper-trading.md), [`ux/strategy-anchors.md`](ux/strategy-anchors.md) |
| Performance contracts | [`quality/live-envelope.md`](quality/live-envelope.md), [`quality/session-length.md`](quality/session-length.md), [`quality/counted-budgets.md`](quality/counted-budgets.md), [`quality/native-indicator-boundary.md`](quality/native-indicator-boundary.md) |
