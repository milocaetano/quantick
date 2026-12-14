use super::*;

/// Each lookup answers a path or `None` on whatever OS runs the tests,
/// and a path it does answer is absolute — never a relative guess.
#[test]
fn each_lookup_answers_an_absolute_path_or_none() {
    for (name, found) in [("documents", documents_dir()), ("home", home_dir())] {
        if let Some(path) = found {
            assert!(path.is_absolute(), "{name} folder is absolute: {path:?}");
        }
    }
}
