//! Entrypoint for the `orbyn-computer-use` helper binary.
//!
//! Accepts `--socket <path>`, `--token-file <path>`, `--parent-pid <pid>`, and `--headless`.
//! On macOS (when not `--headless`), runs `NSApplication` with
//! `NSApplicationActivationPolicy::Accessory` (`LSUIElement`) on the main thread while serving
//! the Tokio UDS RPC loop on a background thread.

use std::path::PathBuf;
use std::process::ExitCode;

#[cfg(unix)]
use std::sync::Arc;

#[cfg(unix)]
use orbyn_computer_helper::{
    HelperSafetyController, HelperServer, HelperServerConfig, PlatformPermissionBackend,
    read_token_file,
};

#[derive(Debug)]
#[cfg_attr(not(unix), allow(dead_code))]
struct CliArgs {
    socket: PathBuf,
    token_file: PathBuf,
    parent_pid: Option<u32>,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    headless: bool,
}

fn parse_args() -> Result<Option<CliArgs>, String> {
    let mut args = std::env::args().skip(1);
    let mut socket: Option<PathBuf> = None;
    let mut token_file: Option<PathBuf> = None;
    let mut parent_pid: Option<u32> = None;
    let mut headless = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--socket" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--socket requires a path argument".to_owned())?;
                socket = Some(PathBuf::from(value));
            }
            "--token-file" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--token-file requires a path argument".to_owned())?;
                token_file = Some(PathBuf::from(value));
            }
            "--parent-pid" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--parent-pid requires a numeric PID".to_owned())?;
                let pid = value
                    .parse::<u32>()
                    .map_err(|_| format!("invalid --parent-pid value: {value}"))?;
                if pid == 0 {
                    return Err("--parent-pid must be greater than 0".to_owned());
                }
                parent_pid = Some(pid);
            }
            "--headless" => {
                headless = true;
            }
            "-h" | "--help" => {
                return Ok(None);
            }
            other => {
                return Err(format!("unknown argument: {other}"));
            }
        }
    }

    let socket = socket.ok_or_else(|| "missing required --socket <path>".to_owned())?;
    let token_file = token_file.ok_or_else(|| "missing required --token-file <path>".to_owned())?;
    Ok(Some(CliArgs {
        socket,
        token_file,
        parent_pid,
        headless,
    }))
}

fn usage() {
    eprintln!(
        "Usage: orbyn-computer-use --self-check\n       orbyn-computer-use --socket <path> --token-file <path> [--parent-pid <pid>] [--headless]"
    );
}

fn init_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init();
}

#[cfg(unix)]
fn build_server(args: &CliArgs) -> Result<HelperServer, String> {
    let token = read_token_file(&args.token_file).map_err(|err| {
        format!(
            "failed to read helper token file {}: {err}",
            args.token_file.display()
        )
    })?;
    let mut config = HelperServerConfig::new(&args.socket, token);
    config.parent_pid = args.parent_pid;

    let driver: Arc<dyn orbyn_computer::DesktopDriver> = Arc::from(orbyn_computer::native_driver());
    let permissions = Arc::new(PlatformPermissionBackend::new(Arc::clone(&driver)));
    let safety = Arc::new(HelperSafetyController::for_service(args.parent_pid));
    Ok(HelperServer::new(config, driver, permissions, safety))
}

#[cfg(unix)]
async fn wait_for_termination_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut sigterm = signal(SignalKind::terminate()).ok();
        let ctrl_c = tokio::signal::ctrl_c();
        match sigterm.as_mut() {
            Some(term) => {
                tokio::select! {
                    _ = ctrl_c => {}
                    _ = term.recv() => {}
                }
            }
            None => {
                let _ = ctrl_c.await;
            }
        }
    }
}

#[cfg(unix)]
async fn run_until_exit_or_signal(handle: orbyn_computer_helper::HelperServerHandle) {
    let shutdown_tx = handle.shutdown_trigger();
    let signal_task = tokio::spawn(async move {
        wait_for_termination_signal().await;
        tracing::info!("received termination signal; shutting down helper");
        let _ = shutdown_tx.send(true);
    });
    handle.wait().await;
    signal_task.abort();
}

