use super::*;
use crate::scratch::ScratchDir;

#[test]
fn a_broken_file_is_refused_below_the_application() {
    let scratch = ScratchDir::new("broken-deals");
    let path = scratch.write("broken.deals", "not a deal recording\n");
    let error = read_file(&path).unwrap_err();
    assert!(error.to_string().contains("line 1"), "{error}");
}
