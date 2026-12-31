//! A screen loaded from its text, with no plugin folder on disk.

use super::*;

impl PluginPanel {
    /// Run `files` as the one screen, that of `id`.
    pub(crate) fn load(&mut self, id: &str, files: Vec<(String, String)>) {
        self.screens.retain(|s| s.id == id);
        if self.screens.is_empty() {
            let id = id.to_owned();
            self.screens.push(Screen {
                id,
                ..Screen::default()
            });
        }
        if self.chosen.as_deref() != Some(id) {
            (self.chosen, self.drawing) = (Some(id.to_owned()), Drawing::default());
        }
        self.refused = None;
        self.folders = vec![model::Button {
            id: id.to_owned(),
            name: id.to_owned(),
            glyph: String::new(),
            more: Vec::new(),
        }];
        if let Some(screen) = self.screens.iter_mut().find(|s| s.id == id) {
            screen.load(files);
            screen.view = Value::Null;
        }
    }
}
