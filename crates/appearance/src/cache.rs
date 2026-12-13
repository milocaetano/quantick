//! Change-driven renderer resource ownership, independent of any toolkit.
use crate::{Appearance, ResolvedTheme, Typography};

#[derive(Clone)]
pub struct RenderCache<T> {
    revision: Option<u64>,
    typography: Option<Typography>,
    pub value: T,
}
impl<T> RenderCache<T> {
    pub fn new(value: T) -> Self {
        Self {
            revision: None,
            typography: None,
            value,
        }
    }
    /// None means reuse; Some reports whether text roles need installation.
    /// An early fallback read never prevents the first real synchronization.
    pub fn refresh(
        &mut self,
        state: &Appearance,
        build: impl FnOnce(&ResolvedTheme) -> T,
    ) -> Option<bool> {
        if self.revision == Some(state.revision()) {
            return None;
        }
        let typography_changed = self.typography.as_ref() != Some(&state.resolved().typography);
        self.value = build(state.resolved());
        self.revision = Some(state.revision());
        self.typography = Some(state.resolved().typography.clone());
        Some(typography_changed)
    }
}

#[cfg(test)]
#[path = "cache_tests.rs"]
mod cache_tests;
