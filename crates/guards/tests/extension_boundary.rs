//! Independent source specimens exercise the registered guard and compiled CLI.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "../src/scratch_dir.rs"]
mod scratch_dir;

use std::fs;
use std::process::Command;

use quantick_guards::type_size::{fields, spread};
use quantick_guards::{
    GUARDS, app_lines, direct_paint, extension_boundary as boundary, graph, ui_free, ui_tests,
    window_reach,
};
use scratch_dir::ScratchDir;

const SOURCE: &str = "\
pub struct QuantickApp { window: usize, }
impl QuantickApp {
    fn existing(&self) {}
}
pub struct ChartState { bars: usize, }
impl ChartState {
    fn existing(&self) {}
}
pub struct IndicatorRegistry {
    kinds: Vec<Kind>,
    operators: Set<Target>,
    files: Vec<File>,
    hidden: Vec<Target>,
    styles: Vec<Style>,
}
pub trait IndicatorHost {
    fn add(&mut self, source: IndicatorSource) -> SlotId;
    fn remove(&mut self, slot: SlotId);
}
";

// Written independently of inventory(), including literal caps: one declaration
// line and three implementation lines per root in SOURCE.
const SHAPES: &str = "\
!shape QuantickApp\tpub|struct |window : usize
!shape ChartState\tpub|struct |bars : usize
!shape IndicatorRegistry\tpub|struct |kinds : Vec < Kind >|operators : Set < Target >|files : Vec < File >|hidden : Vec < Target >|styles : Vec < Style >
!shape IndicatorHost\tpub|trait |fn add ( & mut self , source : IndicatorSource ) -> SlotId ;|fn remove ( & mut self , slot : SlotId ) ;
";

/// The root caps, written after [`SHAPES`] into the one baseline.
const CAPS: &str = "!budget 8\nQuantickApp 4\nChartState 4\n";

/// The window-reach ratchet runs beside this one in the CLI with no slack, so
/// each specimen is signed at its own reach just before the CLI reads it. A
/// tree the specimen made unreadable is left unsigned: that is its finding.
/// These specimens therefore never test window-reach; its own tests do.
/// The ui-handler-mentions ratchet is signed the same way, for the same reason.
fn sign_window_reach(root: &std::path::Path) {
    let Ok(reach) = window_reach::measured(root) else {
        return;
    };
    quantick_guards::guard_manifest::write_section(
        root,
        window_reach::BASELINE_FILE,
        window_reach::POLICY.section,
        &format!("!budget {reach}\nwindow-reach {reach}\n"),
    )
    .unwrap();
    let (mentions, section) = (
        window_reach::mentions(root).unwrap(),
        window_reach::MENTIONS_POLICY.section,
    );
    let entry = format!("{section} {mentions}\n");
    quantick_guards::guard_manifest::write_section(
        root,
        window_reach::BASELINE_FILE,
        section,
        &entry,
    )
    .unwrap();
}

fn fixture() -> ScratchDir {
    let root = ScratchDir::new("extension-boundary");
    fs::create_dir_all(root.join("crates/ui-egui/src")).unwrap();
    // The second tree the guard walks; the specimens keep every root in app.
    fs::create_dir_all(root.join("crates/chart/src")).unwrap();
    fs::create_dir_all(root.join("crates/guards")).unwrap();
    // The compiled CLI's context guard also checks instruction links. Supply a valid independent
    // documentation tree so boundary assertions cannot fail on missing inputs.
    for dir in [".github", ".claude/skills", ".agents", "docs"] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    for file in [
        "CLAUDE.md",
        "AGENTS.md",
        "CONTRIBUTING.md",
        ".github/PULL_REQUEST_TEMPLATE.md",
    ] {
        fs::write(root.join(file), "# Fixture instructions\n").unwrap();
    }
    let write_sec = |section: &str, body: &str| {
        quantick_guards::guard_manifest::write_section(
            root.path(),
            quantick_guards::guard_manifest::MANIFEST_FILE,
            section,
            body,
        )
        .unwrap();
    };
    write_sec("cycle", "!budget 0\n");
    write_sec("context", "!budget 20000\n");
    write_sec("durable-write", "");
    write_sec("headless", "");
    // The UI-free ratchet runs beside this one in the CLI. A ceiling equal to
    // its own slack admits any fixture total from zero to that many lines, so
    // no specimen below has to be counted twice.
    let ceiling = ui_free::SLACK;
    write_sec(
        ui_free::POLICY.section,
        &format!("!budget {ceiling}\ncrates/ui-egui {ceiling}\n"),
    );
    // The absolute app-lines ratchet: the same ceiling-equals-slack trick.
    let ceiling = app_lines::SLACK;
    write_sec(
        app_lines::POLICY.section,
        &format!("!budget {ceiling}\ncrates/ui-egui {ceiling}\n"),
    );
    write_sec(fields::POLICY.section, "!budget 0\n");
    // The fixture source calls no painter, so no file needs a ceiling.
    write_sec(direct_paint::POLICY.section, "!budget 0\n");
    // The UI test total: the same ceiling-equals-slack trick. No fixture
    // file reaches the per-file cap, so none needs an exception.
    let ceiling = ui_tests::SLACK;
    write_sec(
        ui_tests::LINES_POLICY.section,
        &format!("!budget {ceiling}\ncrates/ui-egui {ceiling}\n"),
    );
    write_sec(ui_tests::FILES_POLICY.section, "!budget 0\n");
    // No crate in the fixture reaches the impl-spread size, so no ceiling.
    write_sec(spread::POLICY.section, "!budget 0\n");
    write_sec(graph::EXEMPTIONS_SECTION, "");
    fs::write(root.join("crates/ui-egui/src/app.rs"), SOURCE).unwrap();
    // Lexical tokens deliberately keep & and the lifetime separate.
    write_sec(
        boundary::POLICY.section,
        &(SHAPES.replace("&'a", "& 'a") + CAPS),
    );
    root
}

