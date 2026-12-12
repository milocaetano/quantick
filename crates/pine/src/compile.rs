//! Compile passes: arena AST → [`CompiledScript`], everything the
//! interpreter needs with **zero string lookups at eval time**.
//!
//! The §3.4 passes, all running even when earlier ones erred so a script
//! with three problems reports three:
//!
//! 1. **Declaration collection** — the `indicator()` header, the fixed
//!    top-level `plot*` registry, `input.*` extraction (const args only).
//! 2. **Name resolution** — every name to a numbered slot (global or
//!    function-local), unknown names get a did-you-mean note.
//! 3. **Call-site numbering** — every stateful kernel call gets a
//!    [`CallSiteId`]; stateful calls inside loop bodies are refused
//!    (`PINE_STATEFUL_IN_LOOP`), recursion is refused (`PINE_RECURSION`).
//! 4. **Const folding + length check** — windowed kernel lengths must fold
//!    to a positive integer (`PINE_SERIES_LENGTH`), through input defaults.
//! 5. **`max_bars_back` inference** — constant history offsets are measured,
//!    dynamic ones capped by [`MAX_BARS_BACK_CAP`], and every `History` node
//!    gets its own implicit series id.
//! 6. **Unsupported-construct scan** — the §3.1 reject list, each family
//!    with its honest reason.
//!
//! Lookup results live in dense per-node tables (indexed by `NodeId`), which
//! is what "slot resolution" means here — the interpreter never touches a
//! map or a string on the per-bar path.

use std::collections::BTreeSet;

use quantick_indicators::{FillSpec, InputSpec, PlotSpec};

use crate::ast::{Arg, Ast, NodeId, NodeKind, VarMode};
use crate::error::{PineError, Span};
use crate::lexer;
use crate::parser;

#[path = "candle_plots/lower.rs"]
mod candle_lower;
mod declarations;
mod fold;
mod indicator_lengths;
mod resolve;
#[path = "semantics/compile.rs"]
mod semantic_compile;
#[path = "version/compile.rs"]
mod version_compile;

/// Reads deeper than this many bars yield `na` when the offset is dynamic
/// (constant offsets size storage exactly; the cap bounds the dynamic case).
pub const MAX_BARS_BACK_CAP: usize = 500;

/// The largest window a `ta.*` kernel may declare.
///
/// A kernel allocates its ring up front, so an unbounded length is an
/// unbounded allocation: `ta.sma(close, 2000000000)` asks for 16 GB, and a
/// failed allocation *aborts* the process — it does not unwind, so the
/// promise that a runtime failure only disables its own indicator would be
/// broken by a typo. Far above any window a chart uses.
pub const MAX_KERNEL_LENGTH: usize = 100_000;

pub use crate::ir::{CallSiteId, CompiledScript, FunctionInfo, Resolution};

/// Compile source text end to end (lex → parse → passes).
///
/// # Errors
///
/// Every error from every stage, collected; the script loads only if this
/// returns `Ok`.
pub fn compile(source: &str, fallback_title: &str) -> Result<CompiledScript, Vec<PineError>> {
    let lexed = lexer::lex(source)?;
    let (mut ast, root) = parser::parse(&lexed.tokens)?;
    crate::libraries::prepare(&mut ast, lexed.version.is_some_and(|(v, _)| v == 6))?;

    let mut compiler = Compiler::new(ast, root, fallback_title);
    compiler.checked_types.version =
        crate::version::diagnose(lexed.version, &mut compiler.errors, &mut compiler.warnings);

    compiler.collect_reassigned_names();
    compiler.collect_declarations();
    compiler.resolve_and_scan();
    compiler.checked_types = crate::types::validate(
        compiler.checked_types.version,
        &mut compiler.ast,
        compiler.root,
        &mut compiler.resolutions,
        &compiler.functions,
        compiler.global_slots as usize,
        &mut compiler.errors,
    );
    compiler.validate_version_arguments();
    compiler.register_pending_plots();
    compiler.resolve_fills();
    if compiler.errors.is_empty() {
        Ok(compiler.finish())
    } else {
        Err(compiler.errors)
    }
}

/// How many compile errors [`validate`] renders.
pub const VALIDATION_ERROR_LIMIT: usize = 8;

/// Check `source` without running it, as the script editor does after an
/// edit: its declared inputs.
///
/// # Errors
///
/// The first [`VALIDATION_ERROR_LIMIT`] compile errors, rendered by
/// [`render_errors`].
pub fn validate(source: &str, title: &str) -> Result<Vec<InputSpec>, ValidationError> {
    let mut errors = match compile(source, title) {
        Ok(compiled) => return Ok(compiled.inputs),
        Err(errors) => errors,
    };
    errors.truncate(VALIDATION_ERROR_LIMIT);
    let rendered = render_errors(&errors, title, source);
    Err(ValidationError { errors, rendered })
}

/// The compile errors [`validate`] found, kept typed and rendered once.
#[derive(Debug, Clone, PartialEq)]
pub struct ValidationError {
    errors: Vec<PineError>,
    rendered: String,
}

impl ValidationError {
    /// The shown compile errors, at most [`VALIDATION_ERROR_LIMIT`].
    #[must_use]
    pub fn errors(&self) -> &[PineError] {
        &self.errors
    }
}

impl std::fmt::Display for ValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.rendered)
    }
}

impl std::error::Error for ValidationError {}

/// `errors` rendered against `file`, one after another on their own lines.
pub fn render_errors(errors: &[PineError], file: &str, source: &str) -> String {
    let rendered = errors.iter().map(|error| error.render(file, source));
    rendered.collect::<Vec<_>>().join("\n")
}

