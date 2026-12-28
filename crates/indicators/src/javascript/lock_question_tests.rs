use quantick_plugin_api::notices::{Reply, Tighten};
use serde_json::{Value, json};

use super::*;

fn asked() -> Value {
    json!({
        "id": "pause", "text": " Pause for 15 minutes? ", "seconds": 10,
        "yes": "Pause", "no": "Not now", "onYes": { "pause": 15 },
    })
}

#[test]
fn a_question_is_read_whole() {
    let asks = question(&asked()).expect("it is one");
    assert_eq!((asks.id.as_str(), asks.seconds), ("pause", 10));
    assert_eq!(asks.text, "Pause for 15 minutes?");
    assert_eq!((asks.yes.as_str(), asks.no.as_str()), ("Pause", "Not now"));
    assert_eq!(asks.on_yes, Tighten::Pause { minutes: 15 });
    let mut day = asked();
    day["onYes"] = json!({ "lockDay": true });
    assert_eq!(question(&day).expect("one").on_yes, Tighten::LockDay);
}

#[test]
fn a_wrong_number_or_text_is_a_fault_that_names_its_field() {
    let long = "x".repeat(201);
    let rows = [
        ("id", json!(""), "question.id"),
        ("text", json!("?"), "question.text"),
        ("text", json!(long), "question.text"),
        (
            "yes",
            json!("Pause until I have had a coffee"),
            "question.yes",
        ),
        ("no", json!(" "), "question.no"),
        ("seconds", json!(2), "question.seconds"),
        ("seconds", json!(31), "question.seconds"),
        ("seconds", json!(4.5), "question.seconds"),
        ("seconds", json!(-5), "question.seconds"),
        ("onYes", json!({ "pause": 0 }), "question.onYes.pause"),
        ("onYes", json!({ "pause": 241 }), "question.onYes.pause"),
        ("onYes", json!({ "pause": 1.5 }), "question.onYes.pause"),
    ];
    for (key, value, names) in rows {
        let mut wrong = asked();
        wrong[key] = value.clone();
        let fault = question(&wrong).expect_err(names).to_string();
        assert!(fault.contains(names), "{key} {value}: {fault}");
    }
}

#[test]
fn the_answers_are_told_by_id_word_and_time() {
    let reply = |reply, time: &str| LockReply {
        id: "pause".to_owned(),
        reply,
        time: time.to_owned(),
    };
    let told = replies_json(&[reply(Reply::No, "10:15"), reply(Reply::None, "10:40")]);
    let expected = json!([
        { "id": "pause", "answer": "no", "time": "10:15" },
        { "id": "pause", "answer": "none", "time": "10:40" },
    ]);
    assert_eq!(told, expected);
}
