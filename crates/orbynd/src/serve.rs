use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

#[cfg(debug_assertions)]
use crate::config_env::env_flag;
use crate::core_config::core_config;
use crate::http;
use crate::http::AppState;
use crate::http::access::Access;
use crate::routes;
use clap::Args;
use orbyn_core::crew::ShellBrowserHost;
use orbyn_core::util::{random_token, sha256_hex};
use orbyn_core::{Core, CoreError};
use serde_json::json;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

const REMOTE_KEY_SETTING: &str = "remote_key_sha256";
/// Where the `orbyn` command finds this service.
const SERVICE_FILE: &str = "service.json";
const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

#[derive(Args)]
pub(crate) struct ServeArgs {
    /// Port to bind; 0 picks a free one.
    #[arg(long, default_value_t = 0)]
    pub(crate) port: u16,
    #[arg(long)]
    pub(crate) data_dir: Option<PathBuf>,
    #[arg(long)]
    pub(crate) ui_dir: Option<PathBuf>,
    /// Replaced by the managed workspace. Accepted and ignored so older shells
    /// that still pass it keep starting.
    #[arg(long, hide = true)]
    pub(crate) skills_dir: Option<PathBuf>,
    /// Release manifest to compare against when no desktop shell is attached.
    #[arg(long, env = "ORBYN_UPDATE_MANIFEST")]
    pub(crate) update_manifest: Option<String>,
    /// Where the clone that replaces the shipped snapshot comes from.
    #[arg(long, env = "ORBYN_WORKSPACE_URL")]
    pub(crate) workspace_url: Option<String>,
    /// The folder holding the library snapshot that ships with the app.
    #[arg(long, env = "ORBYN_LIBRARY_BUNDLE")]
    pub(crate) library_bundle: Option<PathBuf>,
    /// Bind every interface. Requires `--tls-terminated`.
    #[arg(long)]
    pub(crate) remote: bool,
    /// Asserts that Tailscale, SSH or a proxy provides transport security.
    #[arg(long)]
    pub(crate) tls_terminated: bool,
    /// An extra accepted `Host` value. Repeatable.
    #[arg(long = "allowed-host")]
    pub(crate) allowed_hosts: Vec<String>,
    /// Exit when stdin closes, so a parent shell cannot orphan this service.
    #[arg(long)]
    pub(crate) parent_stdin: bool,
    /// Debug builds only: point the optional agent-device install at a local listener.
    #[cfg(debug_assertions)]
    #[arg(long, hide = true)]
    pub(crate) dev_agent_device_install_url: Option<String>,
}

/// Returns the stored key digest, creating a key on first remote start. The key
/// itself is shown once and never stored.
fn remote_key(core: &Core) -> Result<(String, Option<String>), CoreError> {
    if let Some(digest) = core.setting(REMOTE_KEY_SETTING)? {
        return Ok((digest, None));
    }
    let key = random_token()?;
    let digest = sha256_hex(key.as_bytes());
    core.set_setting(REMOTE_KEY_SETTING, &digest)?;
    Ok((digest, Some(key)))
}

/// Reads newline JSON from the desktop shell. EOF means the shell is gone.
fn read_parent(core: Arc<Core>, closed: oneshot::Sender<()>) {
    use std::io::BufRead;
    // A plain thread: tokio's stdin would hold the runtime open at exit.
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            match line {
                Ok(line) => {
                    if !core.shell.on_line(&line) && !core.presence_line(&line) {
                        core.updates.on_shell_line(&line);
                    }
                }
                // Not UTF-8 is a bad line, not a closed pipe.
                Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {}
                Err(_) => break,
            }
        }
        let _ = closed.send(());
    });
}

async fn wait_for_stop(
    parent: Option<oneshot::Receiver<()>>,
    stop: CancellationToken,
    termination: impl std::future::Future<Output = ()> + Send,
) {
    let parent = async {
        match parent {
            Some(closed) => {
                let _ = closed.await;
            }
            None => std::future::pending::<()>().await,
        }
    };
    tokio::select! {
        () = parent => {}
        () = termination => {}
    }
    stop.cancel();
}

#[cfg(unix)]
fn termination() -> Result<impl std::future::Future<Output = ()> + Send, String> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut terminate = signal(SignalKind::terminate())
        .map_err(|error| format!("Could not listen for termination: {error}"))?;
    let mut interrupt = signal(SignalKind::interrupt())
        .map_err(|error| format!("Could not listen for interrupts: {error}"))?;
    Ok(async move {
        tokio::select! {
            _ = terminate.recv() => {}
            _ = interrupt.recv() => {}
        }
    })
}

