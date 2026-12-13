//! Armed strategy instances anchored to drawings.
//!
//! The kernel owns the judgement (trigger, region test, state machine);
//! this module owns the *attachment*: which drawing carries which armed
//! instance, how simulator events fan out to them, and when an instance
//! dies with its drawing. A drawing may carry several instances: each
//! steps independently, in creation order, and the drawing's one badge
//! speaks for the one with the most urgent news and counts the rest, so a
//! rectangle never hides a stack of bots behind a badge that names one.
//!
//! Generic over the anchor `K`: the window anchors to its drawing id, and
//! nothing here needs to know what a drawing is beyond telling two apart.

use quantick_engine::{Bar, BarProgress};
use quantick_trading::Command;

use crate::presets::StoredPreset;
use crate::sound::Cue;
use crate::{
    AlarmEvent, ArmedState, ArmedStrategy, DisarmReason, Execution, Placement, SignalAlarm,
};

/// What the last alarm judgement left standing over the drawing.
///
/// The chart shows this beside the badge, because a mid-bar alarm is a
/// claim about a bar that has not finished: the trader who heard it is owed
/// both the word "preview" while it stands and the correction when it turns
/// out not to have held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlarmMark {
    /// Nothing to say.
    #[default]
    Quiet,
    /// A provisional signal, announced from the bar still forming.
    Preview,
    /// The bar closed and the signal held.
    Confirmed,
    /// The bar closed and the previewed signal did **not** hold. Shown
    /// until the next judgement replaces it: a trader who left the desk on
    /// the sound comes back to the reason it meant nothing.
    Faded,
}

impl AlarmMark {
    /// The words the chart shows, or `None` when there is nothing to add.
    #[must_use]
    pub fn label(self) -> Option<&'static str> {
        match self {
            Self::Quiet => None,
            Self::Preview => Some("signal (preview)"),
            Self::Confirmed => Some("signal"),
            Self::Faded => Some("preview did not hold"),
        }
    }
}

/// One armed strategy riding one drawing.
pub struct AnchoredInstance<K> {
    /// The drawing this instance rides.
    pub drawing: K,
    /// The preset name the badge and tooltip show ("BF compra 1x1").
    pub preset: String,
    /// The stored form this instance was compiled from.
    ///
    /// Kept so a *copy* of the drawing can be armed through the same door
    /// the dialog uses — `StoredPreset::to_kernel` — rather than through a
    /// second construction path that would drift from it. The compiled
    /// halves (`params`, the trigger, the alarm) cannot be read back out of
    /// a running instance: `ArmedStrategy` hands out `&dyn Trigger`, which
    /// deliberately has no way to surrender its own parameters.
    pub spec: StoredPreset,
    pub armed: ArmedStrategy,
    /// The signal alarm, when the preset asked for one. `None` is the
    /// silent instance every preset written before the alarm existed
    /// compiles to.
    pub alarm: Option<SignalAlarm>,
    /// What this instance's alarm plays, and for how long.
    pub cue: Cue,
    /// What the last alarm judgement left on the chart.
    pub mark: AlarmMark,
}

impl<K> AnchoredInstance<K> {
    /// Whether this instance places orders at all.
    #[must_use]
    pub fn alarm_only(&self) -> bool {
        self.armed.params().execution == Execution::AlarmOnly
    }

    /// Whether this instance is still *listening*.
    ///
    /// The alarm deliberately outlives the states that only mean the
    /// instance cannot trade right now — a busy account, a pending entry, a
    /// spent one shot — because the setup still happened and the trader is
    /// acting on it elsewhere. It does **not** outlive a disarm. Every
    /// [`DisarmReason`] is either the trader saying "stop watching" or the
    /// series being rebuilt underneath the ruler, and a badge that reads
    /// `disarmed` over a chart that keeps beeping is the button lying.
    fn listening(&self) -> bool {
        !matches!(self.armed.state(), ArmedState::Disarmed { .. })
    }

    /// Whether this instance is armed or mid-operation — what the drawing's
    /// Disarm reaches. An ended instance is left alone: it keeps the reason
    /// it ended with, which a re-arm reads to know whether the series
    /// changed under the ruler.
    #[must_use]
    pub fn watching(&self) -> bool {
        matches!(
            self.armed.state(),
            ArmedState::Armed | ArmedState::Fired { .. } | ArmedState::InPosition
        )
    }

