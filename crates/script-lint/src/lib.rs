//! Error checking for a JavaScript script as it is typed: [`check`] takes the
//! source and answers its syntax errors and unknown names, without running it.
//!
//! The parser and the name resolver are oxc's. What a script may use is read
//! from the script model's own files, `quantick.d.ts` and the host prelude, so
//! it cannot drift from them.
//!
//! Lines and columns are 1-based; columns count characters, not bytes.

mod colours;

pub use colours::{Class, Colours, Span as ColourSpan};

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    ArrowFunctionExpression, AwaitExpression, BindingPattern, Declaration, Expression,
    ForOfStatement, Function, ImportDeclaration, ImportExpression, Program, Statement,
    StaticMemberExpression, TSSignature, TSType,
};
use oxc_ast_visit::{Visit, walk};
use oxc_diagnostics::OxcDiagnostic;
use oxc_parser::{ParseOptions, Parser, ParserReturn};
use oxc_semantic::{ScopeFlags, Semantic, SemanticBuilder};
use oxc_span::{GetSpan, SourceType, Span};
use quantick_indicators::javascript::PRELUDE;
use quantick_indicators::script_runtime::CONTRACT;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The globals the script sandbox offers on top of the script model's names.
/// `script-js`'s tests hold this list to what the engine really has.
pub const JS_GLOBALS: &[&str] = &[
    "AggregateError",
    "Array",
    "ArrayBuffer",
    "Atomics",
    "BigInt",
    "BigInt64Array",
    "BigUint64Array",
    "Boolean",
    "DataView",
    "DisposableStack",
    "Error",
    "EvalError",
    "Float16Array",
    "Float32Array",
    "Float64Array",
    "Infinity",
    "Int16Array",
    "Int32Array",
    "Int8Array",
    "InternalError",
    "Iterator",
    "JSON",
    "Map",
    "Math",
    "NaN",
    "Number",
    "Object",
    "RangeError",
    "ReferenceError",
    "Reflect",
    "RegExp",
    "Set",
    "SharedArrayBuffer",
    "String",
    "SuppressedError",
    "Symbol",
    "SyntaxError",
    "TypeError",
    "URIError",
    "Uint16Array",
    "Uint32Array",
    "Uint8Array",
    "Uint8ClampedArray",
    "WeakMap",
    "WeakSet",
    "decodeURI",
    "decodeURIComponent",
    "encodeURI",
    "encodeURIComponent",
    "escape",
    "globalThis",
    "isFinite",
    "isNaN",
    "parseFloat",
    "parseInt",
    "undefined",
    "unescape",
];

/// The host runs a script in strict mode; the checker parses it the same way.
const STRICT: &str = "\"use strict\";\n";

/// How bad a finding is.
#[derive(
    Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// The script will not load.
    Error,
    /// It loads, and may stop when it reaches this.
    Warning,
}

/// One finding, from its first character to just past its last.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Diagnostic {
    pub line: u32,
    pub column: u32,
    pub end_line: u32,
    pub end_column: u32,
    pub severity: Severity,
    pub message: String,
}

/// The longest source [`check`] reads; a script may not be longer.
pub const MAX_BYTES: usize = 64 * 1024;

/// Stack for the parser, which recurses once per level of nesting: enough for
/// a source of [`MAX_BYTES`] that only opens. A thread's stack is reserved,
/// and only the pages a check reaches are ever committed.
const STACK_BYTES: usize = 256 * 1024 * 1024;

/// The most findings a check answers.
pub const MAX_FINDINGS: usize = 100;

/// The findings in `source`, errors first, each group in source order: the
/// first [`MAX_FINDINGS`]. A fault of the checker itself is a warning, since
/// it says nothing against the script.
#[must_use]
pub fn check(source: &str) -> Vec<Diagnostic> {
    if source.len() > MAX_BYTES {
        let message = format!("a script holds at most {MAX_BYTES} bytes");
        return vec![unread(Severity::Error, message)];
    }
    // A fault of the checker says nothing against the script.
    on_deep_stack(|| read(source))
        .unwrap_or_else(|why| vec![unread(Severity::Warning, why.to_string())])
}

