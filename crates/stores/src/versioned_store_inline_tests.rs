use super::fixture::{CORRUPT, kept_as};
use super::*;

const VERSION: u32 = 3;

/// Version 3 reads versions 1 and 2; each step appends its `from` to
/// `steps`, and a document holding `refuse` fails its step.
const FORMAT: Format = Format {
    current: VERSION,
    oldest: 1,
    migrate: |from, raw| {
        if raw.contains_key("refuse") {
            return Err(StoreError::Migration(
                "a key the step cannot carry".to_owned(),
            ));
        }
        let mut steps = raw
            .remove("steps")
            .and_then(|steps| steps.as_array().cloned())
            .unwrap_or_default();
        steps.push(i64::from(from).into());
        raw.insert("steps".to_owned(), steps.into());
        Ok(())
    },
};

#[derive(Debug, PartialEq, serde::Deserialize)]
struct Document {
    version: u32,
    #[serde(default)]
    steps: Vec<u32>,
}

fn parse(text: &str) -> Result<Document, Unusable> {
    parse_versioned(text, &FORMAT)
}

fn temp_path(name: &str) -> PathBuf {
    crate::scratch::thread_dir("versioned-store").join(format!("{name}.toml"))
}

fn files_beside(path: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(path.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(path.file_stem().unwrap().to_str().unwrap()))
        .collect();
    names.sort();
    names
}

#[test]
fn an_unusable_file_is_kept_byte_for_byte_in_the_first_free_slot() {
    // (row, original bytes, quarantine slots already taken, expected slot, notice cause)
    let rows: [(&str, &[u8], u32, u32, &str); 5] = [
        ("corrupt", CORRUPT, 0, 1, "the file is unreadable"),
        (
            "not-utf8",
            &[0xff, 0xfe, 0x00, 0x41],
            0,
            1,
            "the file is unreadable",
        ),
        ("too-old", b"version = 0\n", 0, 1, "format version 0"),
        (
            "step-fails",
            b"version = 2\nrefuse = true\n",
            0,
            1,
            "the file is unreadable",
        ),
        ("second-bad-file", CORRUPT, 1, 2, "the file is unreadable"),
    ];
    for (row, original, taken, slot, cause) in rows {
        let path = temp_path(row);
        std::fs::write(&path, original).unwrap();
        for earlier in 1..=taken {
            std::fs::write(kept_as(&path, earlier), b"an earlier one").unwrap();
        }

        let kept = kept_as(&path, slot);
        assert_eq!(
            open(&path, "Test store", parse),
            Opened::SetAside(kept.clone()),
            "{row}"
        );
        assert!(!path.exists(), "{row}: the original left its path");
        assert_eq!(
            std::fs::read(&kept).unwrap(),
            original,
            "{row}: kept byte for byte"
        );
        for earlier in 1..=taken {
            assert_eq!(
                std::fs::read(kept_as(&path, earlier)).unwrap(),
                b"an earlier one",
                "{row}: an earlier quarantine is never overwritten"
            );
        }
        let notice = notice(&path).unwrap_or_else(|| panic!("{row}: a notice"));
        assert!(
            notice.starts_with("Test store not restored:"),
            "{row}: {notice}"
        );
        assert!(notice.contains(cause), "{row}: {notice}");
        assert!(
            notice.contains(&*kept.file_name().unwrap().to_string_lossy()),
            "{row}: {notice}"
        );
        assert!(
            notice.contains(&*path.file_name().unwrap().to_string_lossy())
                && notice.contains("renamed to")
                && notice.contains("not deleted"),
            "{row}: names the file, the rename and that nothing was deleted: {notice}"
        );
        assert!(!notice.contains('\n'), "{row}: one line");
        assert!(guard(&path).is_ok(), "{row}: the next save may write");
    }
}

#[test]
fn a_file_that_cannot_be_moved_aside_refuses_every_write_to_its_path() {
    use quantick_workspace::write_refusal::{WritesRefused, refuse_writes_on_this_thread};
    // (row, the session writes no store, the rename fails)
    for (row, saves_off, rename_fails) in
        [("rename-denied", false, true), ("saves-off", true, false)]
    {
        let path = temp_path(row);
        std::fs::write(&path, CORRUPT).unwrap();
        if saves_off {
            refuse_writes_on_this_thread(Some(WritesRefused {
                hooks: vec!["QUANTICK_UI_STATE".to_owned()],
            }));
        }

        let opened = open_with(&path, "Test store", parse, |from, to| {
            if rename_fails {
                Err(std::io::Error::other("denied"))
            } else {
                std::fs::rename(from, to)
            }
        });
        refuse_writes_on_this_thread(None);

        assert_eq!(opened, Opened::Refused, "{row}");
        assert!(guard(&path).is_err(), "{row}: the write gate refuses");
        assert!(
            crate::atomic_write::atomic_write(&path, "version = 3\n").is_err(),
            "{row}: a store write is refused"
        );
        assert_eq!(std::fs::read(&path).unwrap(), CORRUPT, "{row}: untouched");
        assert_eq!(
            files_beside(&path),
            [format!("{row}.toml")],
            "{row}: nothing written beside it"
        );
        let notice = notice(&path).expect("a notice");
        assert!(notice.contains("saving it is off"), "{row}: {notice}");
    }
}

