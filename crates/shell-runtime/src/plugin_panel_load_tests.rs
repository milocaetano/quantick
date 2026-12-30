//! A screen loaded from its text, with no plugin folder on disk.

use super::*;

impl PluginPanel {
    /// Run `files` as the screen of `id`, and choose it.
    pub(crate) fn load(&mut self, id: &str, files: Vec<(String, String)>) {
        if !self.screens.iter().any(|s| s.id == id) {
            let (id, name) = (id.to_owned(), id.to_owned());
            self.screens.push(Screen {
                id,
                name,
                ..Screen::default()
            });
        }
        if self.chosen.as_deref() != Some(id) {
            (self.chosen, self.drawing) = (Some(id.to_owned()), Drawing::default());
        }
        self.refused = None;
        if let Some(screen) = self.screens.iter_mut().find(|s| s.id == id) {
            screen.load(files);
            screen.view = Value::Null;
        }
    }
}
