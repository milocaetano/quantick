use super::{PeerIdentity, identify, snippet};

/// Run `identify` over a fixed byte script, as the refusal path does over
/// a socket.
async fn identify_bytes(script: &str) -> PeerIdentity {
    identify(std::io::Cursor::new(script.as_bytes().to_vec())).await
}

fn hello_for(symbol: &str) -> String {
    format!(
        "{{\"type\":\"hello\",\"schema\":1,\"bridge\":\"test\",\"bridge_version\":\"0\",\
             \"symbol\":\"{symbol}\",\"broker_symbol\":\"{symbol}\",\"digits\":2,\
             \"server_utc_offset_s\":0}}\n"
    )
}

#[tokio::test]
async fn a_refusal_advises_by_what_the_intruder_actually_streams() {
    // Two bridges on one port is three different mistakes, and the advice
    // has to follow the evidence. The same symbol twice is a duplicate
    // chart: telling that user to map a port would send them to edit a
    // file that cannot help them.
    let same = identify_bytes(&hello_for("XAUUSD")).await;
    assert_eq!(same.said, "hello");
    assert_eq!(same.symbol.as_deref(), Some("XAUUSD"));
    let same = same.diagnose("XAUUSD");
    assert_eq!(same.code, "same_symbol");
    assert!(same.advice.contains("another chart"), "{}", same.advice);
    assert!(
        !same.advice.contains("InpPort"),
        "there is no port to map here: {}",
        same.advice
    );

    // A different symbol is the port-mapping case, and the only one where
    // naming InpPort is the right instruction.
    let other = identify_bytes(&hello_for("US500")).await.diagnose("XAUUSD");
    assert_eq!(other.code, "other_symbol");
    assert!(other.advice.contains("InpPort"), "{}", other.advice);

    // Nothing identified itself: neither fix above is supported, so the
    // advice claims neither.
    let mute = identify_bytes("{\"type\":\"bye\",\"reason\":\"x\"}\n").await;
    assert_eq!(mute.said, "other_message");
    let garbage = identify_bytes("not json at all\n").await;
    assert_eq!(garbage.said, "undecodable");
    let hung_up = identify_bytes("").await;
    assert_eq!(hung_up.said, "closed");
    for unknown in [mute, garbage, hung_up, PeerIdentity::UNREAD] {
        let unknown = unknown.diagnose("XAUUSD");
        assert_eq!(unknown.code, "unidentified");
        assert!(unknown.advice.contains("never said"), "{}", unknown.advice);
    }
    // The one classification the reader never produces on its own: a peer
    // closed before it was given a window at all.
    assert_eq!(PeerIdentity::UNREAD.said, "not_read");
}

#[test]
fn snippet_truncates_on_char_boundaries() {
    // 1 ASCII byte then two-byte chars: byte 120 falls mid-codepoint,
    // which the old byte slice panicked on.
    let line = format!("x{}", "é".repeat(200));
    assert_eq!(snippet(&line).chars().count(), 120);

    let short = "short line";
    assert_eq!(snippet(short), short);

    let exact: String = "a".repeat(120);
    assert_eq!(snippet(&exact), exact);
}