#[cfg(windows)]
fn termination() -> Result<impl std::future::Future<Output = ()> + Send, String> {
    let mut interrupt = tokio::signal::windows::ctrl_c()
        .map_err(|error| format!("Could not listen for interrupts: {error}"))?;
    Ok(async move {
        let _ = interrupt.recv().await;
    })
}

pub(crate) async fn serve(args: ServeArgs) -> Result<(), String> {
    if args.remote && !args.tls_terminated {
        return Err(
            "--remote needs --tls-terminated: confirm that Tailscale, SSH or a proxy secures the connection."
                .into(),
        );
    }
    let ip = if args.remote {
        Ipv4Addr::UNSPECIFIED
    } else {
        Ipv4Addr::LOCALHOST
    };
    let listener = TcpListener::bind(SocketAddr::from((ip, args.port)))
        .await
        .map_err(|error| format!("Could not bind port {}: {error}", args.port))?;
    let port = listener
        .local_addr()
        .map_err(|error| error.to_string())?
        .port();
    let base_url = format!("http://127.0.0.1:{port}");
    let config = core_config(&args, base_url.clone())?;
    // The login shell can take its time; ask it once without holding up start-up.
    std::thread::spawn(orbyn_core::host::child_env::warm_login_path);
    let core = Arc::new(Core::open(config).map_err(|error| error.to_string())?);
    core.mcp.bind_host(&core);
    core.engines.bind_host_core(&core);
    core.set_crew_engine_approvers();
    core.resume_persisted_crew_queues();
    orbyn_core::operations::diagnostics::start_sampling();
    core.start_telemetry_export(telemetry_interval()?)
        .map_err(|error| error.to_string())?;
    // Parent EOF and termination own startup too: provisioning may be waiting
    // on a helper before any ready line or service handle exists.
    // Install handlers synchronously before any cancellable provisioning work.
    let termination = termination()?;
    let stop = CancellationToken::new();
    let parent = args.parent_stdin.then(|| {
        let (closed, wait) = oneshot::channel();
        read_parent(core.clone(), closed);
        wait
    });
    tokio::spawn(wait_for_stop(parent, stop.clone(), termination));
    // Cold / first-install provisioning blocks readiness so cancellation cleans staging and
    // callers immediately find a library. Warm workspaces still run fast staging/replacement
    // recovery pre-Ready and defer slow git/link settlement to `settle_warm()` post-Ready.
    let warm_workspace = core.workspace.prepare_warm().unwrap_or_else(|error| {
        tracing::warn!(%error, "warm workspace check failed; running full provision");
        false
    });
    let library = if warm_workspace {
        core.ensure_library_project()
    } else {
        tokio::select! {
            biased;
            () = stop.cancelled() => {
                // Dropping provision first releases its staging and helper owners.
                core.shutdown().await;
                return Ok(());
            }
            result = core.workspace.provision() => result.and_then(|()| core.ensure_library_project()),
        }
    };
    if let Err(error) = library {
        tracing::error!("the skills library is not in place: {error}");
    }
    if stop.is_cancelled() {
        core.shutdown().await;
        return Ok(());
    }
    let token = random_token().map_err(|error| error.to_string())?;
    let (key_digest, new_key) = if args.remote {
        let (digest, key) = remote_key(&core).map_err(|error| error.to_string())?;
        (Some(digest), key)
    } else {
        (None, None)
    };
    // The person key exists only when a desktop shell owns this service, and it leaves this function once: on the
    // ready line, to the pipe the shell spawned. Access keeps its digest; nothing writes the key to disk, env, argv,
    // a URL or a log (docs/worker-token-isolation.md).
    let person_key = if args.parent_stdin {
        Some(random_token().map_err(|error| error.to_string())?)
    } else {
        None
    };
    let access = Access::new(&token, args.allowed_hosts.clone(), key_digest)
        .with_person_key(person_key.as_deref());
    #[cfg(debug_assertions)]
    let access = {
        let open = env_flag("ORBYN_DEV_DISABLE_PERSON_KEY");
        if open {
            // Plain stderr, not a tracing event: a warning event is also exported to the logs endpoint a person
            // configured, and a development flag is no record to send there.
            eprintln!(
                "ORBYN_DEV_DISABLE_PERSON_KEY is on: person routes need no key. Development builds only."
            );
        }
        access.with_dev_person_override(open)
    };
    let access = Arc::new(
        access
            .with_desktop(args.parent_stdin)
            .with_refusal_audit({
                let core = core.clone();
                Arc::new(move |refusal: &http::access::PersonRefusal| {
                    core.record_person_route_refusal(
                        &refusal.method,
                        &refusal.route,
                        refusal.field,
                        refusal.caller.as_str(),
                        refusal.code,
                    )
                    .map(|_| ())
                    .map_err(|error| error.to_string())
                })
            })
            // A frame URL carries a capability for one published page instead of the
            // service token, and only core knows which render a token belongs to.
            .with_frames({
                let core = core.clone();
                Arc::new(move |thread: &str, render: &str, token: &str| {
                    core.render_frame_token_matches(thread, render, token)
                })
            }),
    );
    let app = routes::router(AppState::new(
        core.clone(),
        access,
        args.remote,
        args.ui_dir.clone(),
    ));

    // Attach before readiness so the early parent reader cannot drop a reply
    // sent immediately after the shell receives the ready line. Forward later,
    // keeping readiness first on stdout.
    let shell_lines = args.parent_stdin.then(|| {
        let lines = core.updates.attach_shell();
        if let Some(sender) = core.updates.shell_lines() {
            core.shell.attach(sender);
        }
        lines
    });
    // The desktop app's webview is the only browser a page check may use, and only this
    // target has one. Everywhere else no host is registered, so those checks stay
    // `skipped` with their recorded reason instead of erroring.
    if page_host_browser(args.parent_stdin) {
        core.set_browser_host(Some(Arc::new(ShellBrowserHost::new(core.shell.clone()))));
    }
    let mut start = json!({ "url": base_url, "token": token });
    if let Some(key) = new_key {
        start["access_key"] = json!(key);
    }
    if let Some(key) = person_key {
        start["person_key"] = json!(key);
    }
    let handle = core.config.data_dir.join(SERVICE_FILE);
    let found = json!({ "url": base_url, "token": token, "pid": std::process::id() });
    if let Err(error) =
        orbyn_core::util::write_private_atomic(&handle, found.to_string().as_bytes())
    {
        tracing::warn!(%error, "the orbyn command will not find this service");
    }
    if core.start_planner().is_err() {
        tracing::warn!("Planner discovery unavailable");
    }
    println!("{start}");

    // The shell may still hold the overlay's default mode when this service starts with a
    // saved Computer Use mode; tell it once the ready line is out.
    if args.parent_stdin
        && let Ok(config) = core.computer_use_config()
    {
        core.shell.set_overlay_mode(config.mode);
    }

    if let Some(mut lines) = shell_lines {
        // Every line after the first ready line is for the shell.
        tokio::spawn(async move {
            while let Some(line) = lines.recv().await {
                println!("{line}");
            }
        });
    }
    let library_upgrades = {
        let (core, stop) = (core.clone(), stop.clone());
        tokio::spawn(async move {
            if warm_workspace {
                let library = tokio::select! {
                    biased;
                    () = stop.cancelled() => return,
                    result = core.workspace.settle_warm() => result.and_then(|()| core.ensure_library_project()),
                };
                if let Err(error) = library {
                    tracing::error!("the skills library is not in place: {error}");
                }
            }
            core.run_library_upgrades(stop).await;
        })
    };
    let login_path_refresh = {
        let (core, stop) = (core.clone(), stop.clone());
        tokio::spawn(async move {
            tokio::select! {
                biased;
                () = stop.cancelled() => {}
                () = orbyn_core::host::child_env::wait_login_path_ready() => {
                    if orbyn_core::host::child_env::has_login_path() {
                        core.engines.invalidate().await;
                    }
                }
            }
        })
    };
    let checks = {
        let (updates, stop) = (core.updates.clone(), stop.clone());
        tokio::spawn(async move { updates.run_checks(stop).await })
    };
    let lifecycle = {
        let (core, stop) = (core.clone(), stop.clone());
        tokio::spawn(async move { core.run_lifecycle(stop).await })
    };
    let crew_watch = if core.config.crew_preview {
        let (core, watch_stop) = (core.clone(), stop.child_token());
        Some(tokio::spawn(async move {
            core.run_crew_merge_watch(watch_stop).await
        }))
    } else {
        None
    };
    let crew_escape_scan = if core.config.crew_preview {
        let (core, scan_stop) = (core.clone(), stop.child_token());
        Some(tokio::spawn(async move {
            core.run_crew_escape_scan(scan_stop).await
        }))
    } else {
        None
    };
    let crew_background = if core.config.crew_preview
        && core.config.effective_background_watch_interval().is_some()
    {
        let (core, background_stop) = (core.clone(), stop.child_token());
        Some(tokio::spawn(async move {
            core.run_crew_background_listeners(background_stop).await
        }))
    } else {
        None
    };
    if args.parent_stdin {
        let (activity, quit) = (core.clone(), stop.clone());
        tokio::spawn(async move { activity.run_shell_activity(quit).await });
        let (background, quit) = (core.clone(), stop.clone());
        tokio::spawn(async move { background.run_background_refresh(quit).await });
        let (links, quit) = (core.clone(), stop.clone());
        tokio::spawn(async move { links.run_web_links(quit).await });
        // The first usage read would otherwise scan all history while a person waits.
        // Only someone who has opened Usage once pays for the scan at launch.
        let (usage, quit) = (core.clone(), stop.clone());
        if usage
            .setting(routes::usage::USAGE_OPENED)
            .ok()
            .flatten()
            .is_some()
        {
            tokio::spawn(async move {
                tokio::select! {
                    () = tokio::time::sleep(std::time::Duration::from_secs(5)) => {
                        usage.usage.warm(quit.clone()).await;
                    }
                    () = quit.cancelled() => {}
                }
            });
        }
    }
    let shutdown = stop.clone();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(async move { shutdown.cancelled().await })
        .await
    });
    stop.cancelled().await;
    tracing::info!("stopping");
    let _ = lifecycle.await;
    if let Some(watch) = crew_watch {
        match watch.await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!(%error, "Crew watch stopped with an error"),
            Err(error) => tracing::warn!(%error, "Crew watch task did not complete"),
        }
    }
    if let Some(scan) = crew_escape_scan {
        match scan.await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!(%error, "Crew escape scan stopped with an error"),
            Err(error) => tracing::warn!(%error, "Crew escape scan task did not complete"),
        }
    }
    if let Some(background) = crew_background {
        match background.await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                tracing::warn!(%error, "Crew background listeners stopped with an error")
            }
            Err(error) => tracing::warn!(%error, "Crew background listeners task did not complete"),
        }
    }
    checks.abort();
    let _ = checks.await;
    let _ = library_upgrades.await;
    let _ = login_path_refresh.await;
    core.shutdown().await;
    if core.remove_planner_link().is_err() {
        tracing::warn!("Planner discovery cleanup failed");
    }
    let _ = orbyn_core::app::remove_service_handle_if_owned(&handle);
    // Open streams never finish on their own; they end with the process.
    let _ = tokio::time::timeout(SHUTDOWN_GRACE, server).await;
    Ok(())
}

