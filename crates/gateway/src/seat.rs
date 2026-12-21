//! The access seat: whether the loopback door is open, and who may come through it.
//!
//! Contract: the one owner of the access lifecycle (off, starting, on,
//! stopping), the grant the next connection receives, the running gateway's
//! connections and revocations, and [`AccessSeat::admit`], the one authority
//! check a queued request passes at the moment it runs. A running gateway's
//! grant is fixed at its start, so a grant edit while access is on restarts it. The application
//! thread holds it and reads no window through it. Every transition that ends
//! access answers [`Door::Closed`]: the holder then drops everything that came
//! through the door — retained evidence and the semantic baseline.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded};
use quantick_control::envelope::ActorContext;
use quantick_control::error::{ControlError, codes};
use quantick_control::id::{ConnectionId, InstanceId, PermissionId, ProfileId};
use quantick_control::limits::CONTROL_UI_BUDGET_US;
use quantick_control::system::BuildIdentity;
use quantick_control_host::admission::known_error;
use quantick_control_host::grant;
use quantick_control_host::journal::JournalSignal;
use quantick_control_host::rate::TokenBucket;

use crate::{
    ACCEPT_POLL_MS, ConnectedClient, ConnectionStatus, DrainObservation, GatewayError,
    GatewayOptions, GatewayRuntime, GatewayStart, LifecycleEvent, ProcessIdentity, ServedContract,
    UiRequest,
};

const GATEWAY_LIFECYCLE_CAPACITY: usize = 8;
const CONTROL_UI_MAX_STATUS_UPDATES_PER_FRAME: usize = 32;
const EXIT_SHUTDOWN_TIMEOUT_MS: u64 = 2_000;

/// Where access stands. Only the seat moves it.
pub enum AccessState {
    Disabled,
    Enabling,
    Enabled(GatewayRuntime),
    Disabling(Option<GatewayRuntime>),
}

/// What a transition did to the door.
#[must_use = "a closed door obliges the holder to drop its evidence and semantic baseline"]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Door {
    /// Access did not end here.
    Open,
    /// Access ended: nothing that came through the door may outlive it.
    Closed,
}

/// What the last start was given, kept so a grant edit can start again.
#[derive(Clone)]
struct Opener {
    contract: Arc<dyn ServedContract>,
    options: GatewayOptions,
    wake: Arc<dyn Fn() + Send + Sync>,
}

/// The access lifecycle and request authority of one running application.
pub struct AccessSeat {
    identity: Option<ProcessIdentity>,
    initialization_error: Option<String>,
    build: BuildIdentity,
    journal_signal: Arc<JournalSignal>,
    journal_ticks: Receiver<()>,
    configured_scopes: BTreeSet<PermissionId>,
    grant_generation: u64,
    active_cancellation: Option<Arc<AtomicBool>>,
    state: AccessState,
    lifecycle_tx: Sender<LifecycleEvent>,
    lifecycle_rx: Receiver<LifecycleEvent>,
    connections: BTreeMap<ConnectionId, ConnectedClient>,
    revoked_connections: BTreeSet<ConnectionId>,
    notice: Option<String>,
    last_drain: DrainObservation,
    /// One notification budget per connected client, dropped when the client
    /// disconnects so a long session cannot accumulate them.
    notification_limits: BTreeMap<ConnectionId, TokenBucket>,
    last_opener: Option<Opener>,
    /// Set by a grant edit while on: start again once the stop settles.
    reopen: Option<Opener>,
}

impl AccessSeat {
    /// A seat with access off, granting `default_grant` to the next
    /// connection; the journal's signal and ticks go to every gateway it starts.
    pub fn new(
        default_grant: BTreeSet<PermissionId>,
        build: BuildIdentity,
        journal_signal: Arc<JournalSignal>,
        journal_ticks: Receiver<()>,
    ) -> Self {
        let (identity, initialization_error) = match ProcessIdentity::generate() {
            Ok(identity) => (Some(identity), None),
            Err(error) => (
                None,
                Some(format!(
                    "Local access is unavailable because secure process identity generation failed: {error}"
                )),
            ),
        };
        let (lifecycle_tx, lifecycle_rx) = bounded(GATEWAY_LIFECYCLE_CAPACITY);
        Self {
            identity,
            initialization_error,
            build,
            journal_signal,
            journal_ticks,
            configured_scopes: default_grant,
            grant_generation: 0,
            active_cancellation: None,
            state: AccessState::Disabled,
            lifecycle_tx,
            lifecycle_rx,
            connections: BTreeMap::new(),
            revoked_connections: BTreeSet::new(),
            notice: None,
            last_drain: DrainObservation::default(),
            notification_limits: BTreeMap::new(),
            last_opener: None,
            reopen: None,
        }
    }

