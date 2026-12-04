//! Host paths for the headless appearance store.
use std::path::PathBuf;
pub fn path() -> PathBuf {
    crate::store_home::path(quantick_stores::appearance::THEME_FILE)
}
pub fn load() -> quantick_stores::appearance::AppearanceStore {
    quantick_stores::appearance::AppearanceStore::open(path())
}