/// What a script asking for a promise is told.
pub const NO_PROMISES: &str =
    "`async`, `await` and `import` are not available: a script runs to its end on each bar";

/// The longest source [`first_promise`] parses: a script of [`MAX_BYTES`] as
/// the host wraps it, with room to spare, and no more than the stack holds.
pub const MAX_WRAPPED_BYTES: usize = 2 * MAX_BYTES;

/// The first place `source` asks for a promise, for the engine to refuse at
/// load: an `async` function, an `await` or an `import`. A source too broken
/// to parse answers its first syntax error, and one that could not be read is
/// refused too, so nothing passes unread; so is one of those words in a source
/// over [`MAX_WRAPPED_BYTES`].
#[must_use]
pub fn first_promise(source: &str) -> Option<Diagnostic> {
    // None of the three words can be written with escapes.
    if !["async", "await", "import"]
        .iter()
        .any(|word| source.contains(word))
    {
        return None;
    }
    if source.len() > MAX_WRAPPED_BYTES {
        let message = format!(
            "a script this long cannot use `async`, `await` or `import`, even in a comment: keep it under {MAX_BYTES} bytes"
        );
        return Some(unread(Severity::Error, message));
    }
    let found = on_deep_stack(|| {
        let allocator = Allocator::default();
        let parsed = parse(&allocator, source);
        let mut promises = Promises::default();
        promises.visit_program(&parsed.program);
        match promises.spans.iter().map(|span| span.start).min() {
            Some(start) => Some((start as usize, NO_PROMISES.to_owned())),
            None if parsed.program.body.is_empty() => (parsed.diagnostics.iter().next())
                .map(|error| (label(error).0, error.message.to_string())),
            None => None,
        }
    });
    match found {
        Ok(found) => found.map(|(start, message)| {
            let (line, column) = Lines::new(source).at(start.saturating_sub(STRICT.len()));
            Diagnostic {
                line,
                column,
                end_line: line,
                end_column: column,
                severity: Severity::Error,
                message,
            }
        }),
        Err(why) => Some(unread(Severity::Error, why.to_string())),
    }
}

/// Why a source was not read.
#[derive(Debug)]
enum Unread {
    /// The parser panicked.
    Panicked,
    /// The system gave no thread to read on.
    NoThread(std::io::Error),
}

impl std::fmt::Display for Unread {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the script could not be checked")?;
        match self {
            Self::Panicked => Ok(()),
            Self::NoThread(error) => write!(f, ": {error}"),
        }
    }
}

impl std::error::Error for Unread {}

/// The parser and the passes over its tree recurse once per level of nesting,
/// so they run on a thread with [`STACK_BYTES`] of stack, joined here.
fn on_deep_stack<T: Send>(work: impl FnOnce() -> T + Send) -> Result<T, Unread> {
    std::thread::scope(|scope| {
        let worker = std::thread::Builder::new()
            .stack_size(STACK_BYTES)
            .spawn_scoped(scope, work)
            .map_err(Unread::NoThread)?;
        // A panic is answered, not passed on: the process goes on.
        worker.join().map_err(|_| Unread::Panicked)
    })
}

/// `source` as the host runs it, parsed; offsets are [`STRICT`] longer.
fn parse<'a>(allocator: &'a Allocator, source: &str) -> ParserReturn<'a> {
    parser(allocator, source).parse()
}

/// The parser over `source` as the host runs it.
fn parser<'a>(allocator: &'a Allocator, source: &str) -> Parser<'a> {
    let text = allocator.alloc_str(&format!("{STRICT}{source}"));
    let options = ParseOptions {
        // The host runs the script as a function's body.
        allow_return_outside_function: true,
        parse_regular_expression: true,
        ..ParseOptions::default()
    };
    Parser::new(allocator, text, SourceType::script()).with_options(options)
}

/// Where a tree asks for a promise.
#[derive(Default)]
struct Promises {
    spans: Vec<Span>,
}

