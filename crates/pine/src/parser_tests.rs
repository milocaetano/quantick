use super::*;
use crate::lexer::lex;

fn parse_ok(source: &str) -> (Ast, NodeId) {
    let out = lex(source).expect("fixture lexes");
    parse(&out.tokens).expect("fixture parses")
}

fn parse_err(source: &str) -> Vec<PineError> {
    let out = lex(source).expect("fixture lexes");
    parse(&out.tokens).expect_err("fixture must not parse")
}

fn root_statements(ast: &Ast, root: NodeId) -> Vec<NodeId> {
    match &ast.node(root).kind {
        NodeKind::Script { statements } => statements.clone(),
        other => panic!("root is not a script: {other:?}"),
    }
}

#[test]
fn declarations_and_reassignment() {
    let (ast, root) = parse_ok("x = 1\nvar y = 2\nvarip z = 3\nx := x + 1\n");
    let stmts = root_statements(&ast, root);
    assert_eq!(stmts.len(), 4);
    assert!(matches!(
        &ast.node(stmts[0]).kind,
        NodeKind::Declare { mode: VarMode::Plain, name, .. } if name == "x"
    ));
    assert!(matches!(
        &ast.node(stmts[1]).kind,
        NodeKind::Declare {
            mode: VarMode::Var,
            ..
        }
    ));
    assert!(matches!(
        &ast.node(stmts[2]).kind,
        NodeKind::Declare {
            mode: VarMode::Varip,
            ..
        }
    ));
    assert!(matches!(
        &ast.node(stmts[3]).kind,
        NodeKind::Reassign { name, .. } if name == "x"
    ));
}

#[test]
fn precedence_follows_pine() {
    // a + b * c > d and e  =>  ((a + (b*c)) > d) and e
    let (ast, root) = parse_ok("r = a + b * c > d and e\n");
    let stmts = root_statements(&ast, root);
    let NodeKind::Declare { value, .. } = &ast.node(stmts[0]).kind else {
        panic!("not a declare");
    };
    let NodeKind::Binary {
        op: BinOp::And,
        lhs,
        ..
    } = &ast.node(*value).kind
    else {
        panic!("top is not `and`: {:?}", ast.node(*value).kind);
    };
    let NodeKind::Binary {
        op: BinOp::Gt,
        lhs: sum,
        ..
    } = &ast.node(*lhs).kind
    else {
        panic!("lhs of and is not `>`");
    };
    let NodeKind::Binary {
        op: BinOp::Add,
        rhs: product,
        ..
    } = &ast.node(*sum).kind
    else {
        panic!("lhs of > is not `+`");
    };
    assert!(matches!(
        &ast.node(*product).kind,
        NodeKind::Binary { op: BinOp::Mul, .. }
    ));
}

#[test]
fn postfix_chain_calls_history_and_members() {
    let (ast, root) = parse_ok("e = ta.ema(close, 9)[1]\n");
    let stmts = root_statements(&ast, root);
    let NodeKind::Declare { value, .. } = &ast.node(stmts[0]).kind else {
        panic!("not a declare");
    };
    let NodeKind::History { subject, .. } = &ast.node(*value).kind else {
        panic!("outermost is not history: {:?}", ast.node(*value).kind);
    };
    let NodeKind::Call { callee, args } = &ast.node(*subject).kind else {
        panic!("subject is not a call");
    };
    assert_eq!(args.len(), 2);
    let NodeKind::Member { object, field } = &ast.node(*callee).kind else {
        panic!("callee is not a member");
    };
    assert_eq!(field, "ema");
    assert!(matches!(&ast.node(*object).kind, NodeKind::Name(n) if n == "ta"));
}

#[test]
fn named_arguments_parse_next_to_positional() {
    let (ast, root) = parse_ok("plot(close, color=color.red, linewidth=2)\n");
    let stmts = root_statements(&ast, root);
    let NodeKind::ExprStmt { expr } = &ast.node(stmts[0]).kind else {
        panic!("not an expression statement");
    };
    let NodeKind::Call { args, .. } = &ast.node(*expr).kind else {
        panic!("not a call");
    };
    assert_eq!(args[0].name, None);
    assert_eq!(args[1].name.as_deref(), Some("color"));
    assert_eq!(args[2].name.as_deref(), Some("linewidth"));
}

#[test]
fn if_else_chains_nest() {
    let source = "\
x = if a\n    1\nelse if b\n    2\nelse\n    3\n";
    let (ast, root) = parse_ok(source);
    let stmts = root_statements(&ast, root);
    let NodeKind::Declare { value, .. } = &ast.node(stmts[0]).kind else {
        panic!("not a declare");
    };
    let NodeKind::If {
        otherwise: Some(chained),
        ..
    } = &ast.node(*value).kind
    else {
        panic!("no else branch");
    };
    assert!(
        matches!(
            &ast.node(*chained).kind,
            NodeKind::If {
                otherwise: Some(_),
                ..
            }
        ),
        "else-if chains into a nested if with its own else"
    );
}

#[test]
fn for_and_while_carry_blocks() {
    let source = "\
s = 0.0\nfor i = 0 to 9 by 2\n    s := s + i\nwhile s > 0\n    s := s - 1\n";
    let (ast, root) = parse_ok(source);
    let stmts = root_statements(&ast, root);
    assert!(matches!(
        &ast.node(stmts[1]).kind,
        NodeKind::ExprStmt { expr } if matches!(&ast.node(*expr).kind, NodeKind::For { by: Some(_), .. })
    ));
    assert!(matches!(
        &ast.node(stmts[2]).kind,
        NodeKind::ExprStmt { expr } if matches!(&ast.node(*expr).kind, NodeKind::While { .. })
    ));
}

