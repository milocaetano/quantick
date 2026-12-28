use super::*;
use crate::scratch::ScratchDir;

fn decision(at: i64, sources: &[&str]) -> Decision {
    let said = |source: &&str| LockSaid {
        script: "risk.js".to_owned(),
        source: (*source).into(),
        inputs: json!({ "Most points": "40" }),
        reads: json!({ "1m": 5 }),
        answers: json!([]),
        answer: json!({ "says": "nothing" }),
        took_us: Some(900),
    };
    Decision {
        utc_ms: at,
        replay: false,
        question: json!({ "day": { "closes": [{ "result": "-5" }] } }),
        bars: json!({ "1m": [] }),
        locks: sources.iter().map(said).collect(),
        outcome: json!({ "order": "sent" }),
    }
}

fn rows(path: &Path) -> Vec<Value> {
    let text = fs::read_to_string(path).expect("it reads");
    (text.lines())
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

/// The texts of a file, and the texts its decisions name, in order.
fn texts(path: &Path) -> (Vec<String>, Vec<String>) {
    let text = |value: &Value| value.as_str().map(str::to_owned);
    let (mut held, mut named) = (Vec::new(), Vec::new());
    for row in rows(path) {
        held.extend(text(&row["text"]));
        let locks = row["decision"]["locks"].as_array().cloned();
        named.extend(locks.into_iter().flatten().filter_map(|l| text(&l["text"])));
    }
    (held, named)
}

#[test]
fn each_text_stands_once_before_the_decisions_that_name_it() {
    let dir = ScratchDir::new("lock-decisions");
    let path = dir.join(FILE);
    let mut kept = LockDecisions::new(&path);
    kept.keep(&decision(1, &["a", "b", "a"])).expect("kept");
    kept.keep(&decision(2, &["b"])).expect("kept");
    // Another run, and another window writing between two of its writes.
    let mut other = LockDecisions::new(&path);
    other.keep(&decision(3, &["a", "c"])).expect("kept");
    kept.keep(&decision(4, &["c"])).expect("kept");
    let (held, named) = texts(&path);
    assert_eq!(held.len(), 3, "{held:?}");
    assert_eq!(named.len(), 7);
    assert!(named.iter().all(|text| held.contains(text)));
    let rows = rows(&path);
    assert_eq!(rows[0]["source"], "a");
    let first = &rows[2]["decision"];
    assert_eq!(first["question"]["day"]["closes"][0]["result"], "-5");
    assert_eq!(first["locks"][0]["took_us"], 900);
}

#[test]
fn a_full_file_becomes_the_older_one_and_each_explains_itself() {
    let dir = ScratchDir::new("lock-decisions-full");
    let path = dir.join(FILE);
    let mut kept = LockDecisions::new(&path);
    kept.most = 2_000;
    for at in 0..40 {
        kept.keep(&decision(at, &["a"])).expect("kept");
        for file in [FILE, OLDER_FILE] {
            let bytes = fs::metadata(dir.join(file)).map_or(0, |file| file.len());
            assert!(bytes <= 2_000, "{file}: {bytes}");
        }
    }
    let of = |file: &str| {
        let path = dir.join(file);
        let (held, named) = texts(&path);
        assert_eq!(held.len(), 1, "{file}");
        assert!(named.iter().all(|text| *text == held[0]), "{file}");
        rows(&path)
    };
    let older = of(OLDER_FILE).last().expect("rows")["decision"]["utc_ms"].clone();
    let newer = of(FILE)[1]["decision"]["utc_ms"].clone();
    assert_eq!(older.as_i64().map(|at| at + 1), newer.as_i64());
}

#[test]
fn a_row_cut_short_costs_no_later_one() {
    let dir = ScratchDir::new("lock-decisions-cut");
    let path = dir.join(FILE);
    let mut kept = LockDecisions::new(&path);
    kept.keep(&decision(1, &["a"])).expect("kept");
    let whole = fs::read(&path).expect("reads");
    fs::write(&path, &whole[..whole.len() - 20]).expect("cut");
    kept.keep(&decision(2, &["a"])).expect("kept");
    let rows = rows(&path);
    assert_eq!(rows.len(), 2, "the text and the later decision");
    assert_eq!(rows[1]["decision"]["utc_ms"], 2);
}

#[test]
fn a_session_that_saves_nothing_keeps_none_and_says_so() {
    let dir = ScratchDir::new("lock-decisions-refused");
    let path = dir.join(FILE);
    let _refused = quantick_workspace::write_refusal::refuse_test_writes();
    let error = LockDecisions::new(&path).keep(&decision(1, &["a"]));
    let error = error.expect_err("refused").to_string();
    assert!(error.contains("saving is off"), "{error}");
    assert!(!path.exists());
}
