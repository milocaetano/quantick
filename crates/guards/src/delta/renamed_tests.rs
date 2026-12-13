use super::*;
use crate::scratch_dir::ScratchDir;

#[test]
fn rewrite_renames_the_directory_and_the_struct_keys_only() {
    assert_eq!(
        rewrite("crates/app 10\r\ncrates/appearance 3\napp::Tab 23\n# app::Tab\n"),
        "crates/ui-egui 10\r\ncrates/appearance 3\nui-egui::Tab 23\n# app::Tab\n"
    );
    assert_eq!(
        rewrite("crates/app/src/a.rs x"),
        "crates/ui-egui/src/a.rs x"
    );
    assert_eq!(rewrite("crates/app-core 1"), "crates/app-core 1");
}

#[test]
fn a_base_after_the_rename_is_read_in_place() {
    let root = ScratchDir::new("renamed-current");
    fs::create_dir_all(root.join("crates/ui-egui")).unwrap();
    fs::write(root.join("crates/ui-egui/Cargo.toml"), "").unwrap();
    assert_eq!(view(root.path()).unwrap(), root.path());
}

#[test]
fn a_base_before_the_rename_is_read_through_a_renamed_copy() {
    let root = ScratchDir::new("renamed-former");
    let base = root.join("base");
    fs::create_dir_all(base.join("crates/app/src")).unwrap();
    fs::create_dir_all(base.join("crates/app/target")).unwrap();
    fs::create_dir_all(base.join("crates/guards/raises.d")).unwrap();
    fs::write(base.join("crates/app/Cargo.toml"), "[package]\n").unwrap();
    fs::write(base.join("crates/app/src/main.rs"), "// crates/app\n").unwrap();
    fs::write(base.join("crates/guards/raises.d/a.txt"), "crates/app +1\n").unwrap();

    let view = view(&base).unwrap();

    assert_eq!(view, root.join("base-renamed"));
    assert!(view.join(MARKER).is_file());
    assert!(!view.join("crates/app").exists());
    assert!(!view.join("crates/ui-egui/target").exists());
    let read = |path: &str| fs::read_to_string(view.join(path)).unwrap();
    assert_eq!(read("crates/ui-egui/src/main.rs"), "// crates/app\n");
    assert_eq!(read("crates/guards/raises.d/a.txt"), "crates/ui-egui +1\n");
}

#[test]
fn a_directory_this_module_did_not_build_is_never_removed() {
    let root = ScratchDir::new("renamed-foreign");
    let base = root.join("base");
    fs::create_dir_all(base.join("crates/app")).unwrap();
    fs::write(base.join("crates/app/Cargo.toml"), "").unwrap();
    fs::create_dir_all(root.join("base-renamed")).unwrap();
    fs::write(root.join("base-renamed/keep.txt"), "").unwrap();

    assert!(view(&base).is_err());
    assert!(root.join("base-renamed/keep.txt").is_file());
}