fn findings(root: &std::path::Path) -> String {
    let guard = GUARDS
        .iter()
        .find(|guard| guard.name == "extension-boundary")
        .unwrap();
    let full = (guard.check)(root);
    let file = (guard.check_file)(root, "crates/ui-egui/src/new_owner.rs");
    assert_eq!(
        full, file,
        "a new sibling file triggers the same whole-boundary check"
    );
    full.into_iter()
        .map(|finding| finding.line)
        .collect::<Vec<_>>()
        .join("\n")
}

fn assert_rejected(source: &str, evidence: &str) {
    let root = fixture();
    fs::write(root.join("crates/ui-egui/src/app.rs"), source).unwrap();
    let result = findings(&root);
    assert!(result.contains(evidence), "expected {evidence}: {result}");
    assert!(
        result.contains("crates/ui-egui/src"),
        "source path is evidence: {result}"
    );
    assert_cli_rejected(&root, "crates/ui-egui/src/app.rs", evidence);
}

fn assert_cli_rejected(root: &std::path::Path, relative: &str, evidence: &str) {
    sign_window_reach(root);
    let output = Command::new(env!("CARGO_BIN_EXE_quantick-guards"))
        .env_remove("QUANTICK_GUARDS_BASE_ROOT")
        .env("QUANTICK_GUARDS_ROOT", root)
        .args(["--file", relative])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("extension-boundary"), "{stderr}");
    assert!(stderr.contains(evidence), "{stderr}");
}

#[test]
fn independent_shape_contract_accepts_original_and_lexical_formatting() {
    let root = fixture();
    assert!(findings(&root).is_empty());
    let source = SOURCE.replace("window: usize", "window /* comment */ : usize");
    fs::write(root.join("crates/ui-egui/src/app.rs"), source).unwrap();
    assert!(findings(&root).is_empty());
}

#[test]
fn field_visibility_authority_and_host_effect_changes_are_rejected() {
    for (source, evidence) in [
        (
            SOURCE.replace("window: usize,", "window: usize, broad: bool,"),
            "QuantickApp shape differs",
        ),
        (
            SOURCE.replace("kinds: Vec<Kind>", "kinds: QuantickApp"),
            "IndicatorRegistry shape differs",
        ),
        (
            SOURCE.replace("window: usize", "pub window: usize"),
            "QuantickApp shape differs",
        ),
        (
            SOURCE.replace("kinds: Vec<Kind>", "pub kinds: Vec<Kind>"),
            "IndicatorRegistry shape differs",
        ),
        (
            SOURCE.replace(
                "fn remove(&mut self, slot: SlotId);",
                "fn remove(&mut self, slot: SlotId); fn focus(&mut self);",
            ),
            "IndicatorHost shape differs",
        ),
    ] {
        assert_rejected(&source, evidence);
    }
}

