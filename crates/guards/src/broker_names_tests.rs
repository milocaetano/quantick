use super::*;
use crate::lines;
use crate::scratch_dir::ScratchDir;

const MANIFEST: &str = "schema = 1\nid = \"acme-markets\"\nname = \"Acme Markets\"\n\
    [[settings]]\nid = \"user\"\n\
    [[feeds]]\nid = \"acme-perpetual\"\nname = \"Perpetual\"\n";

/// A workspace with one plugin and one file of code.
fn workspace(path: &str, source: &str) -> ScratchDir {
    let root = ScratchDir::new("broker-names");
    for (path, text) in [
        ("plugins/acme/plugin.toml", MANIFEST),
        ("plugins/zed/plugin.toml", "id = \"zed\"\n"),
        (path, source),
    ] {
        let file = root.join(path);
        fs::create_dir_all(file.parent().expect("a folder")).expect("scratch dirs are creatable");
        fs::write(file, text).expect("the file is writable");
    }
    root
}

/// A file, its text, and the line and word found in it.
type Row<'a> = (&'a str, &'a str, Option<(usize, &'a str)>);

#[test]
fn production_code_names_no_broker_that_is_a_plugin() {
    let source = "crates/feed/src/lib.rs";
    let rows: [Row; 18] = [
        (
            source,
            "const A: &str = \"acme-markets\";",
            Some((1, "acme-markets")),
        ),
        (
            source,
            "const A: &str = \"ACME_MARKETS\";",
            Some((1, "ACME_MARKETS")),
        ),
        (
            source,
            "\n\nuse other::AcmePerpetual;",
            Some((3, "AcmePerpetual")),
        ),
        (
            source,
            "let url = \"https://acme-markets.com\";",
            Some((1, "acme-markets")),
        ),
        (
            "tools/probe.py",
            "FEED = 'acme-perpetual'",
            Some((1, "acme-perpetual")),
        ),
        // A long name is found inside a longer word.
        (
            source,
            "spawn_acme_markets();",
            Some((1, "spawn_acme_markets")),
        ),
        (
            source,
            "let acme_markets_rate = 1;",
            Some((1, "acme_markets_rate")),
        ),
        (
            source,
            "struct AcmeMarketsFeed;",
            Some((1, "AcmeMarketsFeed")),
        ),
        // A short one only as a whole word.
        (source, "let a = zed;", Some((1, "zed"))),
        (source, "let a = amazed;", None),
        // Parts of a name are other words.
        (source, "let markets = acme.user;", None),
        // Comments, tests and fixtures say what they like.
        (
            source,
            "// acme-markets\n/* acme-markets\n */ fn a() {}",
            None,
        ),
        (source, "fn a() {} // acme-markets", None),
        (
            source,
            "#[cfg(test)]\nmod t {\n    const A: &str = \"acme-markets\";\n}",
            None,
        ),
        ("tools/probe.py", "# acme-markets", None),
        (
            "crates/feed/src/lib_tests.rs",
            "const A: &str = \"acme-markets\";",
            None,
        ),
        (
            "crates/feed/fixtures/a.toml",
            "feed = \"acme-markets\"",
            None,
        ),
        (
            "plugins/other/src/lib.rs",
            "const A: &str = \"acme-markets\";",
            None,
        ),
    ];
    for (path, text, wanted) in rows {
        let found = check(workspace(path, text).path());
        let wanted = wanted.map_or_else(String::new, |(line, word)| {
            format!("{path}:{line}: names the broker `{word}` — {RULE}")
        });
        assert_eq!(lines(&found), wanted, "{path}: {text}");
    }
}

#[test]
fn an_allowed_file_may_name_one_until_it_no_longer_does() {
    let list = "tools/release/build.py";
    let named = workspace(list, "SHIPPED = [\"acme-markets\"]\n");
    assert_eq!(lines(&check(named.path())), "");
    let stale = workspace(list, "SHIPPED = []\n");
    assert_eq!(
        lines(&check(stale.path())),
        format!("{list}: listed in ALLOWED and names no broker: take the entry out")
    );
}
