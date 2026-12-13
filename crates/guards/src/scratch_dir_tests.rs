use super::*;

#[test]
fn two_directories_with_one_label_never_share_a_path() {
    let first = ScratchDir::new("same");
    let second = ScratchDir::new("same");
    assert_ne!(first.path(), second.path());
}

#[test]
fn the_tree_goes_when_the_value_does() {
    let path = {
        let dir = ScratchDir::new("removed");
        fs::create_dir_all(dir.join("nested")).expect("nested dirs are creatable");
        fs::write(dir.join("nested/file.txt"), "content").expect("the file is writable");
        dir.path().to_path_buf()
    };
    assert!(!path.exists(), "the tree went with the value: {path:?}");
}
