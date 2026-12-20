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
    #[cfg(target_os = "linux")]
    if let Some(code) = orbyn_core::host::terminal::browser::helper() {
        return code;
    }
    #[cfg(target_os = "linux")]
    orbyn_core::host::confine::linux::maybe_exec_confined_from_args();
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
