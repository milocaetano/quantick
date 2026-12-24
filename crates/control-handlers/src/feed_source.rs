//! The feed family: the `feed.status` scope's shapes, the readbacks it
//! answers, and the source switch. `feed.source.set`, `tab.market.set` and
//! the palette's switch mode all go through [`set_source`]: one switch path.
//!
//! A changed source throws the tab's timeline away, closes its paper position
//! and disarms its strategies, so the switch is journaled with who made it and
//! the pair it left: an assistant's switch never reads as the trader's own.

use crate::call::{Call, CallCx, CallSpec, answer, dock_call};
use crate::market_tab::MarketTab as _;
use quantick_control::id::{ModuleId, SnapshotScopeId};
use quantick_control::registry::ModuleDescriptor;
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::{Spec, TAB_MODULE_ID};
use quantick_control_host::projection::{
    CaptureContext, ProjectionRegistry, ProjectionRegistryError,
};
use quantick_operability::{Mapping, Source, UiBehaviour};
use std::collections::BTreeMap;

use quantick_control::registry::IdempotencyPolicy::Optional;
use quantick_control::{error::ControlError, registry::RegistryError, wire::WireU64};
use quantick_control_host::journal::NewEvent;
use quantick_replay::format::FileHeader;
use quantick_stores::config::{AppConfig, Mt5SideSource, ProviderKind};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    JournalAccess,
    market_tab::{
        FeedSelection, MarketTabHost, SourceOutcome, SourceRefusal, feed_offers, market,
        switch_market,
    },
    tabs::{tab_closed, tab_index},
};
use quantick_control_wire::command::CommandId;
use quantick_control_wire::readback::{EVERY_OPTIONAL_TEST, Readback, snapshot};
use quantick_control_wire::recovery::{
    FEED_SCOPE_ID, REBUILD, REBUILD_PERMISSIONS, REBUILD_STALE, RECOVERY_MODULE_ID,
};

pub const SCHEMA_VERSION: u32 = 1;

pub const FEED_SOURCE_CAPABILITY_ID: &str = "feed.source.set";

/// The journal event a changed source writes: who switched the tab, and the
/// pair it left for the pair it chose. Its payload is the call's result under
/// `feed_source`.
pub const FEED_SOURCE_EVENT_KIND: &str = "feed.source.changed";

