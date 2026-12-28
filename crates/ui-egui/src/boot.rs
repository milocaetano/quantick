//! The composition root: what the process does before a window exists.
//!
//! `main` is one line in `main.rs`; everything it has to read, refuse or
//! spawn first lives here, beside the launch inputs it reads.

use quantick_feed as feed;
use quantick_shell_runtime::startup_failure;
use quantick_ui_model::strategy_describe::conversation::Provider as _;

/// Write a rendered dump, or fail loudly without writing a byte.
///
/// Never a panic and never a partial write. A caller redirects this over a
/// committed file, and the shell truncates that file before the process starts
/// — so half a document on stdout is a corrupted index the next `git diff`
/// reports as a real change. Either the whole thing lands, or nothing does and
/// the exit code says so.
// Intentional CLI entrypoint exit on --dump-* render/write failure.
#[allow(clippy::exit)]
fn emit(rendered: Result<String, impl std::fmt::Display>) {
    use std::io::Write as _;

    // A windowed build starts with no console, even when typed in a shell.
    // Only here: a window attached to that shell would end with it.
    quantick_platform::console::attach_parent();
    let markdown = match rendered {
        Ok(markdown) => markdown,
        Err(error) => {
            eprintln!("quantick-app: cannot render the dump: {error}");
            std::process::exit(1);
        }
    };
    // `print!` swallows the write error and panics on a broken pipe, which
    // would leave a truncated committed index behind an exit code of 0 — the
    // opposite of what this function promises.
    let mut stdout = std::io::stdout();
    if let Err(error) = stdout
        .write_all(markdown.as_bytes())
        .and_then(|()| stdout.flush())
    {
        eprintln!("quantick-app: cannot write the dump: {error}");
        std::process::exit(1);
    }
}

/// Offline dump paths, served before anything opens a window.
///
/// The capability inventory and the matrices are produced on demand from
/// here rather than from a separate tool, because the registries they describe
/// are private to this binary — `crates/ui-egui` has no library target, so no
/// `examples/` binary and no sibling crate can reach them the way
/// `crates/control/tests/schema_snapshots.rs` reaches the wire schemas.
///
/// Returns whether the argument named a dump, so `main` can exit before
/// touching a config file or a display.
fn run_dump_subcommand(argument: &str) -> bool {
    match argument {
        "--dump-capability-inventory" => {
            emit(crate::control::inventory::capability_inventory_markdown());
        }
        "--dump-retry-matrix" => emit(crate::control::retry_matrix::retry_matrix_markdown()),
        "--dump-hook-registry" => emit(crate::hooks::registry()),
        "--dump-ui-behaviour-matrix" => emit(Ok::<_, std::convert::Infallible>(
            quantick_shell_runtime::control_hosting::docs::ui_behaviour_matrix_markdown(),
        )),
        "--version" => emit(Ok::<_, std::convert::Infallible>(format!(
            "quantick-app {} {}\n",
            env!("CARGO_PKG_VERSION"),
            crate::launch::GIT_COMMIT.unwrap_or("unknown")
        ))),
        _ => return false,
    }
    true
}

/// Log a launch input that cannot be used, show it and exit: a bad launch is
/// fatal and surfaced, never silently ignored.
// Intentional process-boot abort when startup configuration or selection is invalid.
#[allow(clippy::exit)]
fn fatal(event_code: &'static str, e: &dyn std::fmt::Display, message: &str) -> ! {
    tracing::error!(target: "quantick::app", event_code, %e, "{message}");
    feed::log_sink::drain_before_exit();
    startup_failure::show(message, e);
    std::process::exit(1);
}

