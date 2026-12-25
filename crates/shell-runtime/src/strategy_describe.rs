//! The strategy-describe provider and the focused chart: the credential and
//! HTTP client live on one worker with bounded mailboxes, and [`Focused`]
//! reads and saves onto the focused market window's chart. The conversation
//! and its window are the shell's; these are the [`Provider`] and [`Chart`]
//! it talks to.
use quantick_drawings::DrawingId;
use quantick_session::pane_live_trade::drawing_region;
use quantick_session::script_draft;
use quantick_session::script_strategies::ScriptPlacement;
use quantick_session::strategies::TabStrategies;
use quantick_session::tab::Tab;
use quantick_session::tab_shell::TabShell;
use quantick_ui_model::error::ModelError;
use quantick_ui_model::strategy_describe::settings::Settings;
use quantick_ui_model::strategy_describe::{
    ChartFacts, Context, HistoricalClose, MAX_BARS, Reply, Request,
    conversation::{Chart, Completion, Provider},
    credential::Credential,
    protocol, settings,
};
use quantick_workspace::arrangement::Arrangement;
use std::{
    path::Path,
    sync::Arc,
    sync::mpsc::{Receiver, SyncSender, sync_channel},
    time::Duration,
};

/// The provider worker: unavailable by default, configured from the launch
/// config's private `strategy_describe` section.
#[derive(Default)]
pub struct Worker {
    mailbox: Option<Mailbox>,
}
struct Mailbox {
    credential: Arc<Credential>,
    send: SyncSender<Request>,
    receive: Receiver<Completion>,
    current: tokio::sync::watch::Sender<Option<u64>>,
}
impl Worker {
    /// The launch config, with this worker built from its private
    /// `strategy_describe` section; `explicit` is the operator's
    /// `QUANTICK_CONFIG`, read once by the launch composition, and `symbols`
    /// the symbols file the caller's home resolved.
    ///
    /// # Errors
    ///
    /// The config's own error, when it cannot be read or parsed.
    pub fn load_config(
        explicit: Option<&std::path::Path>,
        symbols: &std::path::Path,
        lookup: impl FnOnce(&str) -> Option<String>,
    ) -> Result<
        (
            quantick_stores::config::AppConfig,
            quantick_stores::config::ConfigSource,
            Self,
        ),
        quantick_stores::config::ConfigError,
    > {
        quantick_stores::config::load_with_private_section(
            explicit,
            symbols,
            "strategy_describe",
            |settings: Settings| Self::configured(settings, lookup),
        )
    }