#[test]
fn a_missing_file_is_missing_and_nothing_is_set_aside() {
    let path = temp_path("never-written");
    assert_eq!(open(&path, "Test store", parse), Opened::Missing);
    assert_eq!(notice(&path), None);
    assert!(files_beside(&path).is_empty(), "nothing renamed or written");
    assert!(guard(&path).is_ok(), "saving is not refused");
}

#[test]
fn a_current_file_loads_and_stays_in_place() {
    let path = temp_path("current");
    std::fs::write(&path, "version = 3\n").unwrap();
    assert_eq!(
        open(&path, "Test store", parse),
        Opened::Loaded(Document {
            version: VERSION,
            steps: Vec::new()
        })
    );
    assert_eq!(files_beside(&path), ["current.toml"]);
    assert_eq!(notice(&path), None);
}

#[test]
fn an_older_file_is_migrated_one_step_per_version_in_order() {
    // (row, file, the steps it takes)
    for (row, text, steps) in [
        ("v1", "version = 1\n", vec![1, 2]),
        ("v2", "version = 2\n", vec![2]),
        ("v3", "version = 3\n", vec![]),
    ] {
        assert_eq!(
            parse(text),
            Ok(Document {
                version: VERSION,
                steps
            }),
            "{row}"
        );
    }
    assert_eq!(
        parse_versioned::<Document>("version = 1\n", &Format::only(VERSION)),
        Err(Unusable::Version(1)),
        "a store that declares no step reads no older version"
    );
    // (row, file): not a version this build can read the key of.
    for (row, text) in [
        ("a string", "version = \"3\"\n"),
        ("out of range", "version = -1\n"),
        ("missing where the document requires it", ""),
    ] {
        assert!(matches!(parse(text), Err(Unusable::Unreadable(_))), "{row}");
    }
}

#[test]
fn a_file_from_a_newer_build_stays_in_place_and_is_never_written() {
    let path = temp_path("newer");
    let original = b"version = 4\nfield_this_build_lacks = 1\n";
    std::fs::write(&path, original).unwrap();

    assert_eq!(open(&path, "Test store", parse), Opened::Refused);

    assert_eq!(std::fs::read(&path).unwrap(), original, "not moved");
    assert!(
        crate::atomic_write::atomic_write(&path, "version = 3\n").is_err(),
        "a store write is refused"
    );
    assert_eq!(std::fs::read(&path).unwrap(), original, "not written over");
    assert_eq!(files_beside(&path), ["newer.toml"], "nothing set aside");
    assert_eq!(
        notice(&path).as_deref(),
        Some(
            "Test store not restored: a newer quantick wrote it (format version 4); \
                 newer.toml was kept as it is, not deleted, and is not saved this session"
        )
    );
}

#[test]
fn every_path_set_aside_or_refused_is_listed_in_path_order_and_a_clean_load_is_not() {
    let dir = temp_path("listed").with_extension("");
    std::fs::create_dir_all(&dir).unwrap();
    let (broken, newer, clean) = (dir.join("b.toml"), dir.join("a.toml"), dir.join("c.toml"));
    std::fs::write(&broken, CORRUPT).unwrap();
    std::fs::write(&newer, "version = 4\n").unwrap();
    std::fs::write(&clean, "version = 3\n").unwrap();

    let _ = open(&broken, "Test store", parse);
    let _ = open(&newer, "Test store", parse);
    let _ = open(&clean, "Test store", parse);

    let listed: Vec<_> = notices()
        .into_iter()
        .filter(|(path, _)| path.starts_with(&dir))
        .collect();
    let paths: Vec<_> = listed.iter().map(|(path, _)| path.clone()).collect();
    assert_eq!(paths, [newer, broken], "path order, the clean load absent");
    assert!(listed[0].1.contains("format version 4"), "{}", listed[0].1);
    assert!(listed[0].1.contains("a.toml was kept"), "{}", listed[0].1);
    assert!(
        listed[1]
            .1
            .contains("b.toml was renamed to b.toml.unreadable-1, not deleted"),
        "{}",
        listed[1].1
    );
    let line = notices_line().expect("two notices are recorded");
    assert!(
        line.contains(&listed[0].1) && line.contains(&listed[1].1) && !line.contains('\n'),
        "one line holding both notices: {line}"
    );
    let mine: Vec<_> = records()
        .into_iter()
        .filter(|record| record.path.starts_with(&dir))
        .collect();
    assert_eq!(
        mine.iter().map(|record| &record.kind).collect::<Vec<_>>(),
        [
            &SetAsideKind::NewerKept { version: 4 },
            &SetAsideKind::SetAside {
                renamed_to: dir.join("b.toml.unreadable-1")
            }
        ]
    );
    assert_eq!(
        mine.iter()
            .map(|record| record.notice.as_str())
            .collect::<Vec<_>>(),
        [listed[0].1.as_str(), listed[1].1.as_str()],
        "the notices are the records' own text"
    );
}