pub(crate) fn run() -> eframe::Result {
    // Before tracing, before the config read, before the window: a dump is a
    // pure function of the registries and must not depend on a loadable
    // configuration or a usable display.
    if let Some(argument) = std::env::args().nth(1)
        && run_dump_subcommand(&argument)
    {
        return Ok(());
    }

    // The composition root: every launch input is read here, once, before a
    // thread, a window or an owner exists. Configuration is always read;
    // the scenario inputs exist only in a `harness` build.
    let startup = crate::launch::LaunchConfig::capture(|name| std::env::var_os(name));
    quantick_shell_runtime::operator_home::install_at_launch(&startup.env, std::env::var_os);
    // `describe` and `window` are set once the config and the native options
    // exist; a field no harness feature captured stays at its default.
    let mut launch = crate::app::AppLaunch {
        #[cfg(feature = "harness")]
        scenario: crate::hooks::capture_scenario(|name| std::env::var_os(name)),
        #[cfg(feature = "harness")]
        toolrail: quantick_ui_model::tool_rail::launch_env::RailLaunch::capture(|name| {
            std::env::var_os(name)
        }),
        #[cfg(feature = "harness")]
        control: crate::app::control_host::ControlLaunch::capture(|name| std::env::var_os(name)),
        #[cfg(feature = "harness")]
        quick_range: crate::surfaces::drawing_chrome::QuickRangeLaunch::capture(|name| {
            std::env::var_os(name)
        }),
        #[cfg(feature = "harness")]
        drawing_chrome:
            quantick_ui_model::drawing_chrome::scenario::launch_env::DrawingChromeLaunch::capture(
                |name| std::env::var_os(name),
            ),
        ..Default::default()
    };
    // `QUANTICK_LOG_FORMAT=json` asks for one JSON object per line.
    feed::log_sink::install_subscriber(
        startup.env.log_format == quantick_stores::launch_env::LogFormat::Json,
        quantick_shell_runtime::paper_home::logs_dir(),
        crate::launch::GIT_COMMIT,
    );

    // Immediately after the subscriber exists, so a mistyped hook is the first
    // thing the run says rather than something inferred later from a surface
    // that never opened — and before any store is read or written, because a
    // hook this build does not read turns the session's saving off (DS7).
    let environment: Vec<String> = std::env::vars_os()
        .filter_map(|(name, _)| name.into_string().ok())
        .collect();
    let unknown = crate::hooks::unknown_hooks(
        environment.iter().map(String::as_str),
        &crate::hooks::declared_names(),
    );
    if let Some(reason) = quantick_workspace::write_refusal::WritesRefused::of(unknown) {
        quantick_workspace::write_refusal::refuse_writes(reason);
    }

    // Feed and asset are configuration, not constants. A malformed external
    // config is fatal and surfaced, never silently ignored.
    let (mut config, source, describe) =
        quantick_shell_runtime::strategy_describe::Worker::load_config(
            startup.env.config_path.as_deref(),
            &crate::store_home::path(quantick_stores::symbols_file::SYMBOLS_FILE),
            |name| std::env::var(name).ok(),
        )
        .unwrap_or_else(|e| {
            fatal(
                "CONFIG_ERROR",
                &e,
                "cannot load configuration; fix it or unset QUANTICK_CONFIG",
            )
        });
    // Before the first store is read: bring a cockpit left in this launch
    // directory into the durable home, once (see `store_home`).
    crate::store_home::consolidate_once();
    feed::plugin::configure_installed_plugins(
        config.load_installed_plugins_from_home(crate::store_home::home()),
    );
    if let Err(e) = startup.env.apply_selection(&mut config) {
        fatal(
            "STARTUP_SELECTION_ERROR",
            &e,
            "cannot apply startup feed/symbol selection; fix or unset QUANTICK_DEFAULT_FEED and QUANTICK_DEFAULT_SYMBOL",
        );
    }
    feed::configure_launch(startup.env.book_depth.as_deref(), config.idle_timeouts());

    // The saved workspace decides the market this window spawns, because a
    // feed is started here and handed to the app already streaming; an env
    // var naming the market wins for this one run.
    let saved = quantick_stores::ui_state::load(&crate::store_home::path(
        quantick_stores::ui_state::UI_STATE_FILE,
    ));
    let names_market = startup.env.names_market();
    let opening = quantick_stores::ui_state::plan_opening(
        saved,
        &mut config,
        names_market,
        crate::pane::clamp_pane_fraction,
    )
    .unwrap_or_else(|e| fatal("STARTUP_SELECTION_ERROR", &e, "unknown startup feed"));

    tracing::info!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "APP_STARTING",
        config_source = %source,
        feed = %opening.feed,
        symbol = %opening.symbol,
        provider = ?opening.provider,
        "starting quantick"
    );

    let (mt, shelf) = (
        &config.metatrader,
        quantick_shell_runtime::paper_home::shelf_dir(),
    );
    let plugin = config.plugin_id_of(&opening.feed);
    let feed = feed::spawn_for_feed(opening.provider, plugin, &opening.symbol, mt, shelf);

    let options = startup.native_options(opening.workspace.window);
    launch.describe = describe;
    #[cfg(feature = "harness")]
    {
        launch.window = startup.window.into_window_state();
    }
    launch.control_access = crate::control::launch_access(launch.describe.available());
    let control_access = startup.env.control_access;
    let ran = eframe::run_native(
        "quantick",
        options,
        Box::new(move |cc| {
            // Chrome glyphs come from the bundled Phosphor icon font; the
            // design tokens point egui's own widgets at the chrome palette.
            // Both are installed once, before the first frame.
            crate::theme::install_fonts(&cc.egui_ctx);
            crate::theme::apply(&cc.egui_ctx);
            let mut app = crate::app::QuantickApp::new_with_workspace(
                config,
                opening.feed,
                opening.symbol,
                opening.spec,
                feed,
                opening.workspace,
                launch,
            );
            // The window itself, which only this closure is handed: the app
            // measures its real client area through it (see
            // `quantick_platform::ClientProbe`).
            app.attach_surface(cc);
            // Agent access the launch asked for. Enabling answers nothing:
            // only the frame's gateway service serves requests.
            if let Some(access) = crate::app::GatewayPort::gateway_slot(&mut app) {
                access.open_at_launch(control_access, crate::control::repaint(&cc.egui_ctx));
            }
            Ok(Box::new(app))
        }),
    );
    // `main` returns the error, which prints it to stderr and exits with 1.
    if let Err(error) = &ran {
        let message = "the quantick window could not open, or stopped with an error";
        tracing::error!(target: "quantick::app", event_code = "WINDOW_FAILED", %error, "{message}");
        feed::log_sink::drain_before_exit();
        startup_failure::show(message, error);
    } else {
        feed::log_sink::drain_before_exit();
    }
    ran
}