#[cfg(unix)]
fn run_headless(args: CliArgs) -> ExitCode {
    #[cfg(target_os = "macos")]
    {
        // Populate the keyboard layout cache on the main thread before Tokio workers start.
        let _ = orbyn_computer::macos::keymap::refresh_keyboard_layout_cache();
    }

    let server = match build_server(&args) {
        Ok(server) => server,
        Err(err) => {
            eprintln!("orbyn-computer-use: {err}");
            return ExitCode::FAILURE;
        }
    };

    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(err) => {
            eprintln!("orbyn-computer-use: failed to start Tokio runtime: {err}");
            return ExitCode::FAILURE;
        }
    };

    rt.block_on(async move {
        let handle = match server.bind_and_spawn() {
            Ok(handle) => handle,
            Err(err) => {
                eprintln!("orbyn-computer-use: failed to bind helper socket: {err}");
                return ExitCode::FAILURE;
            }
        };

        tracing::info!(
            socket = %handle.socket_path().display(),
            "orbyn-computer-use helper listening (headless)"
        );
        run_until_exit_or_signal(handle).await;
        ExitCode::SUCCESS
    })
}

#[cfg(target_os = "macos")]
mod macos_app {
    use std::ffi::c_void;
    use std::process::ExitCode;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;

    use objc2::MainThreadMarker;
    use objc2_app_kit::{
        NSApplication, NSApplicationActivationPolicy, NSEvent, NSEventModifierFlags, NSEventType,
    };
    use objc2_foundation::NSPoint;

    use super::{CliArgs, build_server, run_until_exit_or_signal};

    static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);

    type CFRunLoopRef = *mut c_void;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRunLoopGetMain() -> CFRunLoopRef;
        fn CFRunLoopStop(rl: CFRunLoopRef);
        fn CFRunLoopWakeUp(rl: CFRunLoopRef);
    }

    unsafe extern "C" {
        static _dispatch_main_q: c_void;
        fn dispatch_async_f(
            queue: *const c_void,
            context: *mut c_void,
            work: unsafe extern "C" fn(*mut c_void),
        );
    }

    unsafe extern "C" fn stop_app_on_main(_ctx: *mut c_void) {
        STOP_REQUESTED.store(true, Ordering::Release);
        if let Some(mtm) = MainThreadMarker::new() {
            let app = NSApplication::sharedApplication(mtm);
            app.stop(None);
            // Post a synthetic ApplicationDefined event so an idle `NSApplication::run()`
            // immediately dequeues an event and observes the stop flag.
            if let Some(event) =
                NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
                    NSEventType::ApplicationDefined,
                    NSPoint::new(0.0, 0.0),
                    NSEventModifierFlags::empty(),
                    0.0,
                    0,
                    None,
                    0,
                    0,
                    0,
                )
            {
                app.postEvent_atStart(&event, true);
            }
        }
        // SAFETY: stops and wakes the main CFRunLoop as a fallback alongside the posted NSEvent.
        unsafe {
            let rl = CFRunLoopGetMain();
            CFRunLoopStop(rl);
            CFRunLoopWakeUp(rl);
        }
    }

    fn request_main_loop_stop() {
        STOP_REQUESTED.store(true, Ordering::Release);
        // SAFETY: `_dispatch_main_q` is the global macOS main GCD queue and `stop_app_on_main`
        // ignores its null context pointer.
        unsafe {
            dispatch_async_f(&_dispatch_main_q, std::ptr::null_mut(), stop_app_on_main);
        }
    }

    pub fn run_with_appkit(args: CliArgs) -> ExitCode {
        STOP_REQUESTED.store(false, Ordering::Release);
        let Some(mtm) = MainThreadMarker::new() else {
            eprintln!("orbyn-computer-use: macOS AppKit mode must run on the main thread");
            return ExitCode::FAILURE;
        };

        let server = match build_server(&args) {
            Ok(server) => server,
            Err(err) => {
                eprintln!("orbyn-computer-use: {err}");
                return ExitCode::FAILURE;
            }
        };

        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        // Populate the Carbon keyboard layout cache on the main thread and keep it synced on the
        // main run loop so Tokio worker threads never invoke HIToolbox `TISCopyCurrent*` APIs.
        let _ = orbyn_computer::macos::keymap::install_keyboard_layout_observer();

        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);
        let worker = std::thread::spawn(move || {
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(err) => {
                    let _ = ready_tx.send(Err(format!("failed to start Tokio runtime: {err}")));
                    return;
                }
            };

            rt.block_on(async move {
                let handle = match server.bind_and_spawn() {
                    Ok(handle) => handle,
                    Err(err) => {
                        let _ = ready_tx.send(Err(format!("failed to bind helper socket: {err}")));
                        return;
                    }
                };
                tracing::info!(
                    socket = %handle.socket_path().display(),
                    "orbyn-computer-use helper listening (AppKit accessory)"
                );
                let _ = ready_tx.send(Ok(()));
                run_until_exit_or_signal(handle).await;
            });

            request_main_loop_stop();
        });

        match ready_rx.recv() {
            Ok(Ok(())) => {}
            Ok(Err(err)) => {
                eprintln!("orbyn-computer-use: {err}");
                let _ = worker.join();
                return ExitCode::FAILURE;
            }
            Err(_) => {
                eprintln!("orbyn-computer-use: helper server thread exited during startup");
                let _ = worker.join();
                return ExitCode::FAILURE;
            }
        }

        if !STOP_REQUESTED.load(Ordering::Acquire) {
            app.run();
        }
        let _ = worker.join();
        ExitCode::SUCCESS
    }
}

