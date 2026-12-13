use super::*;

struct HeaderThenPanic {
    header: io::Cursor<[u8; FRAME_HEADER_BYTES]>,
    payload_read_attempted: bool,
}

impl Read for HeaderThenPanic {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.header.read(buffer)?;
        if read == 0 {
            self.payload_read_attempted = true;
            panic!("codec read payload after rejecting its declared length");
        }
        Ok(read)
    }
}

#[test]
fn oversized_header_is_rejected_before_payload_read_or_allocation() {
    let codec = BoundedCodec::with_limits(32, 16, 32, 8, 16).unwrap();
    let mut reader = HeaderThenPanic {
        header: io::Cursor::new(17u32.to_be_bytes()),
        payload_read_attempted: false,
    };
    let result = codec.read::<Value>(FrameRole::Request, &mut reader);
    assert_eq!(
        result,
        Err(CodecError::PayloadTooLarge {
            declared: 17,
            limit: 16
        })
    );
    assert!(!reader.payload_read_attempted);
}

#[test]
fn pre_authentication_codec_uses_the_smaller_handshake_ceiling() {
    let codec = BoundedCodec::handshake();
    let declared = u32::try_from(CONTROL_HANDSHAKE_MAX_BYTES + 1).unwrap();
    let mut reader = HeaderThenPanic {
        header: io::Cursor::new(declared.to_be_bytes()),
        payload_read_attempted: false,
    };
    assert_eq!(
        codec.read::<Value>(FrameRole::Request, &mut reader),
        Err(CodecError::PayloadTooLarge {
            declared: CONTROL_HANDSHAKE_MAX_BYTES + 1,
            limit: CONTROL_HANDSHAKE_MAX_BYTES,
        })
    );
    assert!(!reader.payload_read_attempted);
}

#[test]
fn codec_rejects_floats_and_excess_depth() {
    let codec = BoundedCodec::with_limits(128, 128, 128, 2, 32).unwrap();
    assert_eq!(
        codec.encode(FrameRole::Request, &serde_json::json!(1.5)),
        Err(CodecError::FloatingPointNumber)
    );
    assert!(matches!(
        codec.encode(FrameRole::Request, &serde_json::json!({"a": {"b": {}}})),
        Err(CodecError::JsonTooDeep { .. })
    ));
    let short_strings = BoundedCodec::with_limits(128, 128, 128, 2, 4).unwrap();
    assert!(matches!(
        short_strings.encode(FrameRole::Request, &serde_json::json!("12345")),
        Err(CodecError::StringTooLarge { .. })
    ));
}

#[test]
fn custom_limits_cannot_raise_a_reviewed_hard_bound() {
    assert_eq!(
        BoundedCodec::with_limits(
            CONTROL_PROTOCOL_MAX_FRAME_BYTES + 1,
            CONTROL_MAX_REQUEST_BYTES,
            CONTROL_MAX_RESPONSE_BYTES,
            CONTROL_MAX_JSON_DEPTH,
            CONTROL_MAX_STRING_BYTES,
        )
        .unwrap_err(),
        CodecError::InvalidLimits
    );
}