#[test]
fn deposits_below_file_ceiling_and_trait_or_qualified_growth_fail() {
    for header in [
        "impl QuantickApp",
        "impl crate::app::QuantickApp",
        "impl\n crate::window::Surface\n for crate::app::QuantickApp",
        "impl eframe::App for QuantickApp",
    ] {
        let source = format!(
            "{SOURCE}\n{header} {{\n fn add_native(&mut self) {{ self.window += 1; }}\n}}\n"
        );
        assert!(
            quantick_guards::size::production_lines(&source) < quantick_guards::size::THRESHOLD
        );
        assert_rejected(&source, "QuantickApp:");
    }
}

#[test]
fn const_expression_blocks_cannot_hide_root_deposits() {
    // Both compact and rustfmt-shaped valid Rust forms must charge the
    // explicit implementation. The literal cap remains four root lines.
    for (suffix, expected) in [
        (
            "const _: () = ({ impl QuantickApp { pub fn deposited(&mut self) { self.window += 1; } } });\n",
            "QuantickApp: 5",
        ),
        (
            "const _: [(); { impl QuantickApp { pub fn deposited(&mut self) { self.window += 1; } } 0 }] = [];\n",
            "QuantickApp: 5",
        ),
        (
            "const _: () = ({\n    impl QuantickApp {\n        pub fn deposited(&mut self) {\n            self.window += 1;\n        }\n    }\n});\n",
            "QuantickApp: 9",
        ),
        (
            "const _: [(); {\n    impl QuantickApp {\n        pub fn deposited(&mut self) {\n            self.window += 1;\n        }\n    }\n    0\n}] = [];\n",
            "QuantickApp: 9",
        ),
    ] {
        assert_rejected(&format!("{SOURCE}{suffix}"), expected);
    }
    let root = fixture();
    fs::write(
        root.join("crates/ui-egui/src/app.rs"),
        format!("{SOURCE}const _: () = ({{}});\nconst _: [(); {{ 0 }}] = [];\nfn register(value: impl Into<String>, callback: fn(&QuantickApp)) {{}}\n"),
    )
    .unwrap();
    assert!(findings(&root).is_empty());
    sign_window_reach(root.path());
    let output = Command::new(env!("CARGO_BIN_EXE_quantick-guards"))
        .env_remove("QUANTICK_GUARDS_BASE_ROOT")
        .env("QUANTICK_GUARDS_ROOT", root.path())
        .args(["--file", "crates/ui-egui/src/app.rs"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn moving_a_root_impl_preserves_union_and_new_sibling_deposits_fail() {
    let root = fixture();
    let existing = "impl QuantickApp {\n    fn existing(&self) {}\n}\n";
    fs::write(
        root.join("crates/ui-egui/src/app.rs"),
        SOURCE.replace(existing, ""),
    )
    .unwrap();
    fs::write(root.join("crates/ui-egui/src/owner.rs"), existing).unwrap();
    assert!(findings(&root).is_empty());
    let measured = boundary::inventory(&root).unwrap();
    assert_eq!(
        measured.counts,
        [("ChartState".into(), 4), ("QuantickApp".into(), 4)]
    );
    fs::write(
        root.join("crates/ui-egui/src/extra.rs"),
        "impl QuantickApp { fn another(&mut self) {} }\n",
    )
    .unwrap();
    let rejected = findings(&root);
    assert!(rejected.contains("QuantickApp: 5"), "{rejected}");
    assert!(
        rejected.contains("crates/ui-egui/src/extra.rs"),
        "{rejected}"
    );
    assert_cli_rejected(&root, "crates/ui-egui/src/extra.rs", "QuantickApp: 5");
}

#[test]
fn cross_root_shrink_cannot_buy_growth_and_tighten_only_lowers() {
    let root = fixture();
    let source = SOURCE.replace("impl ChartState {\n    fn existing(&self) {}\n}\n", "")
        + "impl QuantickApp { fn deposit(&mut self) {} }\n";
    fs::write(root.join("crates/ui-egui/src/app.rs"), source).unwrap();
    assert!(findings(&root).contains("QuantickApp: 5"));
    assert_cli_rejected(&root, "crates/ui-egui/src/app.rs", "QuantickApp: 5");
    boundary::tighten(&root).unwrap();
    let baseline = boundary::POLICY.baseline(&root).unwrap();
    let ceiling = |name: &str| baseline.entry(name).map(|entry| entry.ceiling);
    assert_eq!(ceiling("QuantickApp"), Some(4));
    assert_eq!(ceiling("ChartState"), Some(1));
    assert_eq!(baseline.budget.map(|budget| budget.allowed), Some(5));
    assert!(findings(&root).contains("QuantickApp: 5"));
}

const OWNED_NATIVE: &str = "\
impl IndicatorRegistry {
    fn native(&mut self, host: &mut impl IndicatorHost, target: (u64, PaneSide), id: &str) -> TabSlot {
        let slot = host.add(IndicatorSource::Native { id: id.to_owned(), values: Vec::new() });
        let owner = TabSlot { tab: target.0, side: target.1, slot };
        self.kinds.push((owner, SavedKind::Native { id: id.to_owned() }));
        owner
    }
}
";

#[test]
fn realistic_native_owner_grows_in_same_or_new_file_but_root_deposit_fails() {
    for same_file in [false, true] {
        let root = fixture();
        if same_file {
            fs::write(
                root.join("crates/ui-egui/src/app.rs"),
                format!("{SOURCE}{OWNED_NATIVE}"),
            )
            .unwrap();
        } else {
            fs::write(
                root.join("crates/ui-egui/src/native_owner.rs"),
                OWNED_NATIVE,
            )
            .unwrap();
        }
        assert!(findings(&root).is_empty());
        sign_window_reach(root.path());
        let output = Command::new(env!("CARGO_BIN_EXE_quantick-guards"))
            .env_remove("QUANTICK_GUARDS_BASE_ROOT")
            .env("QUANTICK_GUARDS_ROOT", root.path())
            .args([
                "--file",
                if same_file {
                    "crates/ui-egui/src/app.rs"
                } else {
                    "crates/ui-egui/src/native_owner.rs"
                },
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let broad = OWNED_NATIVE.replace("impl IndicatorRegistry", "impl QuantickApp");
    assert_rejected(&format!("{SOURCE}{broad}"), "QuantickApp:");
}

#[test]
fn skipped_directory_modules_require_test_classification_or_scanned_inline_bodies() {
    for name in ["tests", "target", "r#tests", "r#target"] {
        let root = fixture();
        let directory = name.trim_start_matches("r#");
        fs::create_dir_all(root.join(format!("crates/ui-egui/src/{directory}"))).unwrap();
        fs::write(
            root.join(format!("crates/ui-egui/src/{directory}/mod.rs")),
            "impl QuantickApp { fn hidden_deposit(&self) {} }\n",
        )
        .unwrap();
        fs::write(
            root.join("crates/ui-egui/src/app.rs"),
            format!("{SOURCE}pub(crate) mod {name};\n"),
        )
        .unwrap();
        let evidence = "out-of-line production module";
        assert!(findings(&root).contains(evidence));
        assert_cli_rejected(&root, "crates/ui-egui/src/app.rs", evidence);

        fs::write(
            root.join("crates/ui-egui/src/app.rs"),
            format!("{SOURCE}#[cfg(test)]\nmod {name};\n"),
        )
        .unwrap();
        assert!(findings(&root).is_empty());
        sign_window_reach(root.path());
        let output = Command::new(env!("CARGO_BIN_EXE_quantick-guards"))
            .env_remove("QUANTICK_GUARDS_BASE_ROOT")
            .env("QUANTICK_GUARDS_ROOT", root.path())
            .args(["--file", "crates/ui-egui/src/app.rs"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");

        fs::write(
            root.join("crates/ui-egui/src/app.rs"),
            format!("{SOURCE}mod {name} {{ struct FocusedOwner; }}\n"),
        )
        .unwrap();
        assert!(findings(&root).is_empty());
        assert_rejected(
            &format!("{SOURCE}mod {name} {{ impl QuantickApp {{ fn deposit(&self) {{}} }} }}\n"),
            "QuantickApp: 5",
        );
    }
}

#[test]
fn malformed_missing_and_unsupported_source_never_clear() {
    for (suffix, message) in [
        (
            "unsafe impl Send for QuantickApp {}",
            "modified/attributed protected impl",
        ),
        (
            "#[cfg(feature = \"extra\")] impl QuantickApp {}",
            "modified/attributed protected impl",
        ),
        (
            "impl<T> QuantickApp {}",
            "unsupported protected impl header",
        ),
        (
            "impl Trait for &mut QuantickApp {}",
            "unsupported protected impl header",
        ),
        (
            "use crate::{QuantickApp as Alias};",
            "root-renaming import alias",
        ),
        ("type Alias = crate::ChartState;", "root type alias"),
        (
            "macro_rules! grow { () => { impl QuantickApp {} }; }",
            "macro/include",
        ),
        ("make! { impl ChartState {} }", "macro/include"),
        ("include!(\"external.rs\");", "macro/include"),
        ("#[path = \"../external.rs\"] mod hidden;", "external-path"),
        (
            "pub struct ChartState { other: bool, }",
            "duplicate target ChartState",
        ),
        ("fn broken() {", "unclosed delimiter"),
        (
            "const X: &str = r###\"unfinished",
            "unterminated raw string",
        ),
        ("/* unfinished", "unterminated block comment"),
        ("fn broken() { ] }", "mismatched"),
    ] {
        assert_rejected(&format!("{SOURCE}{suffix}"), message);
    }
    assert_rejected(
        &SOURCE.replace("pub struct ChartState { bars: usize, }", ""),
        "missing target ChartState",
    );
    assert_rejected(
        &SOURCE.replace(
            "pub struct ChartState { bars: usize, }",
            "pub struct ChartState(usize);",
        ),
        "named brace body",
    );
    assert_rejected(
        &SOURCE.replace("kinds:", "#[cfg(feature = \"wide\")] kinds:"),
        "attributed protected fields",
    );
}

#[test]
fn corrupt_or_unreadable_inputs_are_findings() {
    for (path, bytes, evidence) in [
        (
            boundary::BASELINE_FILE,
            format!("!shape bad\n{CAPS}").into_bytes(),
            "expected `!shape target",
        ),
        (
            boundary::BASELINE_FILE,
            CAPS.as_bytes().to_vec(),
            "missing target",
        ),
        (
            boundary::BASELINE_FILE,
            format!("{SHAPES}!budget 8\nQuantickApp oops\n").into_bytes(),
            "not a count",
        ),
        (
            boundary::BASELINE_FILE,
            format!("{SHAPES}!budget 8\nQuantickApp 4\nQuantickApp 4\n").into_bytes(),
            "already recorded",
        ),
        (
            "crates/ui-egui/src/app.rs",
            b"\xff".to_vec(),
            "unreadable source",
        ),
    ] {
        let root = fixture();
        if path == boundary::BASELINE_FILE {
            quantick_guards::guard_manifest::write_section(
                root.path(),
                boundary::BASELINE_FILE,
                boundary::POLICY.section,
                std::str::from_utf8(&bytes).unwrap(),
            )
            .unwrap();
        } else {
            fs::write(root.join(path), bytes).unwrap();
        }
        assert!(findings(&root).contains(evidence));
        assert_cli_rejected(&root, boundary::BASELINE_FILE, evidence);
    }
    let root = fixture();
    fs::remove_file(root.join(boundary::BASELINE_FILE)).unwrap();
    assert!(findings(&root).contains("is unreadable"));
    let missing = ScratchDir::new("extension-missing-root");
    assert!(
        boundary::check(&missing)
            .iter()
            .any(|f| f.line.contains("unreadable source directory"))
    );
}

/// #365 item 3: a scan that fails is reported as a failure, not as 0 root
/// lines. The fixture measures its literal caps; a source that does not
/// decode, or a root with no source at all, has no measurement, and
/// `--report` prints `failed` with the scan's own reason.
#[test]
fn a_failed_scan_is_not_measured_as_zero() {
    let root = fixture();
    assert_eq!(boundary::measured(&root), Ok(8));

    fs::write(root.join("crates/ui-egui/src/app.rs"), b"\xff").unwrap();
    let failure = boundary::measured(&root).expect_err("an unreadable source has no count");
    assert_eq!(failure.missed.len(), 1, "{failure}");
    assert!(
        failure.missed[0].starts_with("  crates/ui-egui/src/app.rs: unreadable source"),
        "{failure}"
    );
    sign_window_reach(root.path());
    let output = Command::new(env!("CARGO_BIN_EXE_quantick-guards"))
        .env_remove("QUANTICK_GUARDS_BASE_ROOT")
        .env("QUANTICK_GUARDS_ROOT", root.path())
        .arg("--report")
        .output()
        .unwrap();
    let table = String::from_utf8_lossy(&output.stdout);
    assert!(
        table
            .lines()
            .any(|line| line == "ratchet.extension-boundary.measured\tfailed"),
        "{table}"
    );
    assert!(
        !table
            .lines()
            .any(|line| line == "ratchet.extension-boundary.measured\t0")
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(
            "extension-boundary: 1 path(s) could not be measured:
  crates/ui-egui/src/app.rs: unreadable source"
        ),
        "{stderr}"
    );
    assert!(!output.status.success());

    let missing = ScratchDir::new("extension-measured-missing-root");
    let failure = boundary::measured(&missing).expect_err("no source is not zero lines");
    assert!(
        failure.missed[0].contains("unreadable source directory"),
        "{failure}"
    );
}