/// Reports preflight checks only. Never starts monitoring, captures a frame,
/// opens a settings pane or creates the authenticated service.
fn self_check() -> ExitCode {
    use orbyn_computer_helper::{PermissionBackend, PlatformPermissionBackend};
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread().build() else {
        eprintln!("Unable to start the permission probe");
        return ExitCode::FAILURE;
    };
    let permissions =
        PlatformPermissionBackend::new(std::sync::Arc::from(orbyn_computer::native_driver()));
    let status = runtime.block_on(permissions.status());
    println!(
        "{}",
        serde_json::json!({
            "protocol_version": orbyn_computer::HELPER_PROTOCOL_VERSION,
            "permissions": status,
            "takeover": {
                "monitoring": false,
                "native_hook_supported": cfg!(target_os = "macos"),
                "pointer_threshold_px": orbyn_computer_helper::POINTER_TAKEOVER_THRESHOLD_PX,
                "double_escape_ms": orbyn_computer_helper::DOUBLE_ESC_WINDOW_MS,
            }
        })
    );
    ExitCode::SUCCESS
}

#[cfg(any(target_os = "macos", test))]
const HOST_APP_NAME: &str = "Orbyn Engineering.app";
#[cfg(any(target_os = "macos", test))]
const HOST_BUNDLE_ID: &str = "com.kinqsradio.orbyn.engineering";

/// Builds the ordered `/usr/bin/open` argument lists to launch the host app
/// when the helper is double-clicked in Finder with no CLI arguments.
///
/// Checks an enclosing `Orbyn Engineering.app` (if the helper lives inside it),
/// `/Applications/Orbyn Engineering.app`, and `~/Applications/Orbyn Engineering.app`,
/// keeping only paths that exist, and always appends `-b <bundle-id>` as a
/// LaunchServices fallback for relocated installs.
#[cfg(any(target_os = "macos", test))]
fn host_open_arg_candidates(
    current_exe: Option<&std::path::Path>,
    home_dir: Option<&std::path::Path>,
    exists: impl Fn(&std::path::Path) -> bool,
) -> Vec<Vec<std::ffi::OsString>> {
    use std::ffi::OsString;
    use std::path::Path;

    let mut path_candidates: Vec<PathBuf> = Vec::new();
    if let Some(exe) = current_exe
        && let Some(enclosing_app) = exe.ancestors().find(|ancestor| {
            ancestor
                .file_name()
                .is_some_and(|name| name == HOST_APP_NAME)
        })
    {
        path_candidates.push(enclosing_app.to_path_buf());
    }
    path_candidates.push(Path::new("/Applications").join(HOST_APP_NAME));
    if let Some(home) = home_dir.filter(|home| home.is_absolute()) {
        path_candidates.push(home.join("Applications").join(HOST_APP_NAME));
    }

    let mut commands: Vec<Vec<OsString>> = Vec::new();
    let mut seen: Vec<PathBuf> = Vec::new();
    for path in path_candidates {
        if seen.contains(&path) {
            continue;
        }
        seen.push(path.clone());
        if exists(&path) {
            commands.push(vec![path.into_os_string()]);
        }
    }
    commands.push(vec![OsString::from("-b"), OsString::from(HOST_BUNDLE_ID)]);
    commands
}

