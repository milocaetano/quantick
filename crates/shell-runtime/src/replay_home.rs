//! This run's replay folder: the environment's half of `quantick_replay::home`.

use std::path::PathBuf;

/// The replay folder for this run, as text for the browser's field.
///
/// `replay_dir` is `QUANTICK_REPLAY_DIR`, read by the launch root. It wins
/// *for this run only*. What the trader chose stays what they chose: a QA or
/// autostart run pointed at a scratch folder must not come back as a
/// permanent pick, which is the same line [`crate::paper_home`] draws around
/// its own per-run override. `QUANTICK_DATA_DIR` stands in for the shelf.
#[must_use]
pub fn resolve(replay_dir: Option<&str>, stored: Option<&str>) -> String {
    let shelf = crate::paper_home::data_root().or_else(|| {
        quantick_replay::home::tape_shelf(
            quantick_paper::home::DOCUMENTS_SHELF,
            quantick_platform::folders::documents_dir(),
            // The sync client states its own root; quantick does not go
            // looking for one by name, which would call any folder with
            // "OneDrive" in its path synced.
            crate::operator_home::operator_paths()
                .synced_root
                .as_ref()
                .map(PathBuf::from),
            quantick_platform::folders::home_dir(),
        )
    });
    quantick_replay::home::resolve_with(replay_dir, stored, shelf)
}
