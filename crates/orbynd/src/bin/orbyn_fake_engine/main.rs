//! A deterministic protocol double. It speaks each engine's wire format over
//! real pipes or sockets so tests exercise real parsing. Frames are written by
//! hand from the Codex 0.166.0 generated schema, Claude Code's stream-json
//! output, ACP v1 and the AG-UI 1.0 schema; none are recorded from live engines.
//!
//! Prompts carry scenario tags:
//! `[approve]`, `[crash-in-approval]`, `[hang]`, `[late]`, `[fail]`,
//! `[unknown-request]`, `[mcp-tools]`, `[question]`, `[auto-compact]`. In the core's own Crew worker
//! prompt, `[crew-worker:<file>:<summary>]` writes, commits and reports a file. With
//! `ORBYN_FAKE_LOSE_SESSION` set, Claude and Codex refuse every resume.
//!
//! The ACP agent answers four launch shapes as its first arguments: `acp`, `--acp`,
//! `--profile acp`, Grok's `--no-auto-update ... agent stdio`, Copilot's `--no-auto-update --acp --stdio` and Droid's `exec --output-format acp`; the launch is recorded as mode `acp` with the arguments as given.
//!
//! Copied under the name `git` (or `git.exe`), it also stands in for Git: `version`
//! answers an old release and every other call runs the real Git named by
//! `ORBYN_FAKE_GIT_REAL`.

use serde_json::json;

mod acp;
mod agui;
mod claude;
mod codex;
mod command_blocks;
mod crew_worker;
mod one_shot;
mod pty;
mod shared;

use acp::acp;
use agui::agui;
use claude::claude;
use codex::codex;
use one_shot::one_shot;
use pty::pty;
use shared::{command, console, probe_service, record_launch, record_pid};