/// What a queued pass-1 call turns into once names resolve.
#[derive(Debug, Clone, Copy)]
enum PendingPlot {
    /// `plot(...)`.
    Plot,
    Candle {
        is_bar: bool,
    },
    /// `hline(...)` — a plot column of a constant value.
    Hline,
    /// `plotshape(...)` / `plotchar(...)`.
    Shape {
        is_char: bool,
    },
}

struct Compiler {
    ast: Ast,
    root: NodeId,
    errors: Vec<PineError>,
    warnings: Vec<PineError>,
    title: String,
    short_title: Option<String>,
    overlay: bool,
    inputs: Vec<InputSpec>,
    plots: Vec<PlotSpec>,
    candle_plots: Vec<quantick_indicators::CandlePlotSpec>,
    resolutions: Vec<Resolution>,
    checked_types: crate::types::Checked,
    call_sites: Vec<Option<CallSiteId>>,
    plot_of_call: Vec<Option<usize>>,
    input_of_call: Vec<Option<usize>>,
    history_series: Vec<Option<u32>>,
    functions: Vec<FunctionInfo>,
    function_names: Vec<String>,
    global_slots: u32,
    slot_modes: Vec<VarMode>,
    call_site_count: u32,
    history_series_count: u32,
    max_bars_back: usize,
    /// Global declaration RHS by slot, for const folding through names.
    global_init: Vec<Option<NodeId>>,
    /// Slots reassigned anywhere (`:=`): never const-foldable.
    reassigned: Vec<bool>,
    /// `fill(...)` calls, resolved after name resolution (their plot-handle
    /// arguments need the global-init map).
    pending_fills: Vec<(NodeId, Vec<Arg>)>,
    fills: Vec<FillSpec>,
    /// Every name that appears on the left of a `:=`, collected from the
    /// whole arena before the walk. Filling `reassigned` during the walk made
    /// the answer depend on textual order: a `:=` *after* the use folded the
    /// value anyway, so `var len = 9` / `ta.sma(close, len)` / `len := len+1`
    /// compiled clean and pinned bar 0's window forever.
    reassigned_names: BTreeSet<String>,
    /// Plot and shape calls found in pass 1, registered after name
    /// resolution so their arguments can fold through names.
    pending_plots: Vec<(NodeId, Vec<Arg>, PendingPlot)>,
}

impl Compiler {
    fn new(ast: Ast, root: NodeId, fallback_title: &str) -> Self {
        let n = ast.len();
        Self {
            ast,
            root,
            errors: Vec::new(),
            warnings: Vec::new(),
            title: fallback_title.to_owned(),
            short_title: None,
            overlay: false,
            inputs: Vec::new(),
            plots: Vec::new(),
            candle_plots: Vec::new(),
            pending_plots: Vec::new(),
            resolutions: vec![Resolution::None; n],
            checked_types: crate::types::Checked::default(),
            call_sites: vec![None; n],
            plot_of_call: vec![None; n],
            input_of_call: vec![None; n],
            history_series: vec![None; n],
            functions: Vec::new(),
            function_names: Vec::new(),
            global_slots: 0,
            slot_modes: Vec::new(),
            call_site_count: 0,
            history_series_count: 0,
            max_bars_back: 1,
            global_init: Vec::new(),
            reassigned: Vec::new(),
            pending_fills: Vec::new(),
            fills: Vec::new(),
            reassigned_names: BTreeSet::new(),
        }
    }

    fn finish(self) -> CompiledScript {
        let mut compiled = CompiledScript {
            program: crate::ir::program::Program::default(),
            version: self.checked_types.version,
            ast: self.ast,
            root: self.root,
            title: self.title,
            short_title: self.short_title,
            overlay: self.overlay,
            inputs: self.inputs,
            plots: self.plots,
            candle_plots: self.candle_plots,
            fills: self.fills,
            warnings: self.warnings,
            resolutions: self.resolutions,
            types: self.checked_types,
            call_sites: self.call_sites,
            plot_of_call: self.plot_of_call,
            input_of_call: self.input_of_call,
            history_series: self.history_series,
            functions: self.functions,
            global_slots: self.global_slots as usize,
            slot_modes: self.slot_modes,
            call_site_count: self.call_site_count as usize,
            history_series_count: self.history_series_count as usize,
            max_bars_back: self.max_bars_back,
        };
        compiled.program = crate::ir::program::Program::lower(&compiled);
        compiled
    }

    // ---- helpers over the arena ------------------------------------------

    fn kind(&self, id: NodeId) -> &NodeKind {
        &self.ast.node(id).kind
    }

    fn span(&self, id: NodeId) -> Span {
        self.ast.node(id).span
    }

    /// The dotted name of a callee: `Name` or `Name.field` (one level —
    /// deeper chains are object method calls, resolved at eval).
    fn callee_name(&self, callee: NodeId) -> Option<String> {
        match self.kind(callee) {
            NodeKind::Name(name) => Some(name.clone()),
            NodeKind::Member { object, field } => match self.kind(*object) {
                NodeKind::Name(namespace) => Some(format!("{namespace}.{field}")),
                _ => None,
            },
            _ => None,
        }
    }

    fn arg<'a>(&self, args: &'a [Arg], position: usize, name: &str) -> Option<&'a Arg> {
        args.iter()
            .find(|a| a.name.as_deref() == Some(name))
            .or_else(|| args.iter().filter(|a| a.name.is_none()).nth(position))
    }
}