impl<'ast> Visit<'ast> for Promises {
    fn visit_function(&mut self, function: &Function<'ast>, flags: ScopeFlags) {
        if function.r#async {
            self.spans.push(function.span);
        }
        walk::walk_function(self, function, flags);
    }
    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'ast>) {
        if arrow.r#async {
            self.spans.push(arrow.span);
        }
        walk::walk_arrow_function_expression(self, arrow);
    }
    fn visit_await_expression(&mut self, expression: &AwaitExpression<'ast>) {
        self.spans.push(expression.span);
        walk::walk_await_expression(self, expression);
    }
    fn visit_for_of_statement(&mut self, statement: &ForOfStatement<'ast>) {
        if statement.r#await {
            self.spans.push(statement.span);
        }
        walk::walk_for_of_statement(self, statement);
    }
    fn visit_import_expression(&mut self, expression: &ImportExpression<'ast>) {
        self.spans.push(expression.span);
        walk::walk_import_expression(self, expression);
    }
    fn visit_import_declaration(&mut self, declaration: &ImportDeclaration<'ast>) {
        self.spans.push(declaration.span);
        walk::walk_import_declaration(self, declaration);
    }
}

/// The one finding of a source that was not read.
fn unread(severity: Severity, message: String) -> Diagnostic {
    Diagnostic {
        line: 1,
        column: 1,
        end_line: 1,
        end_column: 1,
        severity,
        message,
    }
}

fn read(source: &str) -> Vec<Diagnostic> {
    let allocator = Allocator::default();
    let parsed = parse(&allocator, source);
    let built = SemanticBuilder::new()
        .with_check_syntax_error(true)
        .with_build_nodes(true)
        .build(&parsed.program);

    let mut found: BTreeSet<(Severity, usize, usize, String)> = BTreeSet::new();
    let offset = |at: usize| at.saturating_sub(STRICT.len()).min(source.len());
    for error in parsed.diagnostics.iter().chain(built.diagnostics.iter()) {
        let (start, end) = label(error);
        found.insert((
            Severity::Error,
            offset(start),
            offset(end),
            error.message.to_string(),
        ));
    }
    let mut promises = Promises::default();
    promises.visit_program(&parsed.program);
    for span in promises.spans {
        let (start, end) = (span.start as usize, span.end as usize);
        found.insert((
            Severity::Error,
            offset(start),
            offset(end),
            NO_PROMISES.to_owned(),
        ));
    }
    for (name, span) in unknown_names(&parsed.program, &built.semantic) {
        let message = format!("unknown name `{name}`");
        let (start, end) = (span.start as usize, span.end as usize);
        found.insert((Severity::Warning, offset(start), offset(end), message));
    }

    let lines = Lines::new(source);
    (found.into_iter().take(MAX_FINDINGS))
        .map(|(severity, start, end, message)| {
            let (line, column) = lines.at(start);
            let (end_line, end_column) = lines.at(end);
            Diagnostic {
                line,
                column,
                end_line,
                end_column,
                severity,
                message,
            }
        })
        .collect()
}

/// The bytes of the parser's furthest label: where it noticed the fault, past
/// what that fault clashes with.
fn label(error: &OxcDiagnostic) -> (usize, usize) {
    let furthest = error.labels.iter().max_by_key(|label| label.offset());
    furthest.map_or((0, 0), |label| {
        let start = label.offset() as usize;
        (start, start + label.len() as usize)
    })
}

/// Byte offsets to lines and columns.
struct Lines<'a> {
    source: &'a str,
    starts: Vec<usize>,
}

impl<'a> Lines<'a> {
    fn new(source: &'a str) -> Self {
        let breaks = source.match_indices('\n').map(|(at, _)| at + 1);
        Self {
            source,
            starts: std::iter::once(0).chain(breaks).collect(),
        }
    }

    /// The line and column of byte `offset`, floored to a character boundary.
    fn at(&self, offset: usize) -> (u32, u32) {
        let offset = self.source.floor_char_boundary(offset);
        let line = self.starts.partition_point(|&start| start <= offset);
        let start = self.starts[line - 1];
        let before = self.source[start..offset].chars();
        // A byte order mark is not a column the trader sees.
        let column = before.filter(|&c| c != '\u{feff}').count() + 1;
        let number = |value| u32::try_from(value).unwrap_or(u32::MAX);
        (number(line), number(column))
    }
}

