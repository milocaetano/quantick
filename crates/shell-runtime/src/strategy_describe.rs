//! The strategy-describe provider: the credential and HTTP client live on one
//! worker with bounded mailboxes. The conversation and its window are the
//! shell's; this is the [`Provider`] they talk to.
use quantick_ui_model::error::ModelError;
use quantick_ui_model::strategy_describe::settings::Settings;
use quantick_ui_model::strategy_describe::{
    Context, Reply, Request,
    conversation::{Completion, Provider},
    credential::Credential,
    protocol, settings,
};
use std::{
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

#[cfg(test)]
#[path = "strategy_describe_tests.rs"]
mod strategy_describe_tests;