#[cfg(target_os = "macos")]
fn open_host_app() -> ExitCode {
    let current_exe = std::env::current_exe().ok();
    let home_dir = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute());
    let candidates =
        host_open_arg_candidates(current_exe.as_deref(), home_dir.as_deref(), |path| {
            path.exists()
        });
    for args in candidates {
        let mut command = std::process::Command::new("/usr/bin/open");
        orbyn_host::child_env::for_tool(&mut command);
        if command
            .args(&args)
            .status()
            .is_ok_and(|status| status.success())
        {
            return ExitCode::SUCCESS;
        }
    }
    ExitCode::FAILURE
}

fn main() -> ExitCode {
    let mut cli = std::env::args_os().skip(1);
    match (cli.next(), cli.next()) {
        (Some(flag), None) if flag == "--self-check" => return self_check(),
        #[cfg(target_os = "macos")]
        (None, None) => {
            // Finder is a shortcut to the host, never an unauthenticated session.
            return open_host_app();
        }
        _ => {}
    }
    init_tracing();
    let args = match parse_args() {
        Ok(Some(args)) => args,
        Ok(None) => {
            usage();
            return ExitCode::SUCCESS;
        }
        Err(err) => {
            eprintln!("orbyn-computer-use: {err}");
            usage();
            return ExitCode::FAILURE;
        }
    };

    #[cfg(not(unix))]
    {
        let _ = args;
        eprintln!("orbyn-computer-use: Unix domain socket helper is only supported on Unix");
        ExitCode::FAILURE
    }

    #[cfg(unix)]
    {
        #[cfg(target_os = "macos")]
        if !args.headless {
            return macos_app::run_with_appkit(args);
        }

        run_headless(args)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::path::Path;

    fn as_strings(candidates: Vec<Vec<OsString>>) -> Vec<Vec<String>> {
        candidates
            .into_iter()
            .map(|args| {
                args.into_iter()
                    .map(|arg| arg.to_string_lossy().into_owned())
                    .collect()
            })
            .collect()
    }

    #[test]
    fn host_open_candidates_fall_back_to_bundle_id_when_no_app_path_exists() {
        let candidates = host_open_arg_candidates(
            Some(Path::new("/usr/local/bin/orbyn-computer-use")),
            Some(Path::new("/Users/tester")),
            |_| false,
        );
        assert_eq!(
            as_strings(candidates),
            vec![vec!["-b".to_owned(), HOST_BUNDLE_ID.to_owned()]]
        );
    }

    #[test]
    fn host_open_candidates_deduplicate_enclosing_applications_bundle_and_keep_fallback() {
        let apps_bundle = Path::new("/Applications").join(HOST_APP_NAME);
        let exe = apps_bundle
            .join("Contents")
            .join("Helpers")
            .join("Orbyn Computer Use.app")
            .join("Contents")
            .join("MacOS")
            .join("orbyn-computer-use");
        let candidates =
            host_open_arg_candidates(Some(&exe), Some(Path::new("/Users/tester")), |path| {
                path == apps_bundle
            });
        assert_eq!(
            as_strings(candidates),
            vec![
                vec![apps_bundle.to_string_lossy().into_owned()],
                vec!["-b".to_owned(), HOST_BUNDLE_ID.to_owned()],
            ]
        );
    }

    #[test]
    fn host_open_candidates_prefer_relocated_enclosing_bundle_and_user_applications() {
        let relocated_bundle = Path::new("/Volumes/Dev").join(HOST_APP_NAME);
        let exe = relocated_bundle
            .join("Contents")
            .join("MacOS")
            .join("orbyn-computer-use");
        let home = std::env::temp_dir().join("orbyn-helper-home");
        let user_app = home.join("Applications").join(HOST_APP_NAME);
        let candidates = host_open_arg_candidates(Some(&exe), Some(&home), |path| {
            path == relocated_bundle || path == user_app
        });
        assert_eq!(
            as_strings(candidates),
            vec![
                vec![relocated_bundle.to_string_lossy().into_owned()],
                vec![user_app.to_string_lossy().into_owned()],
                vec!["-b".to_owned(), HOST_BUNDLE_ID.to_owned()],
            ]
        );
    }

    #[test]
    fn host_open_candidates_ignore_non_absolute_home_dir() {
        let candidates =
            host_open_arg_candidates(None, Some(Path::new("-bad-relative-home")), |_| true);
        let apps_bundle = Path::new("/Applications").join(HOST_APP_NAME);
        assert_eq!(
            as_strings(candidates),
            vec![
                vec![apps_bundle.to_string_lossy().into_owned()],
                vec!["-b".to_owned(), HOST_BUNDLE_ID.to_owned()],
            ]
        );
    }
}