    /// A worker built from `settings`, with `lookup` resolving the
    /// credential's environment name. Disabled settings resolve nothing and
    /// give an unavailable worker.
    ///
    /// # Errors
    ///
    /// Why the settings, endpoint or credential cannot start a provider.
    pub fn configured(
        settings: Settings,
        lookup: impl FnOnce(&str) -> Option<String>,
    ) -> Result<Self, &'static str> {
        let Some(plan) = settings::plan(settings, lookup)? else {
            return Ok(Self::default());
        };
        let endpoint = reqwest::Url::parse(&plan.endpoint)
            .map_err(|_| "Invalid strategy provider endpoint")?;
        let mut authorization = reqwest::header::HeaderValue::from_str(&plan.credential.bearer())
            .map_err(|_| "Invalid strategy provider credential")?;
        authorization.set_sensitive(true);
        let (model, credential) = (plan.model, plan.credential);
        let transport = Arc::clone(&credential);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| "Cannot start strategy provider runtime")?;
        let client = reqwest::Client::builder()
            .retry(reqwest::retry::never())
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|_| "Cannot initialize strategy provider")?;
        let (send, requests) = sync_channel::<Request>(1);
        let (finished, receive) = sync_channel(1);
        let (current, mut revision) = tokio::sync::watch::channel(None);
        std::thread::Builder::new()
            .name("strategy-provider".into())
            .spawn(move || {
                for request in requests {
                    if *revision.borrow_and_update() != Some(request.revision) {
                        continue;
                    }
                    let exchange = async {
                        transport.request(&request)?;
                        let body =
                            protocol::body(&model, &request).map_err(|error| error.to_string())?;
                        let mut response = client
                            .post(endpoint.clone())
                            .header(reqwest::header::AUTHORIZATION, authorization.clone())
                            .header(reqwest::header::CONTENT_TYPE, "application/json")
                            .body(body)
                            .send()
                            .await
                            .map_err(|error| {
                                if error.is_timeout() {
                                    "Strategy provider timed out"
                                } else {
                                    "Could not reach strategy provider"
                                }
                            })?;
                        if !response.status().is_success() {
                            return Err(format!(
                                "Strategy provider returned HTTP {}",
                                response.status().as_u16()
                            ));
                        }
                        let mut bytes = Vec::new();
                        while let Some(chunk) = response
                            .chunk()
                            .await
                            .map_err(|_| "Incomplete strategy provider response")?
                        {
                            if bytes.len() + chunk.len() > protocol::MAX_RESPONSE {
                                return Err("Provider response exceeds size limit".into());
                            }
                            bytes.extend_from_slice(&chunk);
                        }
                        let reply = protocol::parse(&bytes).map_err(|error| error.to_string())?;
                        match &reply {
                            Reply::Question(text) => transport.validate(text),
                            Reply::Candidate { source, summary } => transport
                                .validate(source)
                                .and_then(|()| transport.validate(summary)),
                        }
                        .map_err(|_| "Provider response contained a credential")?;
                        Ok(reply)
                    };
                    let result = runtime.block_on(async {
                        tokio::select! {
                            biased;
                            _ = revision.changed() => None,
                            result = exchange => Some(result.map_err(ModelError::host)),
                        }
                    });
                    if let Some(result) = result
                        && finished.send((request.revision, result)).is_err()
                    {
                        break;
                    }
                }
            })
            .map_err(|_| "Cannot start strategy provider worker")?;
        Ok(Self {
            mailbox: Some(Mailbox {
                credential,
                send,
                receive,
                current,
            }),
        })
    }
}

impl Provider for Worker {
    fn available(&self) -> bool {
        self.mailbox.is_some()
    }
    fn validate_input(&self, text: &str) -> Result<(), &'static str> {
        self.mailbox
            .as_ref()
            .ok_or("Strategy description is unavailable")?
            .credential
            .validate(text)
    }
    fn validate_chart(&self, context: &Context) -> Result<(), &'static str> {
        self.mailbox
            .as_ref()
            .ok_or("Strategy description is unavailable")?
            .credential
            .chart(context)
    }
    fn submit(&mut self, request: Request) -> Result<(), ModelError> {
        let mailbox = self
            .mailbox
            .as_ref()
            .ok_or_else(|| ModelError::host("Strategy description is unavailable"))?;
        mailbox.current.send_replace(Some(request.revision));
        mailbox
            .send
            .try_send(request)
            .map_err(|_| ModelError::host("Strategy provider is busy or disconnected"))
    }
    fn invalidate(&self) {
        if let Some(mailbox) = &self.mailbox {
            mailbox.current.send_replace(None);
        }
    }
    fn poll(&mut self) -> Option<Completion> {
        self.mailbox.as_ref()?.receive.try_recv().ok()
    }
}

/// The focused chart port, borrowed for one conversation step: the focused
/// market window's selected tab and its focused pane, and the library a save
/// writes into.
pub struct Focused<'a, S: TabShell> {
    tabs: &'a mut Arrangement<Tab<S>>,
    library: Option<&'a Path>,
    opened: bool,
}

impl<'a, S: TabShell> Focused<'a, S> {
    /// The focused chart of `tabs`, saving into `library`, or the operator's
    /// strategies folder when there is none.
    pub const fn new(tabs: &'a mut Arrangement<Tab<S>>, library: Option<&'a Path>) -> Self {
        Self {
            tabs,
            library,
            opened: false,
        }
    }

    /// Whether the step asked for the conversation's window to open.
    pub const fn asked_open(&self) -> bool {
        self.opened
    }

    fn pinned(&self, context: &Context) -> Result<&S::Pane, ModelError> {
        pinned_tab(self.tabs, context).map(Tab::focused_pane)
    }
}