/// What the script model offers: its names, and the members of each object
/// `quantick.d.ts` spells out (`ta`, `input`, ...).
struct Model {
    names: BTreeSet<String>,
    members: BTreeMap<String, BTreeSet<String>>,
}

fn model() -> &'static Model {
    static MODEL: OnceLock<Model> = OnceLock::new();
    MODEL.get_or_init(|| {
        let mut model = Model {
            // The host runs the script as a function's body, so it has its
            // `arguments`.
            names: (JS_GLOBALS.iter().chain(&["arguments"]))
                .map(|&name| name.to_owned())
                .collect(),
            members: BTreeMap::new(),
        };
        let allocator = Allocator::default();
        let prelude = Parser::new(&allocator, PRELUDE, SourceType::script()).parse();
        let built = SemanticBuilder::new().build(&prelude.program);
        let scoping = built.semantic.scoping();
        for name in scoping.get_bindings(scoping.root_scope_id()).keys() {
            model.names.insert(name.to_string());
        }
        let contract = Parser::new(&allocator, CONTRACT, SourceType::d_ts()).parse();
        for statement in &contract.program.body {
            declare(&mut model, statement);
        }
        model
    })
}

/// Take one `declare` statement of the type file into `model`.
fn declare(model: &mut Model, statement: &Statement<'_>) {
    match statement.as_declaration() {
        Some(Declaration::FunctionDeclaration(function)) => {
            if let Some(id) = &function.id {
                model.names.insert(id.name.to_string());
            }
        }
        Some(Declaration::VariableDeclaration(variable)) => {
            for declarator in &variable.declarations {
                let BindingPattern::BindingIdentifier(id) = &declarator.id else {
                    continue;
                };
                model.names.insert(id.name.to_string());
                let annotation = declarator.type_annotation.as_ref();
                let Some(TSType::TSTypeLiteral(literal)) = annotation.map(|a| &a.type_annotation)
                else {
                    continue;
                };
                let members = (literal.members.iter())
                    .filter_map(|member| match member {
                        TSSignature::TSPropertySignature(p) => p.key.static_name(),
                        TSSignature::TSMethodSignature(m) => m.key.static_name(),
                        _ => None,
                    })
                    .filter_map(|name| name.as_str().map(str::to_owned))
                    .collect();
                model.members.insert(id.name.to_string(), members);
            }
        }
        _ => {}
    }
}

/// Names the script reads that neither it nor the script model declares, and
/// members the script model's objects do not have.
fn unknown_names(program: &Program<'_>, semantic: &Semantic<'_>) -> Vec<(String, Span)> {
    let model = model();
    let scoping = semantic.scoping();
    let mut unknown = Vec::new();
    // Where the script reaches for one of the model's objects, not its own.
    let mut objects = BTreeSet::new();
    for (name, references) in scoping.root_unresolved_references() {
        let name = name.as_str();
        for &reference in references.iter() {
            let node = scoping.get_reference(reference).node_id();
            let span = semantic.nodes().get_node(node).kind().span();
            if !model.names.contains(name) {
                unknown.push((name.to_owned(), span));
            } else if model.members.contains_key(name) {
                objects.insert(span.start);
            }
        }
    }
    let mut members = Members {
        model,
        objects,
        unknown: &mut unknown,
    };
    members.visit_program(program);
    unknown
}

struct Members<'a> {
    model: &'static Model,
    objects: BTreeSet<u32>,
    unknown: &'a mut Vec<(String, Span)>,
}

impl<'ast> Visit<'ast> for Members<'_> {
    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'ast>) {
        if let Expression::Identifier(object) = &member.object
            && self.objects.contains(&object.span.start)
            && let Some(members) = self.model.members.get(object.name.as_str())
            && !members.contains(member.property.name.as_str())
        {
            let name = format!("{}.{}", object.name, member.property.name);
            self.unknown.push((name, member.property.span));
        }
        walk::walk_static_member_expression(self, member);
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
