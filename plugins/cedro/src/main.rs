//! CLI entry point for `quantick-plugin-cedro`.
//!
//! Usage:
//! `quantick-plugin-cedro --host 127.0.0.1 --port <PORT> --secret-file <PATH> [--config <PATH>]`
//! `quantick-plugin-cedro replay ...`: see [`quantick_plugin_cedro::replay`].

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use serde::Deserialize;
use tracing::{error, info};

use quantick_plugin_cedro::cedro_client::{CedroConfig, DEFAULT_READER_CHANNEL_CAPACITY};
use quantick_plugin_cedro::plugin_wire::{BridgeOptions, run_bridge};
use quantick_plugin_cedro::take_over;

#[derive(Debug, Default, Deserialize)]
struct PluginConfigFile {
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default)]
    default_symbols: Vec<String>,
    #[serde(default)]
    connect_timeout_ms: Option<u64>,
    #[serde(default)]
    handshake_timeout_ms: Option<u64>,
    #[serde(default)]
    reconnect_delay_ms: Option<u64>,
}

#[derive(Debug)]
struct CliArgs {
    host: String,
    port: u16,
    secret_file: PathBuf,
    config_path: Option<PathBuf>,
}

fn parse_args() -> Result<CliArgs, String> {
    let mut args = std::env::args().skip(1);
    let mut host = "127.0.0.1".to_string();
    let mut port: Option<u16> = None;
    let mut secret_file: Option<PathBuf> = None;
    let mut config_path: Option<PathBuf> = None;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--host" => {
                host = args
                    .next()
                    .ok_or_else(|| "Missing value for --host".to_string())?;
            }
            "--port" => {
                let raw = args
                    .next()
                    .ok_or_else(|| "Missing value for --port".to_string())?;
                port = Some(
                    raw.parse::<u16>()
                        .map_err(|_| format!("Invalid --port value: {raw}"))?,
                );
            }
            "--secret-file" => {
                let raw = args
                    .next()
                    .ok_or_else(|| "Missing value for --secret-file".to_string())?;
                secret_file = Some(PathBuf::from(raw));
            }
            "--config" => {
                let raw = args
                    .next()
                    .ok_or_else(|| "Missing value for --config".to_string())?;
                config_path = Some(PathBuf::from(raw));
            }
            "--help" | "-h" => {
                return Err(
                    "Usage: quantick-plugin-cedro --host 127.0.0.1 --port <PORT> --secret-file <PATH> [--config <PATH>]"
                        .to_string(),
                );
            }
            other => {
                return Err(format!("Unknown argument: {other}"));
            }
        }
    }

    let port = port.ok_or_else(|| "Missing required --port argument".to_string())?;
    let secret_file =
        secret_file.ok_or_else(|| "Missing required --secret-file argument".to_string())?;

    Ok(CliArgs {
        host,
        port,
        secret_file,
        config_path,
    })
}

fn default_symbols() -> Vec<String> {
    vec![
        "WINFUT".to_string(),
        "WDOFUT".to_string(),
        "WINZ26".to_string(),
        "WING27".to_string(),
        "PETR4".to_string(),
    ]
}

fn load_config_file(path: Option<&PathBuf>) -> Result<PluginConfigFile, String> {
    let Some(path) = path else {
        return Ok(PluginConfigFile::default());
    };
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("Failed reading config {}: {e}", path.display()))?;
    toml::from_str(&text).map_err(|e| format!("Failed parsing config {}: {e}", path.display()))
}

/// The comma-separated list in `name`, else the config file's `file`.
fn listed(name: &str, file: Vec<String>) -> Vec<String> {
    let env = std::env::var(name).unwrap_or_default();
    let parsed: Vec<String> = env
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    if parsed.is_empty() { file } else { parsed }
}

/// The milliseconds in `name`, else the config file's `file`, else `default`.
fn millis(name: &str, file: Option<u64>, default: u64) -> Duration {
    let env = std::env::var(name).ok().and_then(|raw| raw.parse().ok());
    Duration::from_millis(env.or(file).unwrap_or(default))
}

