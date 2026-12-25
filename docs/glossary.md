# Glossary

The project's terms, defined once. Contributors start at [CONTRIBUTING.md](../CONTRIBUTING.md).


- **Crate rank**: each crate's level in `RANK` (`crates/guards/src/graph.rs`). A
  crate may only depend on crates of a lower rank, so no cycle can form.
- **Headless**: code with no window, network, async or wall clock, so it runs and
  tests anywhere. Everything below the desktop shell is headless.
- **Shell**: the desktop app (`ui-egui`, with `shell-runtime`, `platform`, `feed` and `gateway`),
  the only code allowed threads, sockets and OS windows.
- **Guard**: a check in `crates/guards` that fails the build when a repository
  rule breaks, such as the dependency direction or a file-size cap.
- **Cap**: a guard's limit, written in `crates/guards/manifest.txt` with
  room above the measurement. It is not raised, and nothing asks for it to
  be lowered.
- **Raise file**: a small file in `crates/guards/raises/` that records one
  branch's change to a docking count, the only numbers that still take one.
- **Docking**: adding a feature through an existing port and its registration;
  [what each addition costs](architecture/docking-shape.md#what-each-addition-costs).
- **Golden test**: a test that compares output for fixed input with a stored
  expected file, so any behaviour change shows up as a diff.
- **Control plane**: the typed interface through which scripts and AI agents
  (over MCP) read and drive the app, the same way the UI does.
