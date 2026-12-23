//! A guard that could not look must say so. Every registered guard is run over
//! a tree with one folder it cannot list, and over one with an entry it cannot
//! read: silence there is a clean verdict over files nobody opened.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "../src/scratch_dir.rs"]
mod scratch_dir;

use std::ffi::OsString;
use std::fs;
use std::path::Path;

use quantick_guards::{GUARDS, workspace_root};
use scratch_dir::ScratchDir;

/// Every folder each guard starts a walk from.
const WALKED: &[(&str, &[&str])] = &[
    (
        "extension-boundary",
        &["crates/ui-egui/src", "crates/chart/src"],
    ),
    ("docking", &["crates"]),
    ("size", &["crates"]),
    ("app-lines", &["crates/ui-egui"]),
    ("ui-tests", &["crates/ui-egui"]),
    ("panic-hygiene", &["crates"]),
    ("cycle", &["crates"]),
    ("scratch", &["crates"]),
    (
        "language",
        &["crates", "docs", ".claude/skills", ".claude/hooks"],
    ),
    ("encoding", &["crates"]),
    ("graph", &["crates"]),
    ("headless", &["crates/engine/src", "crates/ui-egui/src"]),
    ("durable-write", &["crates/stores/src"]),
    (
        "generated",
        &[
            "crates/ui-egui/src",
            "crates/feed/src",
            "crates/ui-model/src",
            ".claude/skills",
            ".agents",
            "docs",
        ],
    ),
];