/// The focused market window's selected tab, when it is still open.
fn focused_tab<S: TabShell>(tabs: &Arrangement<Tab<S>>) -> Option<(u64, &Tab<S>)> {
    let windows = tabs.windows();
    windows.window(windows.focused()).and_then(|window| {
        let id = window.selected().0;
        tabs.by_id(id).map(|tab| (id, tab))
    })
}

/// The refusal a pinned context meets once its tab has closed.
fn pinned_tab_closed() -> ModelError {
    ModelError::invalid("The pinned chart's tab is closed")
}

fn pinned_tab<'a, S: TabShell>(
    tabs: &'a Arrangement<Tab<S>>,
    context: &Context,
) -> Result<&'a Tab<S>, ModelError> {
    tabs.by_id(context.tab).ok_or_else(pinned_tab_closed)
}

fn pinned_tab_mut<'a, S: TabShell>(
    tabs: &'a mut Arrangement<Tab<S>>,
    context: &Context,
) -> Result<&'a mut Tab<S>, ModelError> {
    tabs.by_id_mut(context.tab).ok_or_else(pinned_tab_closed)
}

fn history<S: TabShell>(
    pane: &S::Pane,
    placement: ScriptPlacement<DrawingId>,
    live_only: bool,
    limit: usize,
) -> Vec<HistoricalClose> {
    let series = pane.series_read();
    let first_slot = if live_only { series.seam_slot() } else { 0 };
    script_draft::read_history(&series, first_slot, limit, |slot| {
        placement
            .drawing()
            .and_then(|id| drawing_region(&pane.drawings, id, slot))
    })
}

impl<S: TabShell> Chart for Focused<'_, S> {
    fn capture(&mut self) -> Option<Context> {
        let tabs = &*self.tabs;
        let (id, tab) = focused_tab(tabs)?;
        let pane = tab.focused_pane();
        let facts = ChartFacts {
            workspace: tabs.owner(),
            tab: id,
            pane: pane.id,
            market: (&tab.core.active.0, &tab.core.active.1),
            bars: pane.series.bar_config(),
            indicators: pane.indicators.all().iter().map(|v| &*v.label).collect(),
            drawings: &pane.drawings,
            closed_slots: pane.closed_slots(),
        };
        Some(Context::assemble(facts, |placement| {
            history::<S>(pane, placement, false, MAX_BARS)
        }))
    }
    fn shows(&self, context: &Context) -> bool {
        let Some((id, tab)) = focused_tab(self.tabs) else {
            return false;
        };
        let pane = tab.focused_pane();
        context.matches_chart(
            self.tabs.owner(),
            id,
            pane.id,
            (&tab.core.active.0, &tab.core.active.1),
            &pane.series.bar_config(),
        )
    }
    fn opened(&mut self) {
        self.opened = true;
    }
    fn check_region(&self, context: &Context, drawing: DrawingId) -> Result<(), ModelError> {
        let pane = self.pinned(context)?;
        quantick_drawings::alert_geometry::check_arm(&pane.drawings, drawing, pane.closed_slots())
            .map_err(|err| ModelError::invalid(err.to_string()))
    }
    fn warm_history(&self, context: &Context) -> Result<Vec<HistoricalClose>, ModelError> {
        let pane = self.pinned(context)?;
        // Every bar the chart's copy ran over, so the armed one matches it.
        Ok(history::<S>(pane, context.placement, false, usize::MAX))
    }
    fn runtime(&self) -> Option<&'static dyn quantick_strategy::script_runtime::ScriptRuntime> {
        Some(crate::scripts::script_runtime())
    }
    fn store(&mut self, id: &str, source: &str) -> Result<(), ModelError> {
        let paths = crate::operator_home::operator_paths();
        let folder = self
            .library
            .unwrap_or_else(|| Path::new(paths.strategies_dir.as_deref().unwrap_or("strategies")));
        quantick_stores::script_library::ScriptLibrary::open(folder)
            .write(id, source, false)
            .map(drop)
            .map_err(ModelError::from)
    }
    fn strategies(
        &mut self,
        context: &Context,
    ) -> Result<&mut TabStrategies<DrawingId>, ModelError> {
        Ok(&mut pinned_tab_mut(self.tabs, context)?.core.market.strategies)
    }
}

#[cfg(test)]
#[path = "strategy_describe_tests.rs"]
mod strategy_describe_tests;