fn main() {
    // Windows resolves a bare `git` to `git.exe` only, so a `.cmd` shim cannot stand in for
    // Git there. A test copies this binary under that name instead, and it answers the way the
    // POSIX shell stand-in does: forwarding every argument and baking none.
    if std::env::current_exe()
        .ok()
        .and_then(|path| {
            path.file_stem()
                .map(|stem| stem.to_string_lossy().to_ascii_lowercase())
        })
        .is_some_and(|stem| stem == "git")
    {
        git_stand_in();
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    record_pid();
    let first = args.first().map(String::as_str).unwrap_or_default();
    match first {
        "api"
            if std::env::var_os("ORBYN_FAKE_GH_STAR_STATE").is_some()
                || std::env::var_os("ORBYN_FAKE_GH_STARS").is_some() =>
        {
            fake_gh(&args);
        }
        "mcp" if args.get(1).map(String::as_str) == Some("list") => {
            record_launch("claude-mcp-list", &args);
            // `claude mcp list` as 2.1.318 prints it.
            let text = std::env::var("ORBYN_FAKE_MCP_LIST").unwrap_or_else(|_| {
                "Checking MCP server health…\n\n\
                 github: npx -y github-mcp - ✔ Connected\n\
                 postgres-dev: pg-mcp - ✘ Failed to connect — Command not found: pg-mcp\n\
                 claude.ai Vercel: https://mcp.vercel.com - ✔ Connected\n\
                 claude.ai Google Drive: https://drive.example/mcp - ! Needs authentication\n"
                    .into()
            });
            print!("{text}");
        }
        "--version" => println!(
            "{}",
            std::env::var("FAKE_VERSION").unwrap_or("0.166.0".into())
        ),
        "auth" => println!("{}", json!({ "loggedIn": true, "authMethod": "fake" })),
        "login" => println!("Logged in using fake"),
        "app-server" => {
            record_launch("codex", &args);
            codex();
        }
        "-p" if !args.iter().any(|arg| arg == "--input-format") => one_shot(),
        // Factory Droid: `exec --output-format acp` starts the ACP agent; any other `exec` is a one-shot run.
        "exec"
            if args
                .windows(2)
                .any(|pair| pair == ["--output-format", "acp"]) =>
        {
            record_launch("acp", &args);
            acp();
        }
        "exec" => one_shot(),
        "-p" => {
            record_launch("claude", &args);
            let flag = |name: &str| {
                args.iter()
                    .position(|arg| arg == name)
                    .and_then(|index| args.get(index + 1))
            };
            if let Some(path) = flag("--append-system-prompt-file") {
                let context = std::fs::read_to_string(path).unwrap_or_else(|error| {
                    eprintln!("cannot read --append-system-prompt-file: {error}");
                    std::process::exit(8);
                });
                record_launch("claude-context", &[context]);
            } else if let Some(context) = flag("--append-system-prompt") {
                record_launch("claude-context", std::slice::from_ref(context));
            }
            if let Some(at) = args.iter().position(|arg| arg == "--settings")
                && let Ok(text) = std::fs::read_to_string(&args[at + 1])
            {
                record_launch("claude-settings", &[text]);
            }
            probe_service(&args);
            claude(&args);
        }
        // `acp` (most engines), `--acp` (Cline) and `--profile acp` (DeepSeek's `dsh`) all start the ACP agent.
        "acp" | "--acp" => {
            record_launch("acp", &args);
            acp();
        }
        "--profile" if args.get(1).map(String::as_str) == Some("acp") => {
            record_launch("acp", &args);
            acp();
        }
        // Grok Build: global flags (`--no-auto-update --permission-mode <mode>`) come before `agent stdio`.
        // GitHub Copilot: `--no-auto-update --acp --stdio`.
        "--no-auto-update" if args.iter().any(|arg| arg == "agent" || arg == "--acp") => {
            record_launch("acp", &args);
            acp();
        }
        "agui" => agui(&args),
        "pty" => pty(),
        "blocks" => command_blocks::finished(),
        "blocks-running" => command_blocks::running(),
        "--resume" => console("claude-console", &args),
        "resume" => console("codex-console", &args),
        other => {
            eprintln!("unknown mode {other}");
            std::process::exit(2);
        }
    }
}

/// A stand-in `gh`. The fixed star check answers from `ORBYN_FAKE_GH_STAR_STATE`
/// (`starred` exits 0, `hang` never answers); the starred-list read answers from
/// `ORBYN_FAKE_GH_STARS`, a file holding the JSON to print, `fail:<message>` to
/// refuse like a signed-out CLI, or `hang`. The last call's arguments are written
/// to `ORBYN_FAKE_GH_ARGUMENTS` for the test.
fn fake_gh(args: &[String]) {
    if let Some(path) = std::env::var_os("ORBYN_FAKE_GH_ARGUMENTS") {
        std::fs::write(
            path,
            serde_json::to_vec(&json!({"args":args,"pid":std::process::id()})).unwrap(),
        )
        .unwrap();
    }
    if args.iter().any(|arg| arg.starts_with("user/starred?")) {
        let fixture = std::env::var_os("ORBYN_FAKE_GH_STARS")
            .map(|path| std::fs::read_to_string(path).unwrap())
            .unwrap_or_default();
        if fixture.trim() == "hang" {
            std::thread::sleep(std::time::Duration::from_secs(30));
        }
        if let Some(message) = fixture.trim().strip_prefix("fail:") {
            eprintln!("{message}");
            std::process::exit(1);
        }
        print!("{fixture}");
        return;
    }
    let state = std::env::var_os("ORBYN_FAKE_GH_STAR_STATE")
        .map(|path| std::fs::read_to_string(path).unwrap())
        .unwrap_or_default();
    if state.trim() == "hang" {
        std::thread::sleep(std::time::Duration::from_secs(30));
    }
    std::process::exit(if state.trim() == "starred" { 0 } else { 1 });
}

/// A stand-in `git`, for tests that need Git older than 2.40 and a platform without a shell
/// script to fake one: `version` answers an old release, and every other call runs the real Git
/// named by `ORBYN_FAKE_GIT_REAL` with the same working directory, arguments and streams. The
/// arguments are forwarded as they arrive, so nothing is baked into the stand-in.
fn git_stand_in() -> ! {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if args
        .iter()
        .any(|arg| arg == std::ffi::OsStr::new("version"))
    {
        println!("git version 2.39.5");
        std::process::exit(0);
    }
    let real =
        std::env::var_os("ORBYN_FAKE_GIT_REAL").expect("a stand-in git needs ORBYN_FAKE_GIT_REAL");
    let status = command(real)
        .args(args)
        .status()
        .expect("the real Git runs");
    std::process::exit(status.code().unwrap_or(1));
}
