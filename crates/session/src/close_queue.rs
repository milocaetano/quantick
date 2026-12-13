//! The close that asks first: one question per tab holding unsaved workspace
//! edits, in strip order, before a tab leaves the strip or the app exits.
//!
//! The queue holds the request and its place in it, nothing else. Whether a
//! tab holds edits is the caller's question (the same one `tab.close` asks,
//! in `quantick_control_handlers::workspace_book`), and so is carrying out
//! each settled tab. Autosave on, or no tab holding edits, asks nothing: every
//! tab settles at once and the close goes ahead.
//!
//! A tab close settles each tab as it is answered: it leaves the strip, so
//! nothing it let go stays on screen. An exit closes no tab, so its answers
//! wait until the last one is in: a Cancel then leaves every tab, on screen
//! and in the stores, as it stood. The answered exit settles the saves (and
//! the pending autosave writes) first and the discards last, so a save that
//! fails ends the exit before anything is let go.

use std::collections::VecDeque;

/// What a close covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseScope {
    /// Tabs leaving the strip: each closes as soon as it is settled.
    Tabs,
    /// The app exiting: each tab is saved or let go where it stands, and the
    /// window closes once every tab is settled.
    App,
}

/// The trader's answer to one question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAnswer {
    /// Write the tab's edits into its workspace, then close it.
    Save,
    /// Close it and let its edits go.
    CloseWithoutSaving,
    /// Close nothing more: the whole request ends here.
    Cancel,
}

impl CloseAnswer {
    /// The prompt's buttons, left to right; Esc is the first, Enter the last.
    pub const BUTTONS: [Self; 3] = [Self::Cancel, Self::CloseWithoutSaving, Self::Save];
}

/// What closing one tab would lose, as its question names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloseQuestion {
    pub tab: u64,
    pub symbol: String,
    pub workspace: String,
    /// What changed since the workspace was saved.
    pub changes: Vec<String>,
    /// The clean tabs on the same workspace a save would also change.
    pub followers: Vec<String>,
}

/// What the caller does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseStep {
    /// Settle this tab: `Some(true)` saves first, `Some(false)` lets its
    /// edits go, `None` means it holds none (an autosave write may be due).
    Settle {
        tab: u64,
        save: Option<bool>,
        scope: CloseScope,
    },
    /// A question is up: wait for [`CloseQueue::answer`].
    Ask,
    /// Every tab settled: the scope's close goes ahead.
    Done(CloseScope),
    /// No close in flight.
    Idle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Request {
    scope: CloseScope,
    tabs: VecDeque<u64>,
    asking: Option<CloseQuestion>,
    answered: Option<(u64, bool)>,
    /// An exit's settled tabs, held until every tab is answered.
    decided: Vec<(u64, Option<bool>)>,
    /// The exit's answers, carried out in order once the last is in.
    settling: Option<VecDeque<(u64, Option<bool>)>>,
}

/// The close in flight, across frames.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CloseQueue {
    request: Option<Request>,
    exit: bool,
}

impl CloseQueue {
    /// Start closing `tabs`, in order. A close already in flight keeps its
    /// place and this one is dropped: answers whether it started.
    pub fn request(&mut self, scope: CloseScope, tabs: impl IntoIterator<Item = u64>) -> bool {
        if self.request.is_some() {
            return false;
        }
        self.request = Some(Request {
            scope,
            tabs: tabs.into_iter().collect(),
            asking: None,
            answered: None,
            decided: Vec::new(),
            settling: None,
        });
        true
    }

    /// What the close in flight covers.
    #[must_use]
    pub fn scope(&self) -> Option<CloseScope> {
        self.request.as_ref().map(|request| request.scope)
    }

    /// The question waiting for an answer.
    #[must_use]
    pub fn question(&self) -> Option<&CloseQuestion> {
        self.request.as_ref()?.asking.as_ref()
    }

    /// Answer the question up; Cancel ends the request with nothing more
    /// closed. Without a question this does nothing.
    pub fn answer(&mut self, answer: CloseAnswer) {
        let Some(request) = self.request.as_mut() else {
            return;
        };
        let Some(asked) = request.asking.take() else {
            return;
        };
        match answer {
            CloseAnswer::Cancel => self.request = None,
            CloseAnswer::Save => request.answered = Some((asked.tab, true)),
            CloseAnswer::CloseWithoutSaving => request.answered = Some((asked.tab, false)),
        }
    }

    /// The next step: the answered tab first, then each tab in order, asking
    /// `pending` whether it holds edits when its turn comes. An exit asks
    /// every tab before it settles any (the module says why).
    pub fn next(&mut self, mut pending: impl FnMut(u64) -> Option<CloseQuestion>) -> CloseStep {
        let Some(request) = self.request.as_mut() else {
            return CloseStep::Idle;
        };
        let scope = request.scope;
        if request.asking.is_some() {
            return CloseStep::Ask;
        }
        if let Some(settling) = request.settling.as_mut() {
            return match settling.pop_front() {
                Some((tab, save)) => CloseStep::Settle { tab, save, scope },
                None => self.finish(scope),
            };
        }
        let answered = request.answered.take().map(|(tab, save)| (tab, Some(save)));
        if let Some((tab, save)) = answered {
            if scope == CloseScope::Tabs {
                return CloseStep::Settle { tab, save, scope };
            }
            request.decided.push((tab, save));
        }
        while let Some(tab) = request.tabs.pop_front() {
            if let Some(question) = pending(tab) {
                request.asking = Some(question);
                return CloseStep::Ask;
            }
            if scope == CloseScope::Tabs {
                return CloseStep::Settle {
                    tab,
                    save: None,
                    scope,
                };
            }
            request.decided.push((tab, None));
        }
        if scope == CloseScope::Tabs {
            return self.finish(scope);
        }
        // Saves and pending writes first, discards last: stable within each.
        let mut decided = std::mem::take(&mut request.decided);
        decided.sort_by_key(|(_, save)| *save == Some(false));
        request.settling = Some(decided.into());
        self.next(pending)
    }

    fn finish(&mut self, scope: CloseScope) -> CloseStep {
        self.request = None;
        self.exit |= scope == CloseScope::App;
        CloseStep::Done(scope)
    }

    /// End the request where it stands: a step failed.
    pub fn abort(&mut self) {
        self.request = None;
    }

    /// Whether an exit settled every tab since the last call: the window
    /// closes on `true`.
    pub fn take_exit(&mut self) -> bool {
        std::mem::take(&mut self.exit)
    }
}

#[cfg(test)]
#[path = "close_queue_tests.rs"]
mod close_queue_tests;
