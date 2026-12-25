//! The delete questions one window asks inline: which delete waits, when it
//! stops waiting, and whose Esc it is. The view paints the row and tells the
//! pass it paints on and the keys and buttons it saw.
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default)]
pub struct Questions {
    /// Each asking site's name and the pass that last showed it.
    asked: BTreeMap<u64, (String, u64)>,
    /// The pass a row last stood unanswered on.
    standing: Option<u64>,
}

impl Questions {
    /// The delete at `site` was pressed for `name`: it asks first.
    pub fn ask(&mut self, site: u64, name: &str, pass: u64) {
        self.asked.insert(site, (name.to_owned(), pass));
    }

    /// Whether `site` shows its question about `name` on `pass`. Another name,
    /// or a pass that did not show it (its window closed, its row or tab left),
    /// drops it, so it never comes back to one unread.
    pub fn asked(&mut self, site: u64, name: &str, pass: u64) -> bool {
        let stands = self
            .asked
            .get(&site)
            .is_some_and(|(asked, shown)| asked == name && shown + 1 >= pass);
        match self.asked.get_mut(&site) {
            Some((_, shown)) if stands => *shown = pass,
            _ => _ = self.asked.remove(&site),
        }
        stands
    }

    /// The question at `site` was answered.
    pub fn answered(&mut self, site: u64) {
        self.asked.remove(&site);
    }

    /// One confirm row painted on `pass`. Enter or Esc (`dismissed`) and Keep
    /// keep; only `delete`, its own button, deletes. `None` while it stands.
    pub fn row(&mut self, pass: u64, dismissed: bool, keep: bool, delete: bool) -> Option<bool> {
        let answer = if keep || dismissed {
            Some(false)
        } else {
            delete.then_some(true)
        };
        self.standing = answer.is_none().then_some(pass);
        answer
    }

    /// Whether a row stands on `pass`: Esc is then its own, to keep, and a
    /// handler that reads it earlier in the frame leaves it alone.
    #[must_use]
    pub fn pending(&self, pass: u64) -> bool {
        self.standing.is_some_and(|shown| shown + 1 >= pass)
    }
}

#[cfg(test)]
#[path = "confirm/tests.rs"]
mod tests;