    /// Whether the drawing's Re-arm reaches this instance.
    #[must_use]
    pub fn rearmable(&self) -> bool {
        matches!(
            self.armed.state(),
            ArmedState::Done | ArmedState::Disarmed { .. }
        )
    }

    /// How loudly this instance claims the drawing's one badge: an open
    /// position, then an order in flight, then a signal, then a stop the
    /// trader did not ask for (a rejected entry, a dropped bracket — the
    /// reason is the lesson), then plain watching, then an ended instance
    /// still showing a mark.
    fn urgency(&self) -> u8 {
        let marked = self.mark != AlarmMark::Quiet;
        match self.armed.state() {
            ArmedState::InPosition => 6,
            ArmedState::Fired { .. } => 5,
            ArmedState::Armed if marked => 4,
            ArmedState::Disarmed { reason } if *reason != DisarmReason::User => 3,
            ArmedState::Armed => 2,
            ArmedState::Done | ArmedState::Disarmed { .. } => u8::from(marked),
        }
    }

    /// Judge the bar that just closed, and answer with the sound to play.
    ///
    /// The opportunity comes from the kernel's own reading of that bar
    /// ([`ArmedStrategy::last_close_opportunity`]) rather than from whether
    /// an order went out, which is the whole distinction the alarm exists
    /// to draw: the trader is told their setup happened, not that this
    /// simulator acted on it.
    pub fn alarm_on_closed_bar(&mut self, now_ms: u64) -> Option<Cue> {
        if !self.listening() {
            // Silence *and* forget: a preview raised before the disarm has
            // no close coming that could withdraw it, so leaving the mark
            // standing would strand "signal (preview)" on the badge for the
            // rest of the session.
            self.reset_alarm();
            return None;
        }
        let qualifies = self.armed.last_close_opportunity().is_some();
        let event = self.alarm.as_mut()?.on_closed(qualifies, now_ms);
        self.apply(event)
    }

    /// Judge the bar still forming, and answer with the sound to play.
    ///
    /// Cheap first: the alarm's own gate is asked before the ruler and the
    /// region are, because this runs once per print. Everything past
    /// `wants_forming_check` is skipped on the overwhelming majority of
    /// prints — the bar is not far enough along, or the repeat rule has
    /// this bar's sound already spent.
    pub fn alarm_on_forming_bar(
        &mut self,
        bar: &Bar,
        placement: &dyn Placement,
        region_active: bool,
        progress: Option<BarProgress>,
        now_ms: u64,
    ) -> Option<Cue> {
        if !self.listening() {
            return None;
        }
        if !self.alarm.as_ref()?.wants_forming_check(progress, now_ms) {
            return None;
        }
        let qualifies = self
            .armed
            .preview_opportunity(bar, placement, region_active)
            .is_some();
        let event = self
            .alarm
            .as_mut()
            .expect("the alarm answered its own gate a moment ago")
            .on_forming(qualifies, progress, now_ms);
        self.apply(event)
    }

    /// Record what the chart should show, and hand back the sound — if any.
    /// A silent event still moves the mark: withdrawing a preview that did
    /// not hold is exactly the case where nothing is heard and something
    /// must be seen.
    fn apply(&mut self, event: Option<AlarmEvent>) -> Option<Cue> {
        let event = event?;
        self.mark = match event {
            AlarmEvent::Preview => AlarmMark::Preview,
            AlarmEvent::Confirmed | AlarmEvent::ConfirmedQuietly => AlarmMark::Confirmed,
            AlarmEvent::Faded => AlarmMark::Faded,
        };
        event.sounds().then_some(self.cue)
    }

    /// The series this instance was judging no longer exists.
    pub fn reset_alarm(&mut self) {
        if let Some(alarm) = self.alarm.as_mut() {
            alarm.reset();
        }
        self.mark = AlarmMark::Quiet;
    }
}

/// The instances riding one drawing, as its one badge and its menu read
/// them.
pub struct Stack<'a, K> {
    /// The instance the badge speaks for (see [`StrategyAnchors::for_drawing`]).
    pub speaker: &'a AnchoredInstance<K>,
    /// How many instances ride the drawing.
    pub riders: usize,
    /// Whether any of them the drawing's Disarm would reach.
    pub disarmable: bool,
    /// Whether any of them the drawing's Re-arm would reach.
    pub rearmable: bool,
    /// Whether any of them has a retest limit resting.
    pub retest_resting: bool,
}

