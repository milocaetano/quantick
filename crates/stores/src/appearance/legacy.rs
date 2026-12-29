//! Recognize exact bundled documents saved before the current palette.
//! Each entry is the FNV-1a hash of an unmodified, LF-normalised Git blob of a
//! past `crates/appearance/themes/{light,dark}.toml`, frozen beside the commit
//! it came from. Only a byte-exact document hashes into a table. Each table
//! ends on the bundle as it is now: a test fails until a changed theme's hash
//! is appended, so the one before it stays recognised.

const LIGHT_HASHES: [u64; 27] = [
    0xdde0_f212_3162_e309, // e4a9249b
    0x8392_443f_543b_1914, // e24a42a3
    0xa1bb_57fb_7807_ae1d, // 8bb894e1
    0x204b_7e95_6d31_5605, // 66aa9abc
    0x98f1_97c1_2fcb_3dca, // 90d18edf
    0xd46a_4cf1_a0e2_1df3, // 7ec67e50
    0xaaec_3d2f_0144_ee00, // d4a42dc1
    0x9369_a4f8_cc29_1df7, // ab24b5e3
    0x0c08_c7c9_cd21_3f30, // ee7ea6b5
    0x8307_6c45_4164_1358, // f32407a0
    0x0ac1_f6f2_2744_3bee, // fe595c70
    0xdccb_eb94_a1ad_9b46, // 9c443e08
    0xb395_2557_354f_7466, // 297976ae
    0xb93b_7924_2fe7_6481, // 4b4dbe17
    0xb0e4_e1b2_cb54_527b, // 1a94dcf5
    0x4720_bc55_cd82_4e24, // 087454de
    0x44bf_396b_a053_4676, // 622236a9
    0xca2b_d039_4e98_d11f, // e4be9c08
    0xd89b_8b6c_933b_041e, // a1bee7e4
    0x3640_611e_70fb_dd9a, // 6a5551a0
    0xa7aa_c0eb_0b4a_65dd, // d7c2ceba
    0xad17_2359_d1fa_fd54, // 3d072cc2
    0xf2b4_d530_54f6_6f44, // e09a084f
    0xe3b9_3034_fd03_b2d0, // a6784e11
    0xf802_064f_4fd9_3800, // b8e2a0c8
    0xba08_b3b5_c0a5_4513, // 5e826ef3
    0x055a_a54c_1d6a_d15a, // the bundle now
];
const DARK_HASHES: [u64; 10] = [
    0x83a1_6641_7cb8_4c86, // 66aa9abc
    0xf18e_d510_a38f_db31, // 7ec67e50
    0xbc0d_56fb_325b_dd4b, // d4a42dc1
    0x7b52_6919_49e5_723b, // ee7ea6b5
    0xf6b0_0634_faf2_609b, // f32407a0
    0x91e8_9206_c438_ee24, // e4be9c08
    0xcd14_dd22_cbde_e4c1, // 6a5551a0
    0x3627_6835_03ee_7f87, // d7c2ceba
    0x67e8_99fa_b5d9_a9f9, // e09a084f
    0x7348_3537_da7d_8337, // the bundle now
];

/// Only generated choice siblings call this; authored base documents stay exact.
/// Loading publishes current defaults without writing the old file. The next
/// explicit save uses the canonical source through the ordinary write gate.
pub(super) fn current_source(source: &str) -> Option<&'static str> {
    let hash = fnv1a(source.replace("\r\n", "\n").as_bytes());
    if DARK_HASHES.contains(&hash) {
        return Some(quantick_appearance::DARK);
    }
    LIGHT_HASHES
        .contains(&hash)
        .then_some(quantick_appearance::LIGHT)
}

/// 64-bit FNV-1a; the tables above are frozen in it, so it must never change.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

#[cfg(test)]
#[path = "legacy_tests.rs"]
mod tests;
