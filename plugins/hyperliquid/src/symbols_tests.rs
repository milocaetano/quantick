use super::*;

#[test]
fn the_list_leaves_out_what_could_not_be_opened() {
    let reply = r#"{"channel":"post","data":{"id":1,"response":{"type":"info","payload":{
        "type":"meta","data":{"universe":[
            {"name":"SOL","szDecimals":2},
            {"name":"kPEPE","szDecimals":0},
            {"name":"GONE","szDecimals":1,"isDelisted":true}]}}}}}"#;
    let symbols: Vec<String> = match parse(reply) {
        Some(Ok(listed)) => listed.into_iter().map(|one| one.symbol).collect(),
        other => vec![format!("{other:?}")],
    };
    assert_eq!(symbols, ["SOL", "kPEPE"]);
    for (typed, sent) in [("sol", "SOL"), ("kPEPE", "kPEPE"), ("kaito", "KAITO")] {
        assert_eq!(crate::coin(typed), sent);
    }
    assert_eq!(parse(r#"{"channel":"pong"}"#), None);
    let refused = r#"{"channel":"post","data":{"id":1,"response":{"type":"error"}}}"#;
    assert!(matches!(parse(refused), Some(Err(_))));
}