pub const TAB_MARKET_SET_CAPABILITY_ID: &str = "tab.market.set";
/// The switch the palette runs as the trader's hand, named with its input.
/// `feed.source.set` has none: no control of the window invokes it.
pub const TAB_MARKET_SET_COMMAND: CommandId<TabMarketSetInput> =
    CommandId::new(TAB_MARKET_SET_CAPABILITY_ID);

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FeedSnapshot {
    pub tabs: Vec<FeedTabSnapshot>,
    /// Configured source pairs available to feed.source.set and the selectors.
    #[serde(default)]
    pub sources: Vec<FeedSourceChoice>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FeedTabSnapshot {
    pub tab_id: WireU64,
    pub requested_feed_id: String,
    pub requested_symbol: String,
    pub active_feed_id: String,
    pub active_symbol: String,
    pub feed_display_name: String,
    pub source_mode: String,
    pub connection_state: String,
    pub notice: FeedNoticeSnapshot,
    pub capabilities: FeedCapabilitiesSnapshot,
    pub provenance: MarketDataProvenance,
    pub history_trade_count: WireU64,
    /// Whether a run of *load older* requests is in flight right now.
    ///
    /// `#[serde(default)]` keeps it out of the schema's `required` list, which
    /// is what makes adding it here a *compatible* change to a v1 payload: the
    /// control-plane contract counts a new
    /// required field as breaking, and a v1 payload recorded by an earlier
    /// build must keep deserializing. Absent reads as "no run", which is what
    /// a build with no reach campaigns was in fact reporting.
    #[serde(default)]
    pub history_reach_running: bool,
    /// How many feed sessions this tab has taken over since it opened. It
    /// advances by one on every respawn — a reconnect, a reload, a market
    /// switch, a replay opened or closed — and never otherwise.
    ///
    /// The readback for `feed.reconnect` and `feed.reload`: `connection_state`
    /// says whether the feed is healthy, not whether a call respawned it,
    /// and a reload normally lands on a connected feed. A client that lost
    /// the answer compares this with its reading from before the call.
    /// `#[serde(default)]` for the same reason as `history_reach_running`:
    /// an optional field is an additive change to the v1 payload.
    #[serde(default = "no_feed_generation")]
    pub feed_generation: WireU64,
    /// Slices of the opening session still to arrive, while a source is
    /// filling the chart in behind what it first painted.
    ///
    /// Absent when nothing is filling, which is the steady state — so an
    /// operator can tell "this chart is still arriving" from "this is all
    /// there is", which `history_trade_count` alone cannot say: it rises with
    /// no denominator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opening_slices_remaining: Option<WireU64>,
    /// What the last *load older* press had to say, while it is still on
    /// screen — the exact sentence the trader reads in the loading lane.
    ///
    /// `null` is the ordinary state: no press yet, a press that landed what it
    /// promised, or one whose remark has had its time. Here because the
    /// outcome of a reach is the whole point of making one, and an operator
    /// driving the button through `QUANTICK_LOAD_OLDER` or `quantick_invoke`
    /// must be able to learn it from the same words rather than by diffing
    /// bar counts.
    pub history_reach_note: Option<String>,
    /// This tab's history run: idle, queued behind the opening fill, loading
    /// toward its target with how far back it has got, or paused while the
    /// tab is off screen. Optional so a v1 payload recorded before it keeps
    /// parsing; the application always reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_load: Option<quantick_control_wire::history::HistoryLoadSnapshot>,
    pub live_trade_count: WireU64,
    #[schemars(extend("x-unit" = "unix_milliseconds"))]
    pub latest_trade_unix_ms: Option<i64>,
    #[schemars(extend("x-unit" = "milliseconds"))]
    /// Signed local receipt stamp minus venue stamp; includes clock disagreement.
    pub latest_arrival_latency_ms: Option<i64>,
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub tape_age_ms: Option<i64>,
    /// The application's own judgement that this feed has stopped delivering,
    /// or absent while it is merely slow.
    ///
    /// Distinct from `notice`, which is what the *provider* said. A transport
    /// that reports itself connected while nothing comes down it produces no
    /// notice at all, and this is the only field that reports it — which is
    /// exactly the case a client watching for a frozen terminal has to see.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stall: Option<FeedStallSnapshot>,
    /// Market-time bounds of source loss or a reconnect interruption.
    /// Equal bounds can bracket known missing messages. Bounded, oldest first.
    ///
    /// Omitted when there are none, so a reader written against the scope
    /// before this field existed keeps parsing every payload from a tab that
    /// never reconnected — which is nearly all of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tape_gaps: Vec<FeedGapSnapshot>,
    /// The feed's refill of the hole its last reconnect left, while one runs
    /// and after it ends. Absent on a tab whose feed never refilled one,
    /// which is every feed but MetaTrader and every tab that never
    /// reconnected; optional, so additive to v1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tape_backfill: Option<FeedBackfillSnapshot>,
    /// The deal recorder, where the feed carries a deal counter; absent on
    /// a feed without one. The same view the REC control draws.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deal_recording: Option<quantick_control_wire::deal_recording::DealRecordingSnapshot>,
    /// What every surface on screen says about this feed, from the one state
    /// they all read. Optional, so additive to v1; the application always
    /// reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<ConnectionSnapshot>,
}

/// The tab's `ConnectionState`. Carries words of its own, never the venue's:
/// like [`FeedNoticeSnapshot`] it publishes no provider text.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ConnectionSnapshot {
    /// `live`, `attempting`, `offline`, `quiet` or `no_transport`. `offline`
    /// latches until data arrives, `feed.reconnect` is called or the transport
    /// has stayed up for ten seconds.
    pub link: String,
    /// `connecting`, `live` or `idle`.
    pub feed: String,
    /// `connecting`, `synced`, `idle`, `off` or `lost`.
    pub book: String,
    /// `connecting`, `live` or `idle`.
    pub trades: String,
    /// When the transport was last seen connected.
    #[schemars(extend("x-unit" = "unix_milliseconds"))]
    pub last_connected_unix_ms: Option<i64>,
    /// The job the header's slot is naming, in the words it uses.
    pub current_job: Option<String>,
    /// The word the status bar shows, absent while a new session settles.
    pub status_word: Option<String>,
    /// The overlay stands over the panes with no bars.
    pub overlay_up: bool,
    /// A `feed.reconnect` press is on offer on screen: the overlay's or the
    /// status bar's.
    pub reconnect_offered: bool,
}

