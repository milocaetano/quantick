//! Surfaces: the slot, overlay, seam line, status word and chip read from the tracked state.

use super::{
    BLIP_MS, ConnectionTracker, Dot, Link, NO_CONNECTION_VERB, NO_TRADES_VERB, OVERLAY_DELAY_MS,
    OverlayWords, StatusWord, Stream, attempt_dots, book_dot, spoken_ago, stream_dot,
};

impl ConnectionTracker {
    /// The job slot's words and whether a job (not a remark) wrote them. A
    /// running job outranks the remark.
    #[must_use]
    pub fn slot(&self, note: Option<&str>) -> Option<(String, bool)> {
        match self.state.current_job {
            // A measured percent moves on its own; words alone get the walk.
            Some(job) if job.fraction.is_some() => Some((job.text(), true)),
            Some(job) => {
                let since = self.observed_ms.unwrap_or(0);
                Some((format!("{}{}", job.text(), attempt_dots(since)), true))
            }
            None => note.map(|note| (note.to_owned(), false)),
        }
    }

    /// Whether the overlay stands over the empty panes this frame.
    #[must_use]
    pub fn overlay_up(&self, now_ms: i64) -> bool {
        let stood = self
            .empty_since
            .is_some_and(|since| now_ms.saturating_sub(since) >= OVERLAY_DELAY_MS);
        stood
            && match self.spoken_link(now_ms) {
                None => false,
                // "No trades" about a job still reading them in would be false:
                // the slot speaks until it is done.
                Some(Link::Live | Link::Quiet | Link::NoTransport) => !self.any_job,
                Some(Link::Attempting | Link::Offline) => true,
            }
    }

    /// Whether the overlay stands over any empty pane as of the last
    /// [`Self::observe`].
    #[must_use]
    pub fn overlay_shown(&self) -> bool {
        self.observed_ms.is_some_and(|now| self.overlay_up(now))
    }

    /// Whether the overlay takes the whole canvas as of the last
    /// [`Self::observe`]: it is up and not one pane holds a bar, so no pane's
    /// frame, header or band is drawn across the logo. Read at the observed
    /// instant, so the canvas and the overlay on the same frame never disagree.
    #[must_use]
    pub fn overlay_owns_canvas(&self) -> bool {
        !self.any_bars && self.overlay_shown()
    }

    /// Whether what the transport is doing may be spoken yet.
    fn attempt_shown(&self, now_ms: i64) -> bool {
        self.pressed || now_ms.saturating_sub(self.attempting_since) >= BLIP_MS
    }

    /// The link as every surface speaks it. A blip keeps the word it
    /// interrupted; a session opening has none.
    #[must_use]
    pub fn spoken_link(&self, now_ms: i64) -> Option<Link> {
        match self.state.link {
            Link::Attempting if !self.attempt_shown(now_ms) => {
                matches!(self.before_attempt, Link::Live | Link::Quiet)
                    .then_some(self.before_attempt)
            }
            link => Some(link),
        }
    }

    /// The link as the tape's seam reads it. A first attempt, however long,
    /// has no live print that stopped, so it reads live: nothing to mark.
    #[must_use]
    pub fn seam_link(&self, now_ms: i64) -> Option<Link> {
        let first = [self.state.link, self.before_attempt] == [Link::Attempting; 2];
        first
            .then_some(Link::Live)
            .or_else(|| self.spoken_link(now_ms))
    }

