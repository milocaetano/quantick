use super::*;

#[test]
fn requests_notifications_and_responses_are_told_apart() {
    assert_eq!(
        parse(r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#).unwrap(),
        Message::Request {
            id: json!(1),
            method: "ping".to_owned(),
            params: None
        }
    );
    assert_eq!(
        parse(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).unwrap(),
        Message::Notification {
            method: "notifications/initialized".to_owned(),
            params: None
        }
    );
    assert_eq!(
        parse(r#"{"jsonrpc":"2.0","id":"x","result":{}}"#).unwrap(),
        Message::Response { id: json!("x") }
    );
    // An id with a non-string method, or with neither result nor error,
    // is not a response to drop: it is a malformed request to answer.
    assert_eq!(
        parse(r#"{"jsonrpc":"2.0","id":7,"method":5}"#).unwrap(),
        Message::Malformed {
            id: json!(7),
            reason: MALFORMED_WITH_ID
        }
    );
    assert_eq!(
        parse(r#"{"jsonrpc":"2.0","id":8,"params":{}}"#).unwrap(),
        Message::Malformed {
            id: json!(8),
            reason: MALFORMED_WITH_ID
        }
    );
}

#[test]
fn malformed_lines_are_errors_with_the_standard_codes() {
    assert_eq!(parse("not json").unwrap_err().code, PARSE_ERROR);
    assert_eq!(parse("[]").unwrap_err().code, INVALID_REQUEST);
    assert_eq!(parse("42").unwrap_err().code, INVALID_REQUEST);
    assert_eq!(
        parse(r#"{"jsonrpc":"1.0","id":1,"method":"ping"}"#)
            .unwrap_err()
            .code,
        INVALID_REQUEST
    );
    assert_eq!(
        parse(r#"{"jsonrpc":"2.0"}"#).unwrap_err().code,
        INVALID_REQUEST
    );
    assert_eq!(
        parse(r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#)
            .unwrap_err()
            .code,
        INVALID_REQUEST
    );
}

#[test]
fn frames_carry_the_id_back_and_null_when_there_is_none() {
    let ok = success(&json!(7), json!({"a": 1}));
    assert_eq!(ok["id"], 7);
    assert_eq!(ok["result"]["a"], 1);
    let err = failure(None, &RpcError::new(PARSE_ERROR, "bad"));
    assert!(err["id"].is_null());
    assert_eq!(err["error"]["code"], PARSE_ERROR);
    let with_data = failure(
        Some(&json!("r")),
        &RpcError::new(INVALID_PARAMS, "bad").with_data(json!({"field": "x"})),
    );
    assert_eq!(with_data["id"], "r");
    assert_eq!(with_data["error"]["data"]["field"], "x");
}
