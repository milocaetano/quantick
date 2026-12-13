//! Feed recovery reports and popup transitions, independent of a renderer.
use crate::{
    FeedNotice,
    stall::{Recovery, Stall},
};

/// What the person watching asked of the popup this frame.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum NoticeAction {
    /// Nothing was clicked.
    #[default]
    None,
    /// Respawn the transport and keep the timeline.
    Reconnect,
    /// Throw the timeline away and rebuild it.
    Reload,
    /// Roll the tab off a contract the venue no longer lists, onto the one
    /// its feed config names next: the contract roll, drawings carried.
    Roll(String),
}

impl NoticeAction {
    /// The word on the control that asks for this.
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::Roll(target) => roll_label(target),
            Self::Reload => Recovery::Reload.label().to_owned(),
            Self::None | Self::Reconnect => Recovery::Reconnect.label().to_owned(),
        }
    }

    /// What it costs, on the control's own hover.
    #[must_use]
    pub fn cost(&self) -> &'static str {
        match self {
            Self::Roll(_) => ROLL_CAPTION,
            Self::Reload => Recovery::Reload.cost(),
            Self::None | Self::Reconnect => Recovery::Reconnect.cost(),
        }
    }
}

impl From<Recovery> for NoticeAction {
    fn from(recovery: Recovery) -> Self {
        match recovery {
            Recovery::Reconnect => Self::Reconnect,
            Recovery::Reload => Self::Reload,
        }
    }
}

/// How much of the interface a report is entitled to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// Something is under way and nothing is wrong yet: a first connection, a
    /// history block still arriving. The wait has surfaces of its own.
    Progress,
    /// The chart is not being fed, whatever the socket believes: a transport
    /// that never landed, one that dropped, one that stayed open while the thing
    /// behind it went quiet, or a reason the provider named itself.
    Offline,
}

/// What the interface has to tell the trader about one feed this frame —
/// however it was arrived at.
///
/// Both sources of words end up here: the feed's own [`FeedNotice`], and the
/// [`Stall`] this application infers when a notice stops being progress, so
/// there is one set of words and one pair of buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Report<'a> {
    /// One line: what is happening, or what was observed.
    pub headline: &'a str,
    /// The single next step, when there is one to give.
    pub next_step: Option<&'a str>,
    /// This needs a person, it is not just quiet.
    pub needs_user: bool,
    /// Whether this is worth a corner at all.
    pub severity: Severity,
    /// The control offered first. The other is always beside it.
    pub primary: Recovery,
    /// What a contract roll can do about a contract the venue no longer
    /// lists; `None` leaves the report exactly as it was without one. An
    /// offered roll comes before the pair, which stays whole.
    pub roll: Option<RollNote<'a>>,
}

/// The contract roll a report about an unlisted contract carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RollNote<'a> {
    /// The configured next contract: offered first, ahead of the pair.
    To(&'a str),
    /// Why the configured roll cannot run now, said under the next step.
    Refused(&'a str),
}

impl<'a> Report<'a> {
    /// Whether the corner should carry this report.
    #[must_use]
    pub fn is_offline(&self) -> bool {
        matches!(self.severity, Severity::Offline)
    }

    /// The same report, carrying `roll`.
    #[must_use]
    pub fn with_roll(self, roll: Option<RollNote<'a>>) -> Self {
        Self { roll, ..self }
    }

    /// The roll this report offers ahead of Reconnect and Reload, if any.
    #[must_use]
    pub fn roll_target(&self) -> Option<&'a str> {
        match self.roll {
            Some(RollNote::To(target)) => Some(target),
            _ => None,
        }
    }

    /// The next step as the popup words it: a refused roll's reason follows
    /// the provider's own step, which stays word for word.
    #[must_use]
    pub fn next_step_text(&self) -> Option<String> {
        let step = self.next_step?;
        Some(match self.roll {
            Some(RollNote::Refused(reason)) => format!("{step}\n{}", roll_refused_sentence(reason)),
            _ => step.to_owned(),
        })
    }
}

impl<'a> From<Result<&'a str, &'a str>> for RollNote<'a> {
    /// The roll on offer, or the reason it is refused.
    fn from(roll: Result<&'a str, &'a str>) -> Self {
        match roll {
            Ok(target) => Self::To(target),
            Err(reason) => Self::Refused(reason),
        }
    }
}

/// What [`Recovery::Reload`] costs, said on the popup rather than behind a
/// confirmation dialog.
///
/// A modal between a trader and a stalled chart is one more thing in the way at
/// the worst moment, and this act is recoverable in the sense that matters —
/// the position it closes is journaled, with its reason, by
/// `PaperTrading::on_timeline_reset`. What is not acceptable is the trader
/// learning about it afterwards, which is what happened while the only button
/// on offer said "Try again" and quietly reset the timeline.
pub const RELOAD_CAPTION: &str = "Reload rebuilds the chart from scratch: it closes any open paper position and \
     disarms every strategy.";

/// What a roll off an unlisted contract does, on the hover of the control
/// that runs it.
pub const ROLL_CAPTION: &str = "Roll starts the chart on the next contract: it keeps the workspace and \
     drawings, and disarms the tab's strategies.";

/// The roll's words, owned below the control plane so the scene names the
/// roll as the popup paints it.
pub use quantick_sources::recovery::{ROLL_REFUSED_PREFIX, roll_label, roll_refused_sentence};

/// Build the report for a feed, or `None` when there is nothing to say.
///
/// `stall` is this application's own judgement, already decided against the
/// clock by [`crate::stall::assess`]; it wins over a progress notice,
/// because a progress notice that has been escalated is exactly the one whose
/// words stopped being true.
#[must_use]
pub fn report<'a>(notice: &'a FeedNotice, stall: Option<&'a Stall>) -> Option<Report<'a>> {
    // The provider named a specific reason. Nothing inferred improves on it,
    // and `assess` already stands down in this case.
    if let FeedNotice::Attention {
        headline,
        next_step,
        ..
    } = notice
    {
        return Some(Report {
            headline,
            next_step: Some(next_step),
            needs_user: true,
            severity: Severity::Offline,
            primary: Recovery::Reconnect,
            roll: None,
        });
    }
    if let Some(stall) = stall {
        return Some(Report {
            headline: &stall.headline,
            next_step: Some(&stall.next_step),
            needs_user: stall.needs_attention,
            severity: Severity::Offline,
            primary: stall.primary,
            roll: None,
        });
    }
    match notice {
        FeedNotice::Connected | FeedNotice::Clear | FeedNotice::Attention { .. } => None,
        FeedNotice::Reconnecting { headline } | FeedNotice::Working { headline } => Some(Report {
            headline,
            next_step: None,
            needs_user: false,
            severity: Severity::Progress,
            primary: Recovery::Reconnect,
            roll: None,
        }),
    }
}

/// The recovery the popup fills and paints first: its report's, or
/// Reconnect while the door stays latched open over a report that is gone.
#[must_use]
pub fn popup_primary(notice: &FeedNotice, stall: Option<&Stall>) -> Recovery {
    report(notice, stall)
        .filter(Report::is_offline)
        .map_or(Recovery::Reconnect, |report| report.primary)
}

#[cfg(test)]
#[path = "notice_report_tests.rs"]
mod notice_report_tests;