    pub fn identity(&self) -> Option<&ProcessIdentity> {
        self.identity.as_ref()
    }

    /// Why access cannot start at all.
    pub fn start_error(&self) -> Option<&str> {
        self.initialization_error.as_deref()
    }

    /// What the last transition reported.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    pub fn state(&self) -> &AccessState {
        &self.state
    }

    /// The running gateway, only while access is on.
    pub fn runtime(&self) -> Option<&GatewayRuntime> {
        match &self.state {
            AccessState::Enabled(runtime) => Some(runtime),
            AccessState::Disabled | AccessState::Enabling | AccessState::Disabling(_) => None,
        }
    }

    pub fn is_enabled(&self) -> bool {
        matches!(self.state, AccessState::Enabled(_))
    }

    pub fn is_disabled(&self) -> bool {
        matches!(self.state, AccessState::Disabled)
    }

    /// The scopes the next connection is granted.
    pub fn scopes(&self) -> &BTreeSet<PermissionId> {
        &self.configured_scopes
    }

    pub fn grant_generation(&self) -> u64 {
        self.grant_generation
    }

    pub fn connections(&self) -> &BTreeMap<ConnectionId, ConnectedClient> {
        &self.connections
    }

    pub fn is_revoked(&self, connection_id: &ConnectionId) -> bool {
        self.revoked_connections.contains(connection_id)
    }

    /// What the last frame drain observed.
    pub fn last_drain(&self) -> DrainObservation {
        self.last_drain
    }

    pub fn record_drain(&mut self, drain: DrainObservation) {
        self.last_drain = drain;
    }

    /// Whether the next connection may answer on the chart.
    pub fn grants_annotate(&self) -> bool {
        grant::grants_annotate(&self.configured_scopes)
    }

    /// Whether any private read is granted for the next connection.
    pub fn grants_analyst(&self) -> bool {
        grant::grants_analyst(&self.configured_scopes)
    }

    /// Whether the next connection may rearrange the window.
    pub fn grants_cockpit(&self) -> bool {
        grant::grants_cockpit(&self.configured_scopes)
    }

    /// The ceiling the next connection is given — always one of
    /// [`quantick_control_host::authority::GRANTABLE_PROFILE_IDS`].
    pub fn profile(&self) -> ProfileId {
        grant::ceiling(&self.configured_scopes)
    }

    /// Whether this actor may interrupt the trader once more.
    ///
    /// Budgeted per connection, not per capability: three toasts and three
    /// popups from one client are six interruptions to the person reading the
    /// chart. The trader's own gestures never pass through here.
    pub fn allow_notification(&mut self, actor: &ActorContext) -> Result<(), Duration> {
        let now = Instant::now();
        let limiter = self
            .notification_limits
            .entry(actor.connection_id.clone())
            .or_insert_with(|| TokenBucket::notifications(now));
        if limiter.allow(now) {
            return Ok(());
        }
        Err(limiter.retry_after())
    }

    /// The authority the gateway checked when `request` arrived, re-checked
    /// at the moment it runs: the grant it came under is still the current
    /// one, its connection is not revoked, it names this instance, and every
    /// scope it needs is still granted. Answers the instance it runs on.
    pub fn admit(&self, request: &UiRequest) -> Result<InstanceId, ControlError> {
        if request.grant_generation != self.grant_generation
            || self.revoked_connections.contains(&request.connection_id)
        {
            return Err(known_error(
                codes::PERMISSION_DENIED,
                "connection authority was revoked before dispatch",
                false,
            ));
        }
        let Some(identity) = &self.identity else {
            return Err(known_error(
                codes::INSTANCE_GONE,
                "the running instance has no control identity",
                false,
            ));
        };
        if request.prepared.envelope.instance_id != identity.instance_id {
            return Err(known_error(
                codes::INSTANCE_GONE,
                "request names a different running instance",
                false,
            ));
        }
        if !request
            .prepared
            .required_permissions
            .is_subset(&self.configured_scopes)
        {
            return Err(known_error(
                codes::SCOPE_DENIED,
                "a required scope was removed before dispatch",
                false,
            ));
        }
        Ok(identity.instance_id.clone())
    }

    /// Grant exactly these scopes to the next connection: see
    /// [`grant::parse_grant`]. Launch configuration uses normalization and
    /// permission floors; the panel instead requests one membership edit.
    pub fn configure_scopes<'a>(
        &mut self,
        scopes: &str,
        selectable: impl Iterator<Item = &'a PermissionId>,
    ) -> Result<(), GatewayError> {
        if !self.is_disabled() {
            return Err(GatewayError::invalid(
                "scopes change only while access is off",
            ));
        }
        self.configured_scopes = grant::parse_grant(scopes, selectable)
            .map_err(|error| GatewayError::invalid(error.to_string()))?;
        Ok(())
    }

    /// One membership edit of the grant, only for a permission the contract
    /// offers and never mid-transition. While access is on, a change restarts
    /// it under the new grant: every client is revoked and reconnects.
    pub fn request_permission(
        &mut self,
        permission: PermissionId,
        selected: bool,
        offered: bool,
    ) -> Door {
        if !offered || !(self.is_disabled() || self.is_enabled()) {
            return Door::Open;
        }
        let changed = if selected {
            self.configured_scopes.insert(permission)
        } else {
            self.configured_scopes.remove(&permission)
        };
        if !changed || self.is_disabled() {
            return Door::Open;
        }
        let door = self.request_disable();
        self.reopen = self.last_opener.clone();
        door
    }

    /// Start a gateway under the ceiling the grant derives. `wake` is how the
    /// gateway asks the application thread for a frame.
    pub fn request_enable(
        &mut self,
        contract: Arc<dyn ServedContract>,
        options: GatewayOptions,
        wake: impl Fn() + Send + Sync + 'static,
    ) {
        let ceiling = self.profile();
        self.start(contract, options, ceiling, Arc::new(wake));
    }

    fn start(
        &mut self,
        contract: Arc<dyn ServedContract>,
        options: GatewayOptions,
        profile_ceiling: ProfileId,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) {
        if !self.is_disabled() {
            return;
        }
        self.last_opener = Some(Opener {
            contract: Arc::clone(&contract),
            options: options.clone(),
            wake: Arc::clone(&wake),
        });
        let Some(identity) = self.identity.clone() else {
            return;
        };
        self.grant_generation = self.grant_generation.saturating_add(1).max(1);
        let cancellation = Arc::new(AtomicBool::new(false));
        let start = GatewayStart {
            identity,
            build: self.build,
            profile_ceiling,
            granted_scopes: self.configured_scopes.clone(),
            grant_generation: self.grant_generation,
            options,
            cancellation: Arc::clone(&cancellation),
            journal_signal: Arc::clone(&self.journal_signal),
            journal_ticks: self.journal_ticks.clone(),
        };
        self.active_cancellation = Some(cancellation);
        self.state = AccessState::Enabling;
        self.notice = Some("Creating a new private token and loopback endpoint…".to_owned());
        if let Err(error) = crate::spawn(start, contract, self.lifecycle_tx.clone(), move || wake())
        {
            self.active_cancellation = None;
            self.state = AccessState::Disabled;
            self.notice = Some(format!("Could not start the local gateway thread: {error}"));
        }
    }

    /// End access: every client is revoked and the running gateway is told
    /// to stop. Evidence does not outlive the door it came through — a
    /// bundle is every granted scope at once, and the grant is what has
    /// just been withdrawn.
    pub fn request_disable(&mut self) -> Door {
        self.reopen = None;
        if let Some(cancellation) = &self.active_cancellation {
            cancellation.store(true, Ordering::Release);
        }
        let previous = std::mem::replace(&mut self.state, AccessState::Disabled);
        self.grant_generation = self.grant_generation.saturating_add(1).max(1);
        self.revoked_connections
            .extend(self.connections.keys().cloned());
        self.connections.clear();
        self.notice = Some("Revoking clients and removing discovery…".to_owned());
        self.state = match previous {
            AccessState::Enabled(runtime) => {
                runtime.request_shutdown();
                AccessState::Disabling(Some(runtime))
            }
            AccessState::Enabling => AccessState::Disabling(None),
            AccessState::Disabling(runtime) => AccessState::Disabling(runtime),
            AccessState::Disabled => AccessState::Disabled,
        };
        Door::Closed
    }

    /// Revoke one authenticated client: its queued work is refused by
    /// [`Self::admit`] and its socket is closed. Access stays on.
    pub fn revoke(&mut self, connection_id: ConnectionId) {
        self.revoked_connections.insert(connection_id.clone());
        if let AccessState::Enabled(runtime) = &self.state {
            runtime.revoke(connection_id.clone());
        }
        self.connections.remove(&connection_id);
    }

    /// Settle every lifecycle report waiting on the channel.
    pub fn poll_lifecycle(&mut self) -> Door {
        let mut door = Door::Open;
        while let Ok(event) = self.lifecycle_rx.try_recv() {
            if self.settle(event) == Door::Closed {
                door = Door::Closed;
            }
        }
        door
    }

    fn settle(&mut self, event: LifecycleEvent) -> Door {
        match event {
            LifecycleEvent::Started {
                generation,
                runtime,
            } if generation == self.grant_generation
                && matches!(self.state, AccessState::Enabling) =>
            {
                self.notice = Some(
                    "Observer access enabled. The token stays only in the private descriptor."
                        .to_owned(),
                );
                self.state = AccessState::Enabled(runtime);
                Door::Open
            }
            // A gateway of a generation this run has moved past: shut it
            // down and let it go. Overwriting the state here would throw
            // away the runtime — or the pending enable — that replaced it,
            // and an enable/disable/enable in quick succession would leave
            // access off with no way back short of another enable.
            LifecycleEvent::Started { runtime, .. } => {
                runtime.request_shutdown();
                Door::Open
            }
            LifecycleEvent::Failed {
                generation,
                message,
            } if generation == self.grant_generation => {
                self.active_cancellation = None;
                self.notice = Some(message);
                self.state = AccessState::Disabled;
                Door::Closed
            }
            LifecycleEvent::Failed {
                generation,
                message,
            } if generation < self.grant_generation
                && matches!(self.state, AccessState::Disabling(None)) =>
            {
                self.active_cancellation = None;
                self.notice = Some(format!(
                    "Local observer access remained off after cancellation: {message}"
                ));
                self.state = AccessState::Disabled;
                Door::Closed
            }
            LifecycleEvent::Failed { .. } => Door::Open,
            LifecycleEvent::Stopped { generation } => self.settle_stop(generation),
        }
    }

    fn settle_stop(&mut self, generation: u64) -> Door {
        let expected = matches!(self.state, AccessState::Disabling(_));
        // Only the gateway this state actually holds may end it.
        // `request_disable` bumps the generation before the run it is
        // stopping reports back, so a `Disabling` state accepts the stop it
        // asked for; every other generation is an older run finishing its
        // own cleanup and must not turn off the one that replaced it.
        let held = match &self.state {
            AccessState::Enabled(runtime) | AccessState::Disabling(Some(runtime)) => {
                Some(runtime.grant_generation)
            }
            AccessState::Disabled | AccessState::Enabling | AccessState::Disabling(None) => None,
        };
        if !held.map_or(expected, |held| held == generation) {
            return Door::Open;
        }
        self.active_cancellation = None;
        self.connections.clear();
        self.revoked_connections.clear();
        self.state = AccessState::Disabled;
        self.notice = Some(if expected {
            "Local observer access is off and discovery was removed.".to_owned()
        } else {
            "The local gateway stopped unexpectedly; observer access is off.".to_owned()
        });
        if let Some(opener) = self.reopen.take().filter(|_| expected) {
            let ceiling = self.profile();
            self.start(opener.contract, opener.options, ceiling, opener.wake);
        }
        Door::Closed
    }

    /// Read connection statuses within the frame budget; `true` when more
    /// are waiting.
    pub fn poll_statuses(&mut self, frame_started: Instant) -> bool {
        let statuses = match &self.state {
            AccessState::Enabled(runtime) | AccessState::Disabling(Some(runtime)) => {
                runtime.statuses.clone()
            }
            AccessState::Disabled | AccessState::Enabling | AccessState::Disabling(None) => {
                return false;
            }
        };
        let mut processed = 0usize;
        while processed < CONTROL_UI_MAX_STATUS_UPDATES_PER_FRAME
            && u64::try_from(frame_started.elapsed().as_micros()).unwrap_or(u64::MAX)
                < CONTROL_UI_BUDGET_US
        {
            let Ok(status) = statuses.try_recv() else {
                break;
            };
            match status {
                ConnectionStatus::Connected(client) => {
                    if !self.revoked_connections.contains(&client.connection_id) {
                        self.connections
                            .insert(client.connection_id.clone(), client);
                    }
                }
                ConnectionStatus::Requested {
                    connection_id,
                    at_unix_ms,
                } => {
                    if let Some(client) = self.connections.get_mut(&connection_id) {
                        client.last_request_at_unix_ms = Some(at_unix_ms);
                    }
                }
                ConnectionStatus::Disconnected(connection_id) => {
                    self.notification_limits.remove(&connection_id);
                    self.connections.remove(&connection_id);
                    // The revocation is deliberately *not* lifted here.
                    // Revoking closes the socket, which produces this very
                    // status; clearing the id would let a request the revoked
                    // client had already queued run on the drain that follows
                    // in the same frame. Connection IDs are random per
                    // connection, so a later client can never inherit one,
                    // and the set is emptied when the gateway stops.
                }
            }
            processed += 1;
        }
        !statuses.is_empty()
    }

    /// Stop any gateway before the application exits, waiting a bounded
    /// time for it to acknowledge. With access off it returns at once.
    pub fn shutdown_for_exit(&mut self) -> Door {
        self.reopen = None;
        if let Some(cancellation) = &self.active_cancellation {
            cancellation.store(true, Ordering::Release);
        }
        match &self.state {
            AccessState::Enabled(runtime) | AccessState::Disabling(Some(runtime)) => {
                runtime.request_shutdown()
            }
            // Nothing runs and nothing will report: the default state, and
            // exit must cost it nothing.
            AccessState::Disabled => return Door::Closed,
            AccessState::Enabling | AccessState::Disabling(None) => {}
        }
        let deadline = Instant::now() + Duration::from_millis(EXIT_SHUTDOWN_TIMEOUT_MS);
        while Instant::now() < deadline {
            match self
                .lifecycle_rx
                .recv_timeout(Duration::from_millis(ACCEPT_POLL_MS * 2))
            {
                Ok(LifecycleEvent::Started { runtime, .. }) => runtime.request_shutdown(),
                Ok(LifecycleEvent::Stopped { .. } | LifecycleEvent::Failed { .. }) => {
                    self.state = AccessState::Disabled;
                    return Door::Closed;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Door::Closed,
            }
        }
        tracing::warn!(
            target: "quantick::control",
            event_code = "CONTROL_GATEWAY_SHUTDOWN_TIMEOUT",
            "gateway cleanup did not acknowledge before application exit"
        );
        Door::Closed
    }
}

/// Hands the application's tests use to stage a state no live gateway reaches
/// on demand. Compiled only with `test-support`.
#[cfg(feature = "test-support")]
impl AccessSeat {
    pub fn put_state(&mut self, state: AccessState) {
        self.state = state;
    }

    pub fn forget_identity(&mut self) {
        self.identity = None;
    }

    pub fn scopes_mut(&mut self) -> &mut BTreeSet<PermissionId> {
        &mut self.configured_scopes
    }

    pub fn connect(&mut self, client: ConnectedClient) {
        self.connections
            .insert(client.connection_id.clone(), client);
    }
}

impl Drop for AccessSeat {
    fn drop(&mut self) {
        if let Some(cancellation) = &self.active_cancellation {
            cancellation.store(true, Ordering::Release);
        }
        match &self.state {
            AccessState::Enabled(runtime) | AccessState::Disabling(Some(runtime)) => {
                runtime.request_shutdown()
            }
            AccessState::Disabled | AccessState::Enabling | AccessState::Disabling(None) => {}
        }
    }
}

#[cfg(test)]
#[path = "seat_tests.rs"]
mod tests;
