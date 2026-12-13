//! Persisted workspace identities; labels and tab-local copies are not owners.
use super::WorkspaceBook;
use crate::{layout_document::LayoutId, market_settings::DrawingScope};
use std::collections::BTreeSet;

impl WorkspaceBook {
    pub(super) fn settle_workspace_ids(&mut self) {
        self.next_workspace_id = self.next_workspace_id.max(
            self.workspace_ids
                .values()
                .copied()
                .max()
                .unwrap_or(0)
                .saturating_add(1),
        );
        self.workspace_ids
            .retain(|name, _| self.recipes.contains_key(name));
        let mut seen = BTreeSet::new();
        let names: Vec<String> = self.names().into_iter().map(str::to_owned).collect();
        for name in names {
            let valid = self
                .workspace_ids
                .get(&name)
                .is_some_and(|id| *id != 0 && seen.insert(*id));
            if !valid {
                let id = self.next_workspace_id.max(1);
                self.next_workspace_id = id.saturating_add(1);
                self.workspace_ids.insert(name, id);
                seen.insert(id);
            }
        }
    }

    #[must_use]
    pub fn workspace_id(&self, name: &str) -> Option<u64> {
        self.workspace_ids.get(self.resolve(name)?).copied()
    }

    /// Allocator reservation that must reach disk before new drawing owners.
    #[must_use]
    pub fn workspace_id_highwater(&self) -> u64 {
        self.next_workspace_id
    }

    #[must_use]
    pub fn drawing_scope(&self, tab: u64, layout: LayoutId) -> Option<DrawingScope> {
        let name = &self.tabs.get(&tab)?.workspace;
        Some(DrawingScope {
            workspace: self.workspace_id(name)?,
            layout,
        })
    }
}

#[cfg(test)]
#[path = "workspace_identity_tests.rs"]
mod workspace_identity_tests;