impl<K> Stack<'_, K> {
    /// The words the chart prints beside the drawing.
    #[must_use]
    pub fn badge(&self) -> String {
        badge_text(self.speaker, self.riders)
    }
}

/// The pane's armed instances. A plain `Vec`: evaluation order is creation
/// order, stable and deterministic.
pub struct StrategyAnchors<K> {
    /// The armed instances, in creation order.
    pub instances: Vec<AnchoredInstance<K>>,
    /// The desk number the next armed instance takes; never reused.
    next_desk_id: u64,
}

impl<K> Default for StrategyAnchors<K> {
    fn default() -> Self {
        Self {
            instances: Vec::new(),
            next_desk_id: 1,
        }
    }
}

impl<K: Copy + PartialEq> StrategyAnchors<K> {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.instances.is_empty()
    }

    /// The instance that speaks for `drawing` on its badge and its menu:
    /// the one with the most urgent news — an open position, an order in
    /// flight, a signal, plain watching, an ended one — the newest among
    /// equals, so a stacked bot's position or alarm is never hidden behind
    /// a quieter sibling's word.
    #[must_use]
    pub fn for_drawing(&self, drawing: K) -> Option<&AnchoredInstance<K>> {
        self.speaker(drawing).map(|index| &self.instances[index])
    }

    #[must_use]
    pub fn for_drawing_mut(&mut self, drawing: K) -> Option<&mut AnchoredInstance<K>> {
        self.speaker(drawing)
            .map(|index| &mut self.instances[index])
    }

    fn speaker(&self, drawing: K) -> Option<usize> {
        (self.instances.iter().enumerate())
            .filter(|(_, instance)| instance.drawing == drawing)
            .max_by_key(|(index, instance)| (instance.urgency(), *index))
            .map(|(index, _)| index)
    }

    /// The stack riding `drawing`, if any instance does.
    #[must_use]
    pub fn stack(&self, drawing: K) -> Option<Stack<'_, K>> {
        let speaker = self.for_drawing(drawing)?;
        let mut stack = Stack {
            speaker,
            riders: 0,
            disarmable: false,
            rearmable: false,
            retest_resting: false,
        };
        for instance in self.on_drawing(drawing) {
            stack.riders += 1;
            stack.disarmable |= instance.watching();
            stack.rearmable |= instance.rearmable();
            stack.retest_resting |= matches!(
                instance.armed.state(),
                ArmedState::Fired { retest: true, .. }
            );
        }
        Some(stack)
    }

    /// Every instance riding `drawing`, in creation order.
    pub fn on_drawing(&self, drawing: K) -> impl Iterator<Item = &AnchoredInstance<K>> {
        (self.instances.iter()).filter(move |instance| instance.drawing == drawing)
    }

    /// Every instance riding `drawing`, in creation order, mutably.
    pub fn on_drawing_mut(&mut self, drawing: K) -> impl Iterator<Item = &mut AnchoredInstance<K>> {
        (self.instances.iter_mut()).filter(move |instance| instance.drawing == drawing)
    }

    /// One stack per drawing, ordered by each drawing's first instance —
    /// what the chart paints one badge for.
    #[must_use]
    pub fn stacks(&self) -> Vec<Stack<'_, K>> {
        let mut drawings: Vec<K> = Vec::new();
        for instance in &self.instances {
            if !drawings.contains(&instance.drawing) {
                drawings.push(instance.drawing);
            }
        }
        (drawings.into_iter())
            .filter_map(|drawing| self.stack(drawing))
            .collect()
    }

    /// Attach `instance` beside any already riding its drawing. Nothing is
    /// replaced, so nothing is owed: each instance steps on its own and
    /// leaves only with its drawing or when the trader removes it.
    /// Each takes the next desk number ([`ArmedStrategy::desk_id`]).
    pub fn arm(&mut self, mut instance: AnchoredInstance<K>) {
        instance.armed.set_desk_id(self.next_desk_id);
        self.next_desk_id += 1;
        self.instances.push(instance);
    }

    /// Remove every instance riding `drawing`, whatever its state. The
    /// caller deleted the drawing or dismissed its strategies: a live
    /// operation's position and bracket stay in the simulator, now the
    /// human's to manage — the honest reading of "I deleted the bot". A
    /// *pending* entry is different — nothing filled, nobody owns it — so
    /// the returned commands sweep each one, in creation order; apply them
    /// to the simulator.
    #[must_use = "apply the returned cleanup commands to the simulator"]
    pub fn remove_for_drawing(&mut self, drawing: K) -> Vec<Command> {
        let mut cleanup = Vec::new();
        self.instances.retain(|instance| {
            if instance.drawing != drawing {
                return true;
            }
            cleanup.extend(instance.armed.pending_entry_cancel());
            false
        });
        cleanup
    }

    /// Disarm every instance with one shared reason — the timeline reset /
    /// spec change / market switch sweeps. The returned commands sweep any
    /// pending entries (the kernel returns none under a timeline reset,
    /// where the simulator's own reset already cancels them by name).
    #[must_use = "apply the returned cleanup commands to the simulator"]
    pub fn disarm_all(&mut self, reason: DisarmReason) -> Vec<Command> {
        let mut cleanup = Vec::new();
        for instance in &mut self.instances {
            cleanup.extend(instance.armed.disarm(reason));
            // A disarm that rebuilt the series takes the alarm's cooldown
            // and its outstanding preview with it: both were counted
            // against a tape that no longer exists.
            if reason.resets_series() {
                instance.reset_alarm();
            }
        }
        cleanup
    }

    /// Drop instances whose drawing no longer exists (deleted from any
    /// surface). Run once per evaluation sweep, never per frame. Sweeps
    /// pending entries like [`Self::remove_for_drawing`].
    #[must_use = "apply the returned cleanup commands to the simulator"]
    pub fn drop_orphans(&mut self, exists: impl Fn(K) -> bool) -> Vec<Command> {
        let mut cleanup = Vec::new();
        self.instances.retain(|instance| {
            if exists(instance.drawing) {
                return true;
            }
            cleanup.extend(instance.armed.pending_entry_cancel());
            false
        });
        cleanup
    }

    /// How many instances are actively watching (armed or mid-operation) —
    /// what decides whether the paper host buffers print events.
    #[must_use]
    pub fn watching(&self) -> usize {
        self.instances
            .iter()
            .filter(|instance| instance.watching())
            .count()
    }
}