/// A feed the chart has decided is stalled.
///
/// Carries no free text, for the same reason [`FeedNoticeSnapshot`] carries
/// none: the words name the venue and the terminal behind it, and the observe
/// tier does not publish them. What it does carry is the part a client can act
/// on — which of the two recovery capabilities the application is offering
/// first, and how long the feed has been like this.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FeedStallSnapshot {
    /// `reconnect` or `reload` — the capability that addresses this stall.
    /// The other one is always available too.
    pub primary_recovery: String,
    /// Whether this is unambiguously wrong (a transport that never landed or
    /// dropped) or merely observed silence, which is also what a closed market
    /// looks like. The interface colours the two differently and so should a
    /// client deciding whether to say anything to the trader.
    pub needs_attention: bool,
    /// Why the words are not in this payload.
    pub text_availability: String,
}

/// A hole in the tape, in market time.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FeedGapSnapshot {
    /// The last print before the silence.
    #[schemars(extend("x-unit" = "unix_milliseconds"))]
    pub from_unix_ms: i64,
    /// The first print after it.
    #[schemars(extend("x-unit" = "unix_milliseconds"))]
    pub to_unix_ms: i64,
    /// How long nothing was heard.
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub duration_ms: i64,
}

/// A feed's refill of a reconnect hole: what it asked for and how it ended.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FeedBackfillSnapshot {
    /// `filling`, `filled` or `partial`.
    pub state: String,
    /// The last print the chart held before the source went away.
    #[schemars(extend("x-unit" = "unix_milliseconds"))]
    pub requested_from_unix_ms: i64,
    /// The oldest print the new session opened with.
    #[schemars(extend("x-unit" = "unix_milliseconds"))]
    pub requested_to_unix_ms: i64,
    /// Prints received toward the refill, before the seams were deduplicated.
    pub trades_received: WireU64,
    /// The part no print covers, on a `partial` refill; it is also one of
    /// `tape_gaps`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remaining_gap: Option<FeedGapSnapshot>,
    /// Why a `partial` refill stopped: `session_lost`, `no_paging`, `reach`,
    /// `source_exhausted`, `nothing_found` or `held_too_long`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_reason: Option<String>,
}

impl FeedStallSnapshot {
    /// The stall the chart decided on: the recovery it offers first, and
    /// whether it needs attention; its words stay out.
    #[must_use]
    pub fn new(primary: quantick_sources::recovery::Recovery, needs_attention: bool) -> Self {
        Self {
            primary_recovery: primary.wire_name().to_owned(),
            needs_attention,
            text_availability: "redacted_pending_attention_scope".to_owned(),
        }
    }
}

impl From<&quantick_sources::feed_event::FeedGap> for FeedGapSnapshot {
    fn from(gap: &quantick_sources::feed_event::FeedGap) -> Self {
        Self {
            from_unix_ms: gap.from_ms,
            to_unix_ms: gap.to_ms,
            duration_ms: gap.duration_ms(),
        }
    }
}

