use super::*;

/// `(table, key, package, sibling, features)`, the fields a test compares.
type Read = (String, String, String, Option<String>, Vec<String>);

/// `(table, key, package, sibling, features)` of every dependency `text`
/// declares, inheriting from `workspace`.
fn read_with(text: &str, workspace: &str) -> Vec<Read> {
    dependencies(text, &root_table(workspace))
        .into_iter()
        .map(|d| (d.table, d.key, d.package, d.sibling, d.features))
        .collect()
}

fn one(table: &str, key: &str, package: &str, sibling: Option<&str>, features: &[&str]) -> Read {
    (
        table.to_owned(),
        key.to_owned(),
        package.to_owned(),
        sibling.map(str::to_owned),
        features.iter().map(|f| (*f).to_owned()).collect(),
    )
}

/// Each shape cargo accepts reads as the plain inline entry it means: the
/// same table, crate, sibling and features.
#[test]
fn every_shape_of_an_entry_reads_as_the_plain_one() {
    let plain = "[dependencies]\nquantick-alerts = { path = \"../alerts\", features = [\"a\"] }\n";
    let expected = vec![one(
        "[dependencies]",
        "quantick-alerts",
        "quantick-alerts",
        Some("alerts"),
        &["a"],
    )];
    assert_eq!(read_with(plain, ""), expected, "the plain inline entry");
    let shapes = [
        (
            "sub-table",
            "[dependencies.quantick-alerts]\npath = \"../alerts\"\nfeatures = [\n    \"a\",\n]\n",
        ),
        (
            "dotted keys",
            "[dependencies]\nquantick-alerts.path = \"../alerts\"\nquantick-alerts.features = [\"a\"]\n",
        ),
        (
            "quoted sub-table key and trailing comment",
            "[dependencies.\"quantick-alerts\"] # the language\npath=\"../alerts\"\nfeatures=[\"a\"]\n",
        ),
    ];
    for (shape, text) in shapes {
        assert_eq!(read_with(text, ""), expected, "{shape}");
    }
}

/// A sub-table of a target's dev table is a dev entry of that target, and
/// the dev table never matches as a plain one.
#[test]
fn a_target_sub_table_keeps_its_table() {
    let text = "[target.'cfg(windows)'.dev-dependencies.foo]\nworkspace = true\n\
                [target.'cfg(unix)'.dependencies.bar]\nversion = \"1\"\n";
    let read = dependencies(text, &[]);
    let tables: Vec<(&str, &str, bool, bool)> = read
        .iter()
        .map(|d| {
            (
                d.table.as_str(),
                d.key.as_str(),
                d.is_non_dev(),
                d.is_production(),
            )
        })
        .collect();
    assert_eq!(
        tables,
        [
            (
                "[target.'cfg(windows)'.dev-dependencies]",
                "foo",
                false,
                false
            ),
            ("[target.'cfg(unix)'.dependencies]", "bar", true, true),
        ]
    );
}

/// A rename is the crate its `package` names, not its key; without one the
/// key is the crate.
#[test]
fn a_rename_is_the_crate_its_package_names() {
    let text = "[dependencies]\nui = { package = \"egui\", version = \"0.38\" }\n\
                p = { package=\"quantick-alerts\", path=\"../alerts\" }\nserde = \"1\"\n";
    let crates: Vec<(String, String, Option<String>)> = dependencies(text, &[])
        .into_iter()
        .map(|d| (d.key, d.package, d.sibling))
        .collect();
    assert_eq!(
        crates,
        [
            ("ui".to_owned(), "egui".to_owned(), None),
            (
                "p".to_owned(),
                "quantick-alerts".to_owned(),
                Some("alerts".to_owned())
            ),
            ("serde".to_owned(), "serde".to_owned(), None),
        ]
    );
}