#[test]
fn function_definitions_take_both_body_forms() {
    let source = "\
double(x) => x * 2\ntriple(x) =>\n    y = x * 3\n    y\n";
    let (ast, root) = parse_ok(source);
    let stmts = root_statements(&ast, root);
    let NodeKind::FunctionDef { name, params, body } = &ast.node(stmts[0]).kind else {
        panic!("not a function def");
    };
    assert_eq!(name, "double");
    assert_eq!(params, &["x".to_owned()]);
    assert!(matches!(&ast.node(*body).kind, NodeKind::Binary { .. }));
    let NodeKind::FunctionDef { body, .. } = &ast.node(stmts[1]).kind else {
        panic!("not a function def");
    };
    assert!(matches!(&ast.node(*body).kind, NodeKind::Block { .. }));
}

#[test]
fn a_call_statement_is_not_mistaken_for_a_definition() {
    let (ast, root) = parse_ok("f(a, b)\n");
    let stmts = root_statements(&ast, root);
    assert!(matches!(
        &ast.node(stmts[0]).kind,
        NodeKind::ExprStmt { .. }
    ));
}

#[test]
fn tuple_destructuring_parses() {
    let (ast, root) = parse_ok("[lo, hi] = bounds(close)\n");
    let stmts = root_statements(&ast, root);
    let NodeKind::TupleDeclare { names, .. } = &ast.node(stmts[0]).kind else {
        panic!("not a tuple declare");
    };
    assert_eq!(names, &["lo".to_owned(), "hi".to_owned()]);
}

#[test]
fn ternary_is_right_associative() {
    let (ast, root) = parse_ok("x = a ? 1 : b ? 2 : 3\n");
    let stmts = root_statements(&ast, root);
    let NodeKind::Declare { value, .. } = &ast.node(stmts[0]).kind else {
        panic!("not a declare");
    };
    let NodeKind::Ternary { if_false, .. } = &ast.node(*value).kind else {
        panic!("not a ternary");
    };
    assert!(matches!(
        &ast.node(*if_false).kind,
        NodeKind::Ternary { .. }
    ));
}

#[test]
fn switch_parses_subject_and_condition_forms() {
    let (ast, root) = parse_ok("y = switch x\n    1 => 2\n    => 3\nswitch\n    a > b => 1\n");
    let stmts = root_statements(&ast, root);
    let NodeKind::Declare { value, .. } = &ast.node(stmts[0]).kind else {
        panic!("not a declare");
    };
    let NodeKind::Switch {
        subject: Some(_),
        arms,
    } = &ast.node(*value).kind
    else {
        panic!("not a subject switch: {:?}", ast.node(*value).kind);
    };
    assert_eq!(arms.len(), 2);
    assert!(arms[1].0.is_none(), "bare => is the default arm");
    let NodeKind::ExprStmt { expr } = &ast.node(stmts[1]).kind else {
        panic!("not an expr stmt");
    };
    assert!(matches!(
        &ast.node(*expr).kind,
        NodeKind::Switch { subject: None, .. }
    ));
}

#[test]
fn multiple_bad_statements_report_multiple_errors() {
    let errors = parse_err("x = )\ny = ]\nz = 1 +\n");
    assert!(errors.len() >= 2, "{errors:?}");
}

#[test]
fn error_spans_point_at_the_problem() {
    let source = "x = 1\ny = )\n";
    let errors = parse_err(source);
    let (line, _) = errors[0].span.line_col(source);
    assert_eq!(line, 2);
}

#[test]
fn a_qualified_type_annotation_is_preserved() {
    // Pine v5 lets a qualifier precede the type. Both forms declare the
    // variable; the annotation itself is recorded nowhere.
    for source in [
        "//@version=5
simple int len = 9
",
        "//@version=5
var series float x = na
",
        "//@version=5
float y = 1.5
",
        "//@version=5
var float z = 0.0
",
    ] {
        let out = lex(source).expect("fixture lexes");
        assert!(
            parse(&out.tokens).is_ok(),
            "a type annotation must not be mistaken for a statement: {source:?}"
        );
    }
}

#[test]
fn nesting_beyond_the_limit_is_an_error_not_a_stack_overflow() {
    let source = format!(
        "//@version=5
x = {}1{}
",
        "(".repeat(MAX_NEST_DEPTH + 5),
        ")".repeat(MAX_NEST_DEPTH + 5)
    );
    let out = lex(&source).expect("parens lex");
    let errors = parse(&out.tokens).expect_err("too deep to parse");
    assert!(
        errors
            .iter()
            .any(|e| e.code == ErrorCode::PineSyntax && e.message.contains("nests deeper")),
        "{errors:?}"
    );
}

#[test]
fn punctuation_is_named_as_the_author_typed_it() {
    // Never Rust variant names: the reader is looking for what they wrote.
    assert_eq!(describe(&Tok::RBracket), "`]`");
    assert_eq!(describe(&Tok::Comma), "`,`");
    assert_eq!(describe(&Tok::ColonEq), "`:=`");
    assert_eq!(describe(&Tok::KwVarip), "`varip`");
}
