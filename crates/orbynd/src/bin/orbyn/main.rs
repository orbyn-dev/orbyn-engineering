//! `orbyn`: the command line. API commands go to a running service through
//! the same API as the UI, so there is one owner of every rule. It finds the service
//! through `service.json` in the data folder, which the service writes at start, and
//! removes at exit.

#[path = "../../cli/app.rs"]
mod cli_app;
#[path = "../../cli/bridge.rs"]
mod cli_bridge;
#[path = "../../cli/service.rs"]
mod cli_service;
#[cfg(windows)]
#[path = "../../cli/stdio.rs"]
mod cli_stdio;
#[path = "../../cli/trace.rs"]
mod cli_trace;
#[path = "../../cli/triage.rs"]
mod cli_triage;

mod client;
mod commands;
mod launch;
mod service_cmd;
mod update;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use clap::{Args, Parser, Subcommand};

use client::{Failure, Outcome, Service, WAIT_POLL, data_dir, usage};
use commands::{doctor, project_command, status, theme_command, thread_command};
use launch::{inside_git_repo, open, project_for, run_service, start};
use service_cmd::{service_command, uninstall};
use update::{Wanted, update};

#[derive(Parser)]
#[command(
    name = "orbyn",
    version,
    about = "Orbyn Engineering from the command line"
)]
struct Cli {
    /// The service's data folder. `ORBYN_DATA_DIR` sets it too.
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,
    /// Print JSON instead of text.
    #[arg(long, global = true)]
    json: bool,
    /// With no command, start the service and open it, on this folder if named.
    path: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Investigate a local Orbyn problem in a fresh native agent terminal.
    Triage {
        /// Agent to use; ask when both are available in a terminal.
        #[arg(long, value_enum)]
        agent: Option<TriageAgent>,
        /// Model passed literally to the native agent.
        #[arg(long)]
        model: Option<String>,
    },
    /// Start the service in the background if it is not running, and open it.
    Start {
        /// A folder to open, registered first if it is new. It starts untrusted.
        path: Option<PathBuf>,
        /// Start, and leave the browser alone.
        #[arg(long)]
        no_open: bool,
    },
    /// Open the desktop app, on a folder if named. With no folder, the current
    /// folder is used only inside a Git repository with a running service;
    /// otherwise the bare link opens.
    App {
        /// A folder to open, registered first if it is new. It starts untrusted.
        path: Option<PathBuf>,
    },
    /// Run the service from this user's login, with no terminal.
    #[command(subcommand)]
    Service(ServiceCommand),
    /// Manage Orbyn's headless browser on this host.
    #[command(subcommand)]
    Browser(BrowserCommand),
    /// Run the service in this terminal, with `orbynd serve`'s options.
    Serve {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Whether a service is running, and what it is doing.
    Status,
    /// Check the database, and with `--fix` reclaim its free space.
    Doctor {
        #[arg(long)]
        fix: bool,
        /// Say what `--fix` would do. This is what a bare `doctor` does too.
        #[arg(long, conflicts_with = "fix")]
        dry_run: bool,
    },
    #[command(subcommand)]
    Thread(ThreadCommand),
    #[command(subcommand)]
    Project(ProjectCommand),
    #[command(subcommand)]
    Theme(ThemeCommand),
    /// Inspect the local server trace file.
    #[command(subcommand)]
    Trace(TraceCommand),
    /// Check for a new release, and install the latest through the desktop app.
    Update {
        /// Only report what is available. Change nothing.
        #[arg(long)]
        check: bool,
        /// Install this exact release. Only the latest release can be installed.
        #[arg(long, value_name = "VERSION")]
        version: Option<String>,
        /// A release channel. Only the channel this build was made for is accepted.
        #[arg(long, value_name = "CHANNEL")]
        channel: Option<String>,
        /// Go back to an older release. Refused: the installer only moves forward.
        #[arg(long)]
        downgrade: bool,
    },
    /// Remove the background service, and say how to remove the app. Data stays.
    Uninstall {
        /// Show what would change and change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Relay an ACP agent's stdio MCP to the run endpoint named by `ORBYN_ACP_MCP_ENDPOINT_FILE`.
    #[command(name = "acp-mcp-bridge", hide = true)]
    AcpMcpBridge,
    /// Call one of the run's MCP tools from an ACP agent's terminal.
    #[command(name = "acp-mcp-call", hide = true)]
    AcpMcpCall {
        tool: String,
        arguments_json: String,
    },
    /// Read one Claude session's messages from Claude's own history folder.
    #[command(name = "__claude-history", hide = true)]
    ClaudeHistory {
        method: String,
        session_id: String,
        options: Option<String>,
    },
}

#[derive(Subcommand)]
enum TraceCommand {
    /// Summarize local operation counts, rates and latency.
    Summary {
        /// Count spans that ended in this window, such as 30m or 2h.
        #[arg(long, value_parser = cli_trace::duration)]
        since: Option<Duration>,
        /// Number of span names, busiest first.
        #[arg(long, default_value_t = 25, value_parser = clap::value_parser!(u32).range(1..))]
        limit: u32,
    },
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum TriageAgent {
    Claude,
    Codex,
}

impl From<TriageAgent> for orbyn_core::agents::triage::Agent {
    fn from(agent: TriageAgent) -> Self {
        match agent {
            TriageAgent::Claude => Self::Claude,
            TriageAgent::Codex => Self::Codex,
        }
    }
}

#[derive(Subcommand)]
enum BrowserCommand {
    /// Set up this host for Orbyn's browser.
    Setup,
}

#[derive(Subcommand)]
enum ServiceCommand {
    /// Install and start it. Run again to repair one.
    Install {
        /// Show what would change and change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Stop it and remove it from login. Threads and settings stay.
    Uninstall {
        #[arg(long)]
        dry_run: bool,
    },
    Restart,
    /// What this OS's service manager says.
    Status,
    /// What the service manager starts: `orbynd`, with `service.env` applied.
    #[command(hide = true)]
    Run,
}

#[derive(Subcommand)]
enum ThreadCommand {
    /// Threads, newest activity first.
    List {
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        archived: bool,
    },
    /// Start a thread with a first message.
    Start(StartArgs),
    /// Queue a message on a thread.
    Send {
        thread: String,
        prompt: String,
        /// Stay until the run ends, and fail if it did not complete.
        #[arg(long)]
        wait: bool,
    },
    /// A thread and its messages.
    Show {
        thread: String,
        /// Stay until the run ends first.
        #[arg(long)]
        wait: bool,
        #[arg(long, default_value_t = 200)]
        limit: usize,
    },
}

#[derive(Args)]
struct StartArgs {
    prompt: String,
    /// A project id. Absent starts in a new scratch folder.
    #[arg(long)]
    project: Option<String>,
    #[arg(long, default_value = "claude")]
    engine: String,
    #[arg(long)]
    title: Option<String>,
    #[arg(long)]
    wait: bool,
}

#[derive(Subcommand)]
enum ProjectCommand {
    List,
    /// Register a folder where it is. It starts untrusted.
    Add {
        path: PathBuf,
    },
    /// Unregister a project and delete its threads. The folder stays.
    Remove {
        project: String,
    },
    /// Change the name shown. The folder stays.
    Rename {
        project: String,
        name: String,
    },
}

#[derive(Subcommand)]
enum ThemeCommand {
    Show,
    Set { name: String },
    Clear,
}

async fn run(cli: Cli) -> Outcome<()> {
    let Some(command) = &cli.command else {
        let path = cli.path.as_deref();
        if path.is_some_and(|path| !path.is_dir()) {
            return Err(Failure::new(format!(
                "{} is neither a command nor a folder. See `orbyn help`.",
                path.unwrap_or(Path::new("")).display()
            )));
        }
        return start(&cli, path, false).await;
    };
    match command {
        Command::Trace(TraceCommand::Summary { since, limit }) => {
            return cli_trace::summary(&data_dir(&cli)?, *since, *limit, cli.json)
                .map_err(Failure::new);
        }
        Command::Start { path, no_open } => return start(&cli, path.as_deref(), *no_open).await,
        Command::App { path } => return cli_app::open_app(&cli, path.as_deref()).await,
        Command::Service(service) => return service_command(&cli, service),
        Command::Browser(BrowserCommand::Setup) => {
            if !cfg!(any(target_os = "macos", windows)) {
                return Err(Failure::new(
                    "Browser setup is not supported on this platform.",
                ));
            }
            println!("Nothing to set up: Orbyn's browser runs as is on this system.");
            return Ok(());
        }
        Command::Serve { args } => return run_service(args, cli.data_dir.as_deref()),
        Command::Status => return status(&cli).await,
        Command::Doctor { fix, .. } => return doctor(&cli, *fix).await,
        Command::Update {
            check,
            version,
            channel,
            downgrade,
        } => {
            let wanted = Wanted {
                check: *check,
                version: version.as_deref(),
                channel: channel.as_deref(),
                downgrade: *downgrade,
            };
            return update(&cli, &wanted).await;
        }
        Command::Uninstall { dry_run } => return uninstall(&cli, *dry_run).await,
        Command::AcpMcpBridge => return cli_bridge::acp_mcp_bridge().await,
        Command::AcpMcpCall {
            tool,
            arguments_json,
        } => return cli_bridge::acp_mcp_call(tool, arguments_json).await,
        Command::ClaudeHistory {
            method,
            session_id,
            options,
        } => return cli_bridge::claude_history(method, session_id, options.as_deref()),
        _ => {}
    }
    let service = Service::find(&data_dir(&cli)?)?;
    let json_output = cli.json;
    match cli.command {
        Some(Command::Thread(command)) => thread_command(&service, command, json_output).await,
        Some(Command::Project(command)) => project_command(&service, command, json_output).await,
        Some(Command::Theme(command)) => theme_command(&service, command, json_output).await,
        _ => Ok(()),
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if let Some(Command::Triage { agent, model }) = &cli.command {
        let result = data_dir(&cli).and_then(|data| {
            cli_triage::run(&data, agent.map(Into::into), model.as_deref()).map_err(Failure::new)
        });
        return match result {
            Ok(code) => {
                // The foreground child is reaped and its launcher resources have
                // dropped. No async runtime/service was started on this path.
                // ExitCode's stable u8 constructor would truncate Windows status.
                drop(cli);
                std::process::exit(code)
            }
            Err(failure) => {
                eprintln!("{}", failure.message);
                ExitCode::from(failure.code)
            }
        };
    }
    match run_command(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            eprintln!("{}", failure.message);
            ExitCode::from(failure.code)
        }
    }
}

#[tokio::main]
async fn run_command(cli: Cli) -> Outcome<()> {
    run(cli).await
}

#[cfg(test)]
mod tests;
