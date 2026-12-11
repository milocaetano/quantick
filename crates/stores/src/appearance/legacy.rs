//! Recognize exact bundled documents saved before the current palette.
//! Each fixture is an unmodified Git blob of a past
//! `crates/appearance/themes/{light,dark}.toml`; its file name carries the
//! commit it came from. Fixtures must stay byte-exact to be recognized.

const LIGHT_SOURCES: [&str; 17] = [
    include_str!("legacy-light-e4a9249b.toml"),
    include_str!("legacy-light-e24a42a3.toml"),
    include_str!("legacy-light-8bb894e1.toml"),
    include_str!("legacy-light-66aa9abc.toml"),
    include_str!("legacy-light-90d18edf.toml"),
    include_str!("legacy-light-7ec67e50.toml"),
    include_str!("legacy-light-d4a42dc1.toml"),
    include_str!("legacy-light-ab24b5e3.toml"),
    include_str!("legacy-light-ee7ea6b5.toml"),
    include_str!("legacy-light-f32407a0.toml"),
    include_str!("legacy-light-fe595c70.toml"),
    include_str!("legacy-light-9c443e08.toml"),
    include_str!("legacy-light-297976ae.toml"),
    include_str!("legacy-light-4b4dbe17.toml"),
    include_str!("legacy-light-1a94dcf5.toml"),
    include_str!("legacy-light-087454de.toml"),
    include_str!("legacy-light-e4be9c08.toml"),
];
const DARK_SOURCES: [&str; 6] = [
    include_str!("legacy-dark-66aa9abc.toml"),
    include_str!("legacy-dark-7ec67e50.toml"),
    include_str!("legacy-dark-d4a42dc1.toml"),
    include_str!("legacy-dark-ee7ea6b5.toml"),
    include_str!("legacy-dark-f32407a0.toml"),
    include_str!("legacy-dark-e4be9c08.toml"),
];

/// Only generated choice siblings call this; authored base documents stay exact.
/// Loading publishes current defaults without writing the old file. The next
/// explicit save uses the canonical source through the ordinary write gate.
pub(super) fn current_source(source: &str) -> Option<&'static str> {
    let normalized = source.replace("\r\n", "\n");
    if DARK_SOURCES.contains(&normalized.as_str()) {
        return Some(quantick_appearance::DARK);
    }
    LIGHT_SOURCES
        .iter()
        .any(|known| normalized == *known)
        .then_some(quantick_appearance::LIGHT)
}

#[cfg(test)]
#[path = "legacy_tests.rs"]
mod tests;