#[tokio::main]
async fn main() -> ExitCode {
    // First: replay reads the tapes only, never the login, the settings or a socket.
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some("replay") {
        return quantick_plugin_cedro::replay::run(args);
    }

    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    // The host discards the plugin's stderr; `CEDRO_PLUGIN_LOG` names a file
    // that keeps the log instead.
    let log_file = std::env::var_os("CEDRO_PLUGIN_LOG").and_then(|path| {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok()
    });
    match log_file {
        Some(file) => tracing_subscriber::fmt()
            .with_writer(std::sync::Mutex::new(file))
            .with_ansi(false)
            .with_env_filter(filter)
            .init(),
        None => tracing_subscriber::fmt()
            .with_writer(std::io::stderr)
            .with_env_filter(filter)
            .init(),
    }

    let cli = match parse_args() {
        Ok(args) => args,
        Err(msg) => {
            eprintln!("{msg}");
            return ExitCode::FAILURE;
        }
    };

    let token = match std::fs::read_to_string(&cli.secret_file) {
        Ok(raw) => raw.trim().to_string(),
        Err(err) => {
            error!(path = %cli.secret_file.display(), error = %err, "Failed reading secret file");
            return ExitCode::FAILURE;
        }
    };

    let program = take_over::program_dir();
    let data = take_over::data_dir();
    let config_path = take_over::config_file(cli.config_path, data.as_deref(), program.as_deref());
    let cfg_file = match load_config_file(config_path.as_ref()) {
        Ok(cfg) => cfg,
        Err(msg) => {
            error!("{msg}");
            return ExitCode::FAILURE;
        }
    };

    let mut hosts = listed("CEDRO_HOSTS", cfg_file.hosts);
    if hosts.is_empty() {
        hosts = CedroConfig::default_hosts();
    }
    let symbols = if cfg_file.default_symbols.is_empty() {
        default_symbols()
    } else {
        cfg_file.default_symbols
    };

    let user = std::env::var("CEDRO_USER").unwrap_or_default();
    let password = std::env::var("CEDRO_PASSWORD").unwrap_or_default();
    let software_key = std::env::var("CEDRO_SOFTWARE_KEY").unwrap_or_default();

    let (cedro_config, missing_credentials_notice) = if user.trim().is_empty()
        || password.trim().is_empty()
    {
        (
                None,
                Some(
                    "CEDRO_USER and CEDRO_PASSWORD environment variables are required to connect to Cedro Socket Crystal PRO."
                        .to_string(),
                ),
            )
    } else {
        (
            Some(CedroConfig {
                hosts,
                user,
                password,
                software_key,
                connect_timeout: millis(
                    "CEDRO_CONNECT_TIMEOUT_MS",
                    cfg_file.connect_timeout_ms,
                    10_000,
                ),
                handshake_timeout: millis(
                    "CEDRO_HANDSHAKE_TIMEOUT_MS",
                    cfg_file.handshake_timeout_ms,
                    15_000,
                ),
                reader_channel_capacity: DEFAULT_READER_CHANNEL_CAPACITY,
            }),
            None,
        )
    };

    let host_addr = format!("{}:{}", cli.host, cli.port);
    info!(host_addr = %host_addr, "Starting quantick-plugin-cedro");

    let opts = BridgeOptions {
        host_addr,
        token,
        default_symbols: symbols,
        cedro_config,
        missing_credentials_notice,
        reconnect_delay: millis(
            "CEDRO_RECONNECT_DELAY_MS",
            cfg_file.reconnect_delay_ms,
            3_000,
        ),
        tapes: take_over::tape_dirs(
            std::env::var_os("CEDRO_TAPE_DIR"),
            data.as_deref(),
            program.as_deref(),
        ),
    };

    match run_bridge(opts).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            error!(error = %err, "Plugin bridge exited with error");
            ExitCode::FAILURE
        }
    }
}
