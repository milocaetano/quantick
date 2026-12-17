#![no_main]

use libfuzzer_sys::fuzz_target;
use quantick_control::codec::BoundedCodec;

// The bytes a client sends over the gateway's loopback listener, entered the
// way the listener enters them: the handshake read under the pre-authentication
// codec, then each request read off the stream under the full codec. The frame
// decoder is the same path a caller holding a whole frame takes.
fuzz_target!(|data: &[u8]| {
    let _ = BoundedCodec::handshake().read_handshake_request(&mut &data[..]);
    let codec = BoundedCodec::default();
    let _ = codec.read_request(&mut &data[..]);
    let _ = codec.decode_request_frame(data);
});
