//! `orbynd`: transport and CLI over `orbyn-core`.

mod config_env;
mod core_config;
mod http;
mod recent_events;
mod routes;
mod serve;

use clap::{Parser, Subcommand};
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};

use serve::{ServeArgs, serve};

#[cfg(all(test, debug_assertions))]
use core_config::apply_development_account;
#[cfg(test)]
use core_config::apply_release_account;
#[cfg(test)]
use http::access::Access;

#[derive(Parser)]
#[command(name = "orbynd", version, about = "Orbyn Engineering core service")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Serve the API and UI.
    Serve(ServeArgs),
}

fn main() -> std::process::ExitCode {
    if let Some(code) = orbyn_core::crew::futures::maybe_run_crash_helper_from_args() {
        return code;
    }
    #[cfg(target_os = "linux")]
    if let Some(code) = orbyn_core::host::terminal::browser::helper() {
        return code;
    }
    #[cfg(target_os = "linux")]
    orbyn_core::host::confine::linux::maybe_exec_confined_from_args();
    #[cfg(target_os = "macos")]
    {
        macos::run(run_service)
    }
    #[cfg(not(target_os = "macos"))]
    run_service()
}

fn run_service() -> std::process::ExitCode {
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("Failed to start runtime: {error}");
            return std::process::ExitCode::FAILURE;
        }
    };
    runtime.block_on(async_main())
}

async fn async_main() -> std::process::ExitCode {
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(std::io::stderr)
                .with_filter(
                    EnvFilter::try_from_env("ORBYN_LOG").unwrap_or_else(|_| EnvFilter::new("info")),
                ),
        )
        .with(recent_events::RecentEvents.with_filter(LevelFilter::WARN))
        .init();
    let cli = Cli::parse();
    let outcome = match cli.command {
        Command::Serve(args) => serve(args).await,
    };
    match outcome {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            std::process::ExitCode::FAILURE
        }
    }
}

// AVSpeechSynthesizer delivers its delegate callbacks on the main queue. Keep
// servicing it until the entire runtime has shut down, even without a desktop.
#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::c_void;
    use std::process::ExitCode;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFRunLoopDefaultMode: *const c_void;
        fn CFRunLoopRunInMode(mode: *const c_void, seconds: f64, return_after_source: u8) -> i32;
    }

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
        static _dispatch_main_q: c_void;
        fn dispatch_async_f(
            queue: *const c_void,
            ctx: *mut c_void,
            work: extern "C" fn(*mut c_void),
        );
    }

    static FINISHED: AtomicBool = AtomicBool::new(false);

    extern "C" fn finished_on_main(_: *mut c_void) {
        FINISHED.store(true, Ordering::Release);
    }

    struct WakeMain;

    impl Drop for WakeMain {
        fn drop(&mut self) {
            // Queue a source even on unwind or immediate startup failure. A direct
            // CFRunLoopStop before the main thread enters the loop would be lost.
            // SAFETY: the global dispatch queue lives for the process and the
            // callback takes no borrowed data.
            unsafe {
                dispatch_async_f(
                    &raw const _dispatch_main_q,
                    std::ptr::null_mut(),
                    finished_on_main,
                );
            }
        }
    }

    pub(super) fn run(service: fn() -> ExitCode) -> ExitCode {
        let worker = std::thread::Builder::new()
            .name("orbynd".into())
            .stack_size(8 * 1024 * 1024) // Match the macOS main thread's stack.
            .spawn(move || {
                let _wake = WakeMain;
                service()
            });
        let worker = match worker {
            Ok(worker) => worker,
            Err(error) => {
                eprintln!("Failed to start service thread: {error}");
                return ExitCode::FAILURE;
            }
        };
        while !FINISHED.load(Ordering::Acquire) {
            // SAFETY: main calls this once on the process main thread. Each pool
            // is drained on that same thread after handling a source.
            unsafe {
                let pool = objc_autoreleasePoolPush();
                CFRunLoopRunInMode(kCFRunLoopDefaultMode, f64::MAX, 1);
                objc_autoreleasePoolPop(pool);
            }
        }
        worker
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    }
}
