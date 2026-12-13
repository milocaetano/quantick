use super::{BoundedLine, BoundedLineReader, MAX_LINE_BYTES};

/// The reader is generic so the app can point it at a launched bridge's
/// stderr, not just a socket. A cursor stands in for both.
#[tokio::test]
async fn it_reads_lines_from_any_source_not_just_a_socket() {
    let source = std::io::Cursor::new(b"first\nsecond\r\n".to_vec());
    let mut reader = BoundedLineReader::new(source);
    assert_eq!(
        reader.next_line().await.unwrap(),
        BoundedLine::Line("first".to_owned())
    );
    // A CRLF terminator loses the carriage return, like the socket path.
    assert_eq!(
        reader.next_line().await.unwrap(),
        BoundedLine::Line("second".to_owned())
    );
    assert_eq!(reader.next_line().await.unwrap(), BoundedLine::Eof);
}

#[tokio::test]
async fn an_endless_line_is_capped_and_reading_continues() {
    // The failure this bound exists for: output with no newline in it.
    // The oversized line is dropped, and the line after it still arrives.
    let mut bytes = vec![b'x'; MAX_LINE_BYTES + 10];
    bytes.push(b'\n');
    bytes.extend_from_slice(b"survivor\n");
    let mut reader = BoundedLineReader::new(std::io::Cursor::new(bytes));
    assert_eq!(reader.next_line().await.unwrap(), BoundedLine::TooLong);
    assert_eq!(
        reader.next_line().await.unwrap(),
        BoundedLine::Line("survivor".to_owned())
    );
}

#[tokio::test]
async fn the_tail_of_a_line_far_past_the_cap_never_arrives_as_a_line() {
    // Found by the line-reader property: the cap is crossed before the
    // newline is in the buffer, and the rest of the line used to be
    // framed as a line of its own, decoded as if the peer had sent it.
    let mut bytes = vec![b'x'; 3 * MAX_LINE_BYTES];
    bytes.extend_from_slice(b"{\"type\":\"bye\",\"reason\":\"tail\"}\nsurvivor\n");
    let mut reader = BoundedLineReader::new(std::io::Cursor::new(bytes));
    assert_eq!(reader.next_line().await.unwrap(), BoundedLine::TooLong);
    assert_eq!(
        reader.next_line().await.unwrap(),
        BoundedLine::Line("survivor".to_owned())
    );
    assert_eq!(reader.next_line().await.unwrap(), BoundedLine::Eof);
}

#[tokio::test]
async fn invalid_utf8_is_reported_and_skipped_not_fatal() {
    // A Windows-encoded path inside a Python traceback is exactly this.
    let mut bytes = b"before\n".to_vec();
    bytes.extend_from_slice(&[0xFF, 0xFE, b'\n']);
    bytes.extend_from_slice(b"after\n");
    let mut reader = BoundedLineReader::new(std::io::Cursor::new(bytes));
    assert_eq!(
        reader.next_line().await.unwrap(),
        BoundedLine::Line("before".to_owned())
    );
    assert_eq!(
        reader.next_line().await.unwrap(),
        BoundedLine::NotUtf8 { len: 2 }
    );
    assert_eq!(
        reader.next_line().await.unwrap(),
        BoundedLine::Line("after".to_owned()),
        "one unreadable line must not end the stream"
    );
}