impl From<quantick_stores::config::TapeBackfill> for FeedBackfillSnapshot {
    fn from(fill: quantick_stores::config::TapeBackfill) -> Self {
        let (remaining_gap, stop_reason) = match fill.state {
            quantick_stores::config::BackfillState::Partial {
                unfilled_to_ms,
                stop,
            } => (
                Some(FeedGapSnapshot {
                    from_unix_ms: fill.from_ms,
                    to_unix_ms: unfilled_to_ms,
                    duration_ms: unfilled_to_ms - fill.from_ms,
                }),
                Some(stop.wire_name().to_owned()),
            ),
            _ => (None, None),
        };
        Self {
            state: fill.state.wire_name().to_owned(),
            requested_from_unix_ms: fill.from_ms,
            requested_to_unix_ms: fill.to_ms,
            trades_received: WireU64::new(fill.received),
            remaining_gap,
            stop_reason,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FeedCapabilitiesSnapshot {
    pub book_capture: bool,
    pub history_paging: bool,
    /// Why `history_paging` is off when the feed knows: `venue_retention`
    /// means the venue keeps nothing older. Absent while paging is on, and
    /// on a provider that never pages; optional, so additive to v1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_boundary: Option<HistoryBoundarySnapshot>,
    pub traded_volume: bool,
    /// Defaults off for snapshots produced before deal counters existed.
    #[serde(default)]
    pub deal_counter: bool,
    pub venue_ohlcv_history: bool,
    pub venue_ohlcv_generation: WireU64,
}

impl From<quantick_stores::config::FeedCapabilities> for FeedCapabilitiesSnapshot {
    fn from(caps: quantick_stores::config::FeedCapabilities) -> Self {
        Self {
            book_capture: caps.book_capture,
            history_paging: caps.history_paging,
            history_boundary: caps.history_boundary.map(Into::into),
            traded_volume: caps.traded_volume,
            deal_counter: caps.deal_counter,
            venue_ohlcv_history: caps.ohlcv_history,
            venue_ohlcv_generation: WireU64::new(caps.ohlcv_generation),
        }
    }
}

/// Where a feed's pageable trade history ends.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HistoryBoundarySnapshot {
    /// The venue retains no executions older than the chart holds.
    VenueRetention,
}

impl From<quantick_stores::config::HistoryBoundary> for HistoryBoundarySnapshot {
    fn from(boundary: quantick_stores::config::HistoryBoundary) -> Self {
        match boundary {
            quantick_stores::config::HistoryBoundary::VenueRetention => Self::VenueRetention,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MarketDataProvenance {
    pub price: String,
    pub volume: String,
    pub aggressor_side: String,
    pub replay: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FeedNoticeSnapshot {
    pub kind: String,
    pub headline_present: bool,
    pub next_step_present: bool,
    pub text_availability: String,
    /// The contract the venue reported it does not list, from the feed's
    /// structured report — not from the redacted words. When it is the tab's
    /// `active_symbol`, `feed.contract.roll` from it is the popup's Roll
    /// button: same rule, same refusals, and the `from_symbol` it takes.
    /// Absent otherwise; an optional field is an additive change to the v1
    /// payload.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unlisted_symbol: Option<String>,
    /// The contract the notice's Roll moves the tab to: the popup's first
    /// control, and the one beside the status word and on an empty chart.
    /// Absent when no roll is on offer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roll_to: Option<String>,
    /// Why the configured roll off `unlisted_symbol` cannot run right now, as
    /// the popup and the status word's hover say it. A restored tab rolls by
    /// itself once the reason clears.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roll_refused: Option<String>,
    /// The contract the tab rolled off because the venue no longer lists it,
    /// onto `active_symbol`: the note the status bar shows beside the status
    /// word. Not a notice: it stands beside whatever `kind` says, through the
    /// new feed's progress, connect and any trouble, until the tab's next
    /// switch, reconnect or reload. Absent otherwise; additive to v1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rolled_from: Option<String>,
}

impl FeedNoticeSnapshot {
    /// The same view, naming the contract the venue does not list and the
    /// roll off it: the target on offer, or why it is refused.
    #[must_use]
    pub fn with_unlisted(self, symbol: Option<&str>, roll: Option<Result<&str, &str>>) -> Self {
        Self {
            unlisted_symbol: symbol.map(str::to_owned),
            roll_to: roll.and_then(Result::ok).map(str::to_owned),
            roll_refused: roll.and_then(Result::err).map(str::to_owned),
            ..self
        }
    }

    /// The same view, naming the contract the tab rolled off, if it did.
    #[must_use]
    pub fn with_rolled_from(self, from: Option<&str>) -> Self {
        Self {
            rolled_from: from.map(str::to_owned),
            ..self
        }
    }

    /// The redacted view of a notice, from its kind and which of its two
    /// texts it carries: the words name the venue and the terminal behind
    /// it, and the observe tier does not publish them.
    #[must_use]
    pub fn from_summary((kind, headline_present, next_step_present): (&str, bool, bool)) -> Self {
        Self {
            kind: kind.to_owned(),
            headline_present,
            next_step_present,
            text_availability: if headline_present {
                "redacted_pending_attention_scope"
            } else {
                "not_applicable"
            }
            .to_owned(),
            unlisted_symbol: None,
            roll_to: None,
            roll_refused: None,
            rolled_from: None,
        }
    }
}

/// What a v1 payload recorded before `feed_generation` existed reads as: no
/// session counted, which is what a build without the field was reporting.
pub fn no_feed_generation() -> WireU64 {
    WireU64::new(0)
}

/// The feed generation moves on every respawn.
pub const FEED_GENERATION_TEST: &str = "the_feed_generation_advances_by_one_on_every_attach";
/// How a client reconciles an interrupted call that respawns a feed or arms its recorder.
///
/// `retry_matrix` joins every family's rows into one table; a row belongs
/// here, beside the capability it reconciles.
pub const READBACKS: &[Readback] = &[
    snapshot(
        quantick_control_wire::contract_roll::CONTRACT_ROLL_CAPABILITY_ID,
        Optional,
        FEED_SCOPE_ID,
        "tabs[].active_symbol",
        "the tab reports the configured next contract; feed_generation advances by one when the call rolled and not when the tab had already rolled",
        &[EVERY_OPTIONAL_TEST],
    ).replays_stateful(),
    snapshot(
        FEED_SOURCE_CAPABILITY_ID,
        Optional,
        FEED_SCOPE_ID,
        "tabs[].active_symbol",
        "the tab reports the requested active_feed_id and active_symbol; feed_generation advances by one when the pair changed and not otherwise",
        &[EVERY_OPTIONAL_TEST],
    ).replays_stateful(),
    snapshot(
        TAB_MARKET_SET_CAPABILITY_ID,
        Optional,
        FEED_SCOPE_ID,
        "tabs[].active_symbol",
        "the tab reports the requested active_feed_id and active_symbol; feed_generation advances by one when the market changed and not otherwise",
        &[EVERY_OPTIONAL_TEST],
    ).replays_stateful(),
    snapshot(
        "feed.reconnect",
        Optional,
        FEED_SCOPE_ID,
        "tabs[].feed_generation",
        "the tab's generation is past the pre-call reading: it took over a new feed session (a tab with nothing to respawn answers `respawned: false` and keeps its generation)",
        &[EVERY_OPTIONAL_TEST, FEED_GENERATION_TEST],
    ).replays_stateful(),
    snapshot(
        "feed.reload",
        Optional,
        FEED_SCOPE_ID,
        "tabs[].feed_generation",
        "the tab's generation is past the pre-call reading: it took over a new feed session (a tab with nothing to respawn answers `respawned: false` and keeps its generation)",
        &[EVERY_OPTIONAL_TEST, FEED_GENERATION_TEST],
    ).replays_stateful(),
    snapshot(
        "feed.deal_recording.set",
        Optional,
        FEED_SCOPE_ID,
        "tabs[].deal_recording.state",
        "the tab's recorder reads the state asked for: `recording` or `stale` after `enabled: true`, `off` after `enabled: false`, and `record_by_default` the standing choice asked for; a tab whose feed carries no counter and has no recorded day lists no `deal_recording` at all, and the call changed nothing there",
        &[EVERY_OPTIONAL_TEST],
    ).replays_stateful(),
];

/// How a tab's aggressor sides were decided. Only a side the venue stamps on
/// its own prints is declared; everything else is inferred or derived.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SideOrigin {
    /// The venue stamps the aggressor on every print.
    VenueReported,
    /// MetaTrader's tick flags: the broker's reading, not the exchange's.
    BrokerFlags,
    /// Classified from price moves by the tick rule.
    TickRule,
    /// A recording plays; its header's `side_source`, when it names one. It
    /// also marks the price and volume as recorded.
    Recording(Option<String>),
}

/// Recording `side_source` labels that name an inference: the importer's
/// policies, every one of them a reading rather than the venue's report.
const INFERRED_RECORDED_SIDES: [&str; 3] = ["tick_rule", "bid_ask", "flags"];

impl SideOrigin {
    /// The origin of feed `feed_id`'s sides under `config`, or the
    /// recording's when one plays.
    #[must_use]
    pub fn of(config: &AppConfig, feed_id: &str, recording: Option<&FileHeader>) -> Self {
        if let Some(header) = recording {
            return Self::Recording(header.side_source.clone());
        }
        match config.provider_of(feed_id) {
            Some(ProviderKind::MetaTrader) => match config.metatrader.side_source {
                Mt5SideSource::Flags => Self::BrokerFlags,
                Mt5SideSource::TickRule => Self::TickRule,
            },
            _ => Self::VenueReported,
        }
    }

    /// Whether the side is the venue's own report as far as anyone can tell;
    /// a recording that names no source is not.
    fn declared(&self) -> bool {
        match self {
            Self::VenueReported => true,
            Self::BrokerFlags | Self::TickRule | Self::Recording(None) => false,
            Self::Recording(Some(label)) => !INFERRED_RECORDED_SIDES.contains(&label.as_str()),
        }
    }
}

/// Shared factual provenance vocabulary for feed and chart snapshots.
///
/// `aggressor_side` keeps the v1 words: `venue_reported` for a live venue's
/// stamp, `recording_declared` for a recording whose header names a side
/// source that is not an inference, and `inferred_or_derived` for everything
/// else, sides on quote-derived prints included.
pub fn market_data_provenance(traded_volume: bool, side: &SideOrigin) -> MarketDataProvenance {
    let replay = matches!(side, SideOrigin::Recording(_));
    MarketDataProvenance {
        price: if replay {
            "recorded_trade".to_owned()
        } else {
            "venue_or_broker_trade".to_owned()
        },
        volume: if traded_volume {
            if replay {
                "recorded".to_owned()
            } else {
                "venue_reported".to_owned()
            }
        } else {
            "synthetic_unit_per_quote".to_owned()
        },
        aggressor_side: if !side.declared() || (!replay && !traded_volume) {
            "inferred_or_derived".to_owned()
        } else if replay {
            "recording_declared".to_owned()
        } else {
            "venue_reported".to_owned()
        },
        replay,
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FeedSourceChoice {
    pub feed_id: String,
    pub display_name: String,
    pub symbols: Vec<String>,
    /// Which contract follows which on this feed, for feed.contract.roll.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub contract_rolls: BTreeMap<String, String>,
}

#[must_use]
pub fn choices(config: &quantick_stores::config::AppConfig) -> Vec<FeedSourceChoice> {
    config
        .feeds
        .iter()
        .map(|feed| FeedSourceChoice {
            feed_id: feed.id.clone(),
            display_name: feed.name.clone(),
            symbols: feed.symbols.clone(),
            contract_rolls: feed.contract_rolls.clone(),
        })
        .collect()
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FeedSourceInput {
    pub tab_id: WireU64,
    pub feed_id: String,
    pub symbol: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FeedSourceResult {
    pub tab_id: WireU64,
    pub feed_id: String,
    pub symbol: String,
    /// The pair the tab showed before the call; the same pair when nothing
    /// changed.
    pub from_feed_id: String,
    pub from_symbol: String,
    /// Whether the tab's source owner switched it: `false` for a repeat and
    /// for a refusal.
    pub changed: bool,
    pub timeline_kept: bool,
    /// Why the tab's source owner left the tab where it was; absent when it
    /// switched, and when the call found the pair on screen and asked nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal: Option<SourceSwitchRefusal>,
}

/// Why the tab's source owner did not switch it: [`SourceOutcome`]'s answers
/// other than `Applied`, under their wire names.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SourceSwitchRefusal {
    /// The pair already streams.
    Unchanged,
    /// A recording is the source; a live switch would respawn under it.
    RecordingOwnsSource,
    /// The running source has no transport.
    NoTransport,
    /// The tab's feed id is not in the config.
    UnknownFeed,
    /// The requested feed is not in the config; the selection went back to
    /// what runs.
    SnappedBack,
}

impl SourceSwitchRefusal {
    /// Why `outcome` changed nothing; `None` when the source changed.
    pub(crate) fn of(outcome: SourceOutcome) -> Option<Self> {
        Some(match outcome {
            SourceOutcome::Applied => return None,
            // [`set_source`] and a contract roll refuse that one first.
            SourceOutcome::SnappedBack | SourceOutcome::Refused(SourceRefusal::BrokerHolds) => {
                Self::SnappedBack
            }
            SourceOutcome::Refused(SourceRefusal::Unchanged) => Self::Unchanged,
            SourceOutcome::Refused(SourceRefusal::RecordingOwnsSource) => Self::RecordingOwnsSource,
            SourceOutcome::Refused(SourceRefusal::NoTransport) => Self::NoTransport,
            SourceOutcome::Refused(SourceRefusal::UnknownFeed) => Self::UnknownFeed,
        })
    }

    /// The refusal in the trader's words: the one sentence every toast that
    /// reports it uses.
    #[must_use]
    pub fn reason(self) -> &'static str {
        match self {
            Self::Unchanged => "the tab already streams that market",
            Self::RecordingOwnsSource => "a recording plays in the tab; close it to go live",
            Self::NoTransport => "the tab's source has no transport to switch",
            Self::UnknownFeed => "the tab's feed is not in the config",
            Self::SnappedBack => "the tab's selection went back to the market it streams",
        }
    }
}

/// Put a tab on another configured market: the toolbar's market button and
/// the palette's switch mode, as one call.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TabMarketSetInput {
    /// The tab's id, as `feed.status` reports it.
    pub tab: WireU64,
    /// A feed id from `feed.status.sources`.
    pub feed: String,
    /// A symbol that feed offers.
    pub symbol: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TabMarketSetResult {
    pub tab: WireU64,
    pub feed: String,
    pub symbol: String,
    /// The market the tab showed before the call; the same when nothing changed.
    pub from_feed: String,
    pub from_symbol: String,
    pub changed: bool,
    /// Why the tab's source owner left the tab where it was, as
    /// `feed.source.set` names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal: Option<SourceSwitchRefusal>,
}

impl From<FeedSourceResult> for TabMarketSetResult {
    fn from(result: FeedSourceResult) -> Self {
        Self {
            tab: result.tab_id,
            feed: result.feed_id,
            symbol: result.symbol,
            from_feed: result.from_feed_id,
            from_symbol: result.from_symbol,
            changed: result.changed,
            refusal: result.refusal,
        }
    }
}

/// Published schemas of the feed source and tab market.
pub fn documents() -> Vec<(&'static str, serde_json::Value)> {
    use quantick_control::schema::generated_schema as schema;
    vec![
        (
            "feed-source-input-v1.schema.json",
            schema::<FeedSourceInput>(),
        ),
        (
            "feed-source-result-v1.schema.json",
            schema::<FeedSourceResult>(),
        ),
    ]
}

/// Put tab `tab_id` on the configured pair, through the window's own switch,
/// journaling nothing: the calls journal.
///
/// # Errors
/// An unknown tab, a recording, a pair the config does not list, or another
/// symbol while the broker holds something on the tab's.
fn set_source<H: MarketTabHost + ?Sized>(
    host: &mut H,
    tab_id: WireU64,
    feed_id: &str,
    symbol: &str,
) -> Result<FeedSourceResult, ControlError> {
    let (index, current) = check_source(host, tab_id, feed_id, Some(symbol))?;
    let held = (host.open_tab(index)).and_then(|tab| tab.leave_block());
    if let Some(why) = held.filter(|_| current.symbol != symbol) {
        return Err(ControlError::invalid_request(why));
    }
    let asked = current.feed_id != feed_id || current.symbol != symbol;
    let (from_feed_id, from_symbol) = (current.feed_id.clone(), current.symbol.clone());
    let (changed, refusal, selected) = if asked {
        let outcome = switch_market(host, index, feed_id, symbol).ok_or_else(tab_closed)?;
        let selected = market(host, index).ok_or_else(tab_closed)?;
        (
            outcome.applied(),
            SourceSwitchRefusal::of(outcome),
            selected,
        )
    } else {
        (false, None, current)
    };
    Ok(FeedSourceResult {
        tab_id,
        feed_id: selected.feed_id,
        symbol: selected.symbol,
        from_feed_id,
        from_symbol,
        changed,
        timeline_kept: !changed,
        refusal,
    })
}

/// Everything [`set_source`] refuses, asked without moving anything: the
/// tab's place and pair when tab `tab_id` is open and live and `feed_id` is
/// configured, offering `symbol` (`None`: a symbol about to be added).
///
/// # Errors
/// An unknown tab, a recording, or a pair the config does not list.
pub fn check_source<H: MarketTabHost + ?Sized>(
    host: &H,
    tab_id: WireU64,
    feed_id: &str,
    symbol: Option<&str>,
) -> Result<(usize, FeedSelection), ControlError> {
    let index = tab_index(host, Some(tab_id))?;
    let current = market(host, index).ok_or_else(tab_closed)?;
    if current.replay {
        return Err(ControlError::invalid_request(
            "Close the recorded session before selecting a live source",
        ));
    }
    if !feed_offers(host.config(), feed_id, symbol) {
        return Err(ControlError::invalid_request(
            "Select a configured feed_id and symbol pair from feed.status.sources",
        ));
    }
    Ok((index, current))
}

/// [`set_source`] for a call, journaling a changed source under the caller's
/// name. Here rather than through [`CallSpec::event`]: a repeat of the active
/// pair records nothing, and `tab.market.set` journals under the feed module.
fn switch<H: MarketTabHost + ?Sized, A: JournalAccess>(
    host: &mut H,
    cx: &mut CallCx<'_, A>,
    tab_id: WireU64,
    feed_id: &str,
    symbol: &str,
) -> Result<FeedSourceResult, ControlError> {
    let result = set_source(host, tab_id, feed_id, symbol)?;
    if result.changed {
        let payload = json!({ "feed_source": answer(&result)? });
        cx.access.record_event(NewEvent::by(
            RECOVERY_MODULE_ID,
            FEED_SOURCE_EVENT_KIND,
            cx.actor,
            payload,
        ));
    }
    Ok(result)
}

impl<H: MarketTabHost + ?Sized> Call<H> for FeedSourceInput {
    type Input = Self;
    type Answer = FeedSourceResult;

    const SPEC: CallSpec = CallSpec::traced(Spec {
        id: FEED_SOURCE_CAPABILITY_ID,
        module: RECOVERY_MODULE_ID,
        title: "Select a configured feed and symbol",
        description: "Selects a pair listed in feed.status.sources through the chart's source selectors. A changed source rebuilds all pane timelines, closes and journals any paper position, disarms strategies and applies the destination asset's saved settings. Refuses while replay owns the tab. Requires the same cockpit.recover permission as feed.reload. The tab id and the configured pair are checked before anything changes; repeating the active pair is a no-op. A switch the tab's source owner does not apply answers `changed: false` with its `refusal` and journals nothing. A changed source journals `feed.source.changed` naming who switched it, the pair it left and the pair it chose. Read active_feed_id, active_symbol and feed_generation in feed.status.",
        permissions: REBUILD_PERMISSIONS,
        stale_input_safety: REBUILD_STALE,
        posture: REBUILD,
        pagination: None,
    });

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<FeedSourceResult, ControlError> {
        switch(host, cx, input.tab_id, &input.feed_id, &input.symbol)
    }
}

impl<H: MarketTabHost + ?Sized> Call<H> for TabMarketSetInput {
    type Input = Self;
    type Answer = TabMarketSetResult;

    const SPEC: CallSpec = CallSpec::traced(Spec {
        id: TAB_MARKET_SET_COMMAND.id,
        module: TAB_MODULE_ID,
        title: "Switch a tab to another market",
        description: "Puts the tab on a configured feed and symbol, as the toolbar's market button and the Open a market palette's switch mode do. It is feed.source.set under the tab's market names: the same checks, the same switch and the same `feed.source.changed` journal row naming the caller. The tab keeps its workspace and pane layout; each market keeps its own drawings, so switching back shows the first market's again. Refuses while replay owns the tab and for a pair feed.status.sources does not list. Repeating the market the tab shows is a no-op; a switch the tab's source owner does not apply answers `changed: false` with its `refusal`. Requires cockpit.recover like feed.source.set.",
        permissions: REBUILD_PERMISSIONS,
        stale_input_safety: REBUILD_STALE,
        posture: REBUILD,
        pagination: None,
    });

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<TabMarketSetResult, ControlError> {
        switch(host, cx, input.tab, &input.feed, &input.symbol).map(Into::into)
    }
}

/// Dock `feed.source.set` and `tab.market.set`, one switch under two names.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: MarketTabHost + ?Sized,
    A: JournalAccess,
{
    dock_call::<FeedSourceInput, _, _>(registry)?;
    dock_call::<TabMarketSetInput, _, _>(registry)
}

/// Dock the recovery module and its `feed.status` scope, read through `feed`.
pub fn register_scope<H: ?Sized + 'static>(
    registry: &mut ProjectionRegistry<H>,
    feed: fn(&H, Option<i64>) -> FeedSnapshot,
) -> Result<(), ProjectionRegistryError> {
    let module_id = crate::ids::registry_id(ModuleId::new(RECOVERY_MODULE_ID))?;
    registry.register_module(
        ModuleDescriptor {
            id: module_id.clone(),
            title: "Feed".to_owned(),
            description: "Feed connection, capabilities, and market-data provenance.".to_owned(),
        },
        move |host: &H| feed(host, None),
    )?;
    registry.register_scope(
        crate::ids::registry_id(SnapshotScopeId::new(FEED_SCOPE_ID))?,
        module_id,
        SCHEMA_VERSION,
        "Feed status",
        "Reports the selected and active markets, source health, capabilities, and provenance.",
        &["observe", "observe.market"],
        move |host: &H, context: CaptureContext| feed(host, Some(context.captured_at_unix_ms)),
    )
}

/// UI behaviours this module performs; joined into the matrix by the manifest's `ui: BEHAVIOURS`.
pub const BEHAVIOURS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "tab.market.source.set",
        title: "Switch the active tab to another configured feed and symbol",
        reach: "the toolbar's market button, then Enter on a row of the palette in switch mode",
        keys: &[(Source::ToolbarAction, "SwitchMarket")],
        mapping: Mapping::Capabilities(&["tab.market.set", "feed.source.set"]),
    },
    UiBehaviour {
        id: "feed.reconnect",
        title: "Respawn the transport and keep the timeline",
        reach: "the feed notice popup; the connection overlay's Reconnect; the status bar's \
                Reconnect while the chart holds bars",
        keys: &[(Source::NoticeAction, "Reconnect")],
        mapping: Mapping::Capabilities(&["feed.reconnect"]),
    },
    UiBehaviour {
        id: "feed.reload",
        title: "Throw the timeline away and rebuild the chart",
        reach: "the feed notice popup",
        keys: &[(Source::NoticeAction, "Reload")],
        mapping: Mapping::Capabilities(&["feed.reload"]),
    },
    UiBehaviour {
        id: "feed.connection_state",
        title: "Read what the chart says about its feed, book, trades and current job",
        reach: "the flow header's chip and slot, the connection overlay, the status word",
        keys: &[(
            Source::Authored,
            "a readout painted from one state, with no control of its own",
        )],
        mapping: Mapping::Excluded {
            class: quantick_operability::ExclusionClass::UiOnlyByDecision,
            reason: "nothing to perform: the state is readable as `connection` on the `feed.status` \
             scope, and the recovery it offers is `feed.reconnect` and `feed.reload`",
        },
    },
];

#[cfg(test)]
mod tests;
