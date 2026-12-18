//! The provider's HTTP exchange against a local fixture endpoint.
use super::*;
use quantick_session::script_strategies::ScriptPlacement;
use quantick_ui_model::strategy_describe::Turn;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};

/// An endpoint answering one POST per reply in `replies`, in order, each with
/// the reply as the chat message; it hands back the JSON bodies it received.
pub(super) fn endpoint(replies: Vec<Value>) -> (String, std::thread::JoinHandle<Vec<Value>>) {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let endpoint = format!(
        "http://{}/v1/chat/completions",
        listener.local_addr().unwrap()
    );
    let handle = std::thread::spawn(move || {
        replies
            .into_iter()
            .map(|reply| answer(&listener, &reply))
            .collect()
    });
    (endpoint, handle)
}

fn answer(listener: &std::net::TcpListener, reply: &Value) -> Value {
    let (mut stream, _) = listener.accept().unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut reader = BufReader::new(&stream);
    let mut headers = String::new();
    loop {
        let mut line = String::new();
        assert!(reader.read_line(&mut line).unwrap() > 0);
        if line == "\r\n" {
            break;
        }
        headers.push_str(&line);
    }
    assert!(headers.starts_with("POST /v1/chat/completions "));
    assert!(
        headers
            .to_lowercase()
            .contains("authorization: bearer fixture-credential")
    );
    let len = headers
        .to_lowercase()
        .lines()
        .find_map(|line| {
            line.strip_prefix("content-length: ")
                .and_then(|n| n.parse::<usize>().ok())
        })
        .unwrap();
    let mut body = vec![0; len];
    reader.read_exact(&mut body).unwrap();
    let payload =
        json!({"choices":[{"finish_reason":"stop","message":{"content":reply.to_string()}}]})
            .to_string();
    write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{payload}",payload.len()).unwrap();
    serde_json::from_slice(&body).unwrap()
}

pub(super) fn settings(endpoint: &str, key: &str) -> Settings {
    toml::from_str(&format!(
        "enabled=true\nprovider='openai-compatible'\nmodel='fixture'\nendpoint='{endpoint}'\n{key}"
    ))
    .unwrap()
}

/// An enabled section whose key is missing, blank or unresolved configures
/// no provider.
#[test]
fn keyless_settings_give_an_unavailable_worker() {
    for key in ["key_env='MISSING'", "key='   '", ""] {
        let worker = Worker::configured(
            settings("http://127.0.0.1:9/v1/chat/completions", key),
            |name| (name == "TEST_KEY").then(|| "fixture-credential".into()),
        )
        .unwrap();
        assert!(!worker.available(), "{key}");
    }
}

/// One submitted request is one authorized POST naming the configured model,
/// whose body never carries the credential, and its reply comes back parsed.
#[test]
fn a_request_posts_once_and_its_reply_comes_back() {
    let (endpoint, server) = endpoint(vec![json!({"question":"Both directions?"})]);
    let mut worker = Worker::configured(settings(&endpoint, "key_env='TEST_KEY'"), |name| {
        (name == "TEST_KEY").then(|| "fixture-credential".into())
    })
    .unwrap();
    let context = Context {
        workspace: quantick_workspace::lifetime::WorkspaceId(1),
        tab: 3,
        pane: 7,
        feed: "test".into(),
        symbol: "TEST".into(),
        bars: "renko:3".into(),
        placement: ScriptPlacement::Anywhere,
        indicators: vec![],
        drawings: vec![],
        availability: vec![],
        history: vec![],
    };
    worker
        .submit(Request {
            revision: 1,
            context: Arc::new(context),
            transcript: vec![Turn::Trader("Ring on reversal".into())],
            repair: None,
        })
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let completion = loop {
        if let Some(completion) = worker.poll() {
            break completion;
        }
        assert!(std::time::Instant::now() < deadline, "no reply");
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(
        completion,
        (1, Ok(Reply::Question("Both directions?".into())))
    );
    let request = &server.join().unwrap()[0];
    assert_eq!(request["model"], "fixture");
    assert!(!request.to_string().contains("fixture-credential"));
}