/// Badge text for the instance speaking for a drawing `riders` instances
/// ride — the on-chart label next to the drawing. More than one rider
/// puts the count on the bolt, so a second bot is never hidden behind
/// the first one's name. Colors are the paint site's business; words are
/// decided here so every surface says the same thing.
#[must_use]
pub fn badge_text<K>(instance: &AnchoredInstance<K>, riders: usize) -> String {
    // An alarm-only instance says so, because an idle `Armed` badge reads as
    // an ordinary bot the trader is still waiting on an order from. It is a
    // clause *beside* the state, never instead of it: such an instance is
    // not pinned to `Armed` — a hand on the Disarm entry, a timeline reset,
    // a bar-spec change or a market switch all move it — and the badge is
    // the one surface that would tell the trader their watcher is dead.
    let mode = if instance.alarm_only() {
        "alarm only"
    } else {
        ""
    };
    let state = match instance.armed.state() {
        ArmedState::Armed => "",
        ArmedState::Fired { retest: false, .. } => "fired",
        ArmedState::Fired { retest: true, .. } => "retest resting",
        ArmedState::InPosition => "in position",
        ArmedState::Done => "done",
        ArmedState::Disarmed { reason } => reason.label(),
    };
    // The alarm's own word comes last, where the eye lands after the name:
    // it is the most recent thing that happened, and the one a trader who
    // heard a sound is looking for.
    // The refusal is deliberately *not* joined here. Only the pane knows
    // whether the region itself is what is refusing, and its word replaces
    // the kernel's rather than sitting beside it — the pane's own badge
    // text, which is what the chart paints.
    let parts = [mode, state, instance.mark.label().unwrap_or_default()];
    let mut badge = if riders > 1 {
        format!("⚡×{riders} {}", instance.preset)
    } else {
        format!("⚡ {}", instance.preset)
    };
    for part in parts.into_iter().filter(|part| !part.is_empty()) {
        badge.push_str(" · ");
        badge.push_str(part);
    }
    badge
}

#[cfg(test)]
#[path = "anchors_tests.rs"]
mod anchors_tests;