fn telemetry_interval() -> Result<std::time::Duration, String> {
    match std::env::var("ORBYN_TELEMETRY_INTERVAL_MS") {
        Ok(text) => match text.parse::<u64>() {
            Ok(millis) if millis > 0 => Ok(std::time::Duration::from_millis(millis)),
            _ => Err("ORBYN_TELEMETRY_INTERVAL_MS must be a positive number.".to_owned()),
        },
        Err(_) => Ok(orbyn_core::operations::telemetry_export::DEFAULT_INTERVAL),
    }
}

/// Whether this device offers Crew's page checks a browser: the desktop shell is attached to
/// this service and this target carries a capture path. A headless service, CI and the Linux
/// build offer none, so those checks stay `skipped` rather than erroring.
fn page_host_browser(shell_attached: bool) -> bool {
    shell_attached && cfg!(any(windows, target_os = "macos"))
}

#[cfg(test)]
mod page_host_browser_tests {
    use super::page_host_browser;

    #[test]
    fn a_page_check_gets_a_browser_only_from_an_attached_shell_on_a_target_that_has_one() {
        // Started by hand there is no shell to ask, so no host is registered.
        assert!(!page_host_browser(false));
        // Linux registers none even under the shell, so its checks stay `skipped`.
        assert_eq!(
            page_host_browser(true),
            cfg!(any(windows, target_os = "macos"))
        );
    }
}