    /// The overlay's words, or `None` when it is not up. Formats only then.
    /// The attempt's dots step every [`ATTEMPT_DOT_MS`], so the caller repaints
    /// at least that often while an attempt is on screen.
    #[must_use]
    pub fn overlay(&self, feed: &str, now_ms: i64) -> Option<OverlayWords> {
        if !self.overlay_up(now_ms) {
            return None;
        }
        let state = self.state;
        Some(match self.spoken_link(now_ms)? {
            Link::Live => OverlayWords {
                verb: "No trades yet on",
                meta: format!("{feed} · connected"),
                reconnect: false,
            },
            Link::Quiet => OverlayWords {
                verb: NO_TRADES_VERB,
                meta: format!("{feed} connected · market may be closed"),
                reconnect: false,
            },
            Link::NoTransport => OverlayWords {
                verb: "No data for",
                meta: format!("{feed} · 0 trades"),
                reconnect: false,
            },
            Link::Attempting => OverlayWords {
                verb: if self.pressed || state.last_connected_at.is_some() {
                    "Reconnecting to"
                } else {
                    "Connecting to"
                },
                meta: format!(
                    "{feed} · attempting{}",
                    attempt_dots(now_ms.saturating_sub(self.attempting_since))
                ),
                reconnect: false,
            },
            Link::Offline => {
                let lead = match (&self.provider_says, state.last_connected_at) {
                    (Some(words), _) => words.clone(),
                    (None, Some(at)) => format!(
                        "{feed} · last connected {} ago",
                        spoken_ago(now_ms.saturating_sub(at))
                    ),
                    (None, None) => format!("{feed} · never connected"),
                };
                // The provider's report says what the hand must do; "retrying"
                // beside it would contradict a feed that has given up.
                let meta = if self.retrying && self.provider_says.is_none() {
                    format!("{lead} · retrying automatically")
                } else {
                    lead
                };
                OverlayWords {
                    verb: NO_CONNECTION_VERB,
                    meta,
                    reconnect: self.control_fits,
                }
            }
        })
    }

    /// The one muted line in the empty part of a tape with nothing coming: the
    /// overlay's headline and no more. `None` while the link says something is,
    /// or may be, coming. Reads the link as spoken, so a blip keeps these words.
    #[must_use]
    pub fn seam_line(&self, symbol: &str, now_ms: i64) -> Option<String> {
        let verb = match self.spoken_link(now_ms)? {
            Link::Quiet => NO_TRADES_VERB,
            Link::Offline => NO_CONNECTION_VERB,
            Link::Live | Link::Attempting | Link::NoTransport => return None,
        };
        Some(format!("{verb} {symbol}"))
    }

    /// The status bar's word, or `None` while a fresh session settles and there
    /// is nothing true to say yet.
    #[must_use]
    pub fn status_word(&self, now_ms: i64) -> Option<StatusWord> {
        let still = |word| StatusWord {
            word,
            pulses: false,
            age: None,
            reconnect: false,
        };
        let state = self.state;
        match self.spoken_link(now_ms)? {
            Link::Live if self.settling && state.last_connected_at.is_none() => None,
            Link::Live => Some(still("live")),
            Link::Quiet => Some(still("quiet")),
            Link::NoTransport if self.any_bars => Some(still("replay")),
            Link::NoTransport => Some(still("no data")),
            Link::Attempting => Some(StatusWord {
                pulses: true,
                ..still("reconnecting")
            }),
            Link::Offline => {
                let overlay = self.overlay_up(now_ms);
                Some(StatusWord {
                    age: (!overlay)
                        .then(|| {
                            state.last_data_at.map(|at| {
                                quantick_engine::civil::fmt_duration(now_ms.saturating_sub(at))
                            })
                        })
                        .flatten(),
                    reconnect: !overlay || !self.control_fits,
                    ..still("offline")
                })
            }
        }
    }

    /// The header chip's three dots, or `None` while every stream is well, for a
    /// source with no streams, or while a session settles.
    #[must_use]
    pub fn chip(&self) -> Option<[Dot; 3]> {
        let state = self.state;
        if state.link == Link::NoTransport || self.settling {
            return None;
        }
        if state.feed == Stream::Ok && state.trades == Stream::Ok && state.book.is_settled_ok() {
            return None;
        }
        Some([
            stream_dot(
                "feed",
                state.feed,
                ["feed connecting", "feed live", "feed idle"],
            ),
            book_dot(state.book),
            stream_dot(
                "trades",
                state.trades,
                ["trades connecting", "trades live", "trades idle"],
            ),
        ])
    }

    /// Whether the status word opens the recovery popup: there is something to
    /// read and press. A healthy feed and a source with no transport have not.
    #[must_use]
    pub fn has_recovery_door(&self) -> bool {
        matches!(self.state.link, Link::Offline | Link::Quiet)
    }

    /// Whether the link is latched offline: the stall the entry pause and the
    /// one-click Reconnect both read.
    #[must_use]
    pub fn is_offline(&self) -> bool {
        self.state.link == Link::Offline
    }
}