/// A tree with every folder of [`WALKED`] present and empty but for
/// `blocked`, which is a plain file: listing it fails on every platform,
/// without a permission to set or restore.
fn tree(blocked: Option<&str>) -> ScratchDir {
    let root = ScratchDir::new("unreadable-tree");
    if let Some(blocked) = blocked {
        let path = root.join(blocked);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }
    for folder in WALKED.iter().flat_map(|(_, folders)| *folders) {
        // Under the blocked file nothing can be created, which is the point.
        if !blocked.is_some_and(|blocked| Path::new(folder).starts_with(blocked)) {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
    }
    if blocked != Some("crates") {
        fs::create_dir_all(root.join("crates/guards")).unwrap();
        fs::copy(
            workspace_root().join("crates/guards/manifest.txt"),
            root.join("crates/guards/manifest.txt"),
        )
        .unwrap();
    }
    if blocked != Some("docs") {
        fs::create_dir_all(root.join("docs/ui-harness")).unwrap();
        fs::write(root.join("docs/ui-harness/hook-prose.md"), "").unwrap();
    }
    root
}

/// The lines of the findings `guard` raises over `root`, slashes normalised.
fn lines(guard: &str, root: &Path) -> Vec<String> {
    let guard = GUARDS.iter().find(|known| known.name == guard).unwrap();
    (guard.check)(root)
        .into_iter()
        .map(|finding| finding.line.replace('\\', "/"))
        .collect()
}

/// Whether `guard` says of `root` that `folder` itself (or a file by that
/// path), or the [`undecodable`] entry in it, could not be listed or read. A line it also
/// raises over a `readable` tree is about something else.
fn reports(guard: &str, root: &Path, readable: &Path, folder: &str) -> bool {
    let named = [
        format!("{folder}: "),
        format!("{folder}/: "),
        format!("{folder} is not a readable directory"),
        format!("{folder}/undecodable"),
    ];
    let noise = lines(guard, readable);
    lines(guard, root)
        .iter()
        .any(|line| !noise.contains(line) && named.iter().any(|name| line.contains(name)))
}

#[test]
fn every_registered_guard_is_covered() {
    let covered: Vec<&str> = WALKED.iter().map(|(guard, _)| *guard).collect();
    let registered: Vec<&str> = GUARDS.iter().map(|guard| guard.name).collect();
    assert_eq!(covered, registered);
}

#[test]
fn a_folder_that_cannot_be_listed_is_a_finding_in_every_guard() {
    let readable = tree(None);
    let mut silent = Vec::new();
    for (guard, folders) in WALKED {
        for folder in *folders {
            if !reports(guard, tree(Some(folder)).path(), readable.path(), folder) {
                silent.push(format!("{guard} over {folder}"));
            }
        }
    }
    assert!(silent.is_empty(), "reported nothing: {silent:#?}");
}

/// A file name that is not text: a real entry no guard can name, creatable
/// without a privilege on Linux and Windows.
fn undecodable() -> OsString {
    #[cfg(unix)]
    {
        std::os::unix::ffi::OsStringExt::from_vec(b"undecodable\xff.rs".to_vec())
    }
    #[cfg(windows)]
    {
        let mut name: Vec<u16> = "undecodable".encode_utf16().collect();
        name.push(0xD800);
        name.extend(".rs".encode_utf16());
        std::os::windows::ffi::OsStringExt::from_wide(&name)
    }
}

#[test]
fn an_entry_that_cannot_be_read_is_a_finding_in_every_guard() {
    let readable = tree(None);
    let mut silent = Vec::new();
    for (guard, folders) in WALKED {
        for folder in *folders {
            let root = tree(None);
            fs::write(root.join(folder).join(undecodable()), "").unwrap();
            if !reports(guard, root.path(), readable.path(), folder) {
                silent.push(format!("{guard} over {folder}"));
            }
        }
    }
    assert!(silent.is_empty(), "reported nothing: {silent:#?}");
}

/// The two guards that read files outside the encoding guard's reach, or that
/// draw a conclusion from the names a file holds.
#[test]
fn a_file_that_does_not_decode_is_a_finding_where_its_words_are_read() {
    let readable = tree(None);
    for (guard, file) in [
        ("language", "docs/page.md"),
        ("generated", "crates/ui-model/src/page.rs"),
    ] {
        let root = tree(None);
        fs::write(root.join(file), b"\xff").unwrap();
        assert!(
            reports(guard, root.path(), readable.path(), file),
            "{guard} over {file}"
        );
    }
}

/// Link the folder `to` at `from`. A junction on Windows, where a symbolic
/// link needs a privilege and a junction does not.
fn link(from: &Path, to: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(to, from).unwrap();
    #[cfg(windows)]
    {
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([from, to].map(|path| path.to_string_lossy().replace('/', "\\")))
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }
}

#[test]
fn a_linked_source_folder_is_refused_by_the_extension_boundary() {
    let root = tree(None);
    let elsewhere = ScratchDir::new("linked-source");
    link(&root.join("crates/ui-egui/src/linked"), elsewhere.path());
    let refused = "crates/ui-egui/src/linked: unsupported source symlink";
    let found = lines("extension-boundary", root.path());
    assert!(found.iter().any(|line| line == refused), "{found:#?}");
}

/// A link to nowhere is resolved only when a guard would look behind it: build
/// output is nobody's, and any other name may hide a source.
#[test]
fn a_dangling_link_is_a_finding_unless_its_name_is_skipped() {
    let root = tree(None);
    let gone = ScratchDir::new("dangling-link");
    link(&root.join("crates/engine/target"), gone.path());
    link(&root.join("crates/engine/linked"), gone.path());
    drop(gone);
    for guard in ["docking", "size", "scratch", "language", "encoding"] {
        let found = lines(guard, root.path());
        let names = |link: &str| found.iter().any(|line| line.contains(link));
        assert!(names("crates/engine/: an entry could not be read: linked"));
        assert!(!names("target: "), "{guard}: {found:#?}");
    }
}

/// A deleted file holds nothing to check; one that is there and cannot be read
/// was not checked.
#[test]
fn a_deleted_file_that_is_not_rust_has_no_findings() {
    let root = tree(None);
    fs::create_dir(root.join("crates/engine/folder.txt")).unwrap();
    for guard in GUARDS {
        let named = |path: &str| {
            let found = (guard.check_file)(root.path(), path);
            found.iter().any(|finding| finding.line.contains(path))
        };
        assert!(!named("docs/gone.md"), "{}", guard.name);
        assert!(!named("crates/engine/gone.txt"), "{}", guard.name);
        let reads = ["language", "encoding"].contains(&guard.name);
        assert_eq!(named("crates/engine/folder.txt"), reads, "{}", guard.name);
    }
}

#[test]
fn a_linked_document_folder_is_not_followed() {
    let root = tree(None);
    let elsewhere = ScratchDir::new("linked-document");
    fs::write(elsewhere.join("page.md"), "[gone](absent.md)").unwrap();
    let guard = GUARDS
        .iter()
        .find(|guard| guard.name == "generated")
        .unwrap();
    let broken = |root: &Path| {
        (guard.check)(root)
            .iter()
            .any(|finding| finding.line.contains("absent.md"))
    };
    link(&root.join("docs/linked"), elsewhere.path());
    assert!(!broken(root.path()));
    fs::write(root.join("docs/page.md"), "[gone](absent.md)").unwrap();
    assert!(broken(root.path()), "the same page inside the tree is read");
}