/// An inheriting entry takes its crate, path and features from the root's
/// `[workspace.dependencies]`, and adds its own features; an internal crate
/// the root does not list is known by its name, and a third-party one stays
/// no sibling.
#[test]
fn workspace_inheritance_resolves_through_the_root_table() {
    let workspace = "[workspace]\nmembers = []\n\n[workspace.dependencies]\n\
                     rt = { package = \"quantick-shell-runtime\", path = \"crates/shell-runtime\", features = [\"base\"] }\n\
                     serde = { version = \"1\" }\n";
    let text = "[dependencies]\nrt = { workspace = true, features = [\"extra\"] }\n\
                quantick-feed = { workspace = true }\nserde.workspace = true\n";
    assert_eq!(
        read_with(text, workspace),
        [
            one(
                "[dependencies]",
                "rt",
                "quantick-shell-runtime",
                Some("shell-runtime"),
                &["extra", "base"]
            ),
            one(
                "[dependencies]",
                "quantick-feed",
                "quantick-feed",
                Some("feed"),
                &[]
            ),
            one("[dependencies]", "serde", "serde", None, &[]),
        ]
    );
}

/// Read through [`read`], the root manifest's paths are relative to the
/// root: one under `crates/` is that sibling, one elsewhere keeps a `../` so
/// it is reported rather than taken for a sibling.
#[test]
fn the_root_table_paths_are_read_from_the_root() {
    let root = crate::scratch_dir::ScratchDir::new("manifest-root-table");
    fs::write(
        root.join("Cargo.toml"),
        "[workspace.dependencies]\nquantick-alerts = { path = \"./crates/alerts\" }\n\
         vendored = { path = \"vendor/x\" }\n",
    )
    .expect("the root manifest is writable");
    let siblings: Vec<Option<String>> = read(
        root.path(),
        "[dependencies]\nquantick-alerts = { workspace = true }\nvendored = { workspace = true }\n",
    )
    .into_iter()
    .map(|d| d.sibling)
    .collect();
    assert_eq!(
        siblings,
        [Some("alerts".to_owned()), Some("../vendor/x".to_owned())]
    );
}

/// Headers that open no dependency table are not read as one.
#[test]
fn other_tables_are_not_dependency_tables() {
    for header in [
        "[package]",
        "[features]",
        "[lints]",
        "[[bin]]",
        "[dependencies-extra]",
    ] {
        assert_eq!(split_header(header), None, "{header}");
    }
    assert_eq!(
        split_header("[workspace.dependencies.egui]"),
        Some((
            "[workspace.dependencies]".to_owned(),
            Some("egui".to_owned())
        ))
    );
}

/// `default-features = false` before the list cannot hide it.
#[test]
fn the_feature_list_is_found_after_default_features() {
    assert_eq!(
        features_listed("{ default-features = false, features = [\"a\"] }"),
        ["a"]
    );
}

/// Whitespace around a header's dots is no part of the key, inside quotes
/// it is; and a header that ends in `dependencies]` is a dependency table
/// whatever else it says, as it was before this parser.
#[test]
fn a_spaced_header_is_the_table_it_spells() {
    assert_eq!(
        split_header("[target.'cfg(a . b)' . dependencies . foo] # note"),
        Some((
            "[target.'cfg(a . b)'.dependencies]".to_owned(),
            Some("foo".to_owned())
        ))
    );
    assert_eq!(
        split_header("[ dev-dependencies ]"),
        Some(("[dev-dependencies]".to_owned(), None))
    );
    assert_eq!(
        split_header("[odd build-dependencies]"),
        Some(("[odd build-dependencies]".to_owned(), None))
    );
}

/// A trailing comment says nothing about the entry, and a `#` inside a
/// string is no comment.
#[test]
fn a_trailing_comment_is_not_read_as_a_key() {
    let read = dependencies(
        "[dependencies]\nlang = { package = \"quantick-alerts\", path = \"../alerts\" } # workspace = true\n\
         odd = { path = \"../a#b\" } # optional = true\n",
        &[],
    );
    let read: Vec<(Option<String>, bool)> = read
        .into_iter()
        .map(|d| (d.sibling.clone(), d.is_optional()))
        .collect();
    assert_eq!(
        read,
        [
            (Some("alerts".to_owned()), false),
            (Some("a#b".to_owned()), false)
        ]
    );
}
