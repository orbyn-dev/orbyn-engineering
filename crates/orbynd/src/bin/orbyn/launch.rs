use std::path::{Path, PathBuf};
use std::process::{Command as Process, Stdio};
use std::time::Instant;

use reqwest::Method;
use serde_json::json;

use super::Cli;
#[cfg(windows)]
use super::cli_stdio;
use super::client::{Failure, OPENER_VARIABLE, Outcome, START_LIMIT, Service, WAIT_POLL, data_dir};

/// `orbynd` sits beside this program in every install.
fn orbynd_path() -> Outcome<PathBuf> {
    let name = if cfg!(windows) {
        "orbynd.exe"
    } else {
        "orbynd"
    };
    std::env::current_exe()
        .ok()
        .and_then(|program| program.parent().map(|folder| folder.join(name)))
        .filter(|path| path.is_file())
        .ok_or_else(|| Failure::new("orbynd was not found beside this program."))
}

pub(super) fn wait_for(mut command: Process) -> Outcome<()> {
    let status = command
        .status()
        .map_err(|error| Failure::new(format!("orbynd did not start: {error}")))?;
    if !status.success() {
        return Err(Failure::new("The service stopped with an error."));
    }
    Ok(())
}

pub(super) fn run_service(args: &[String], data: Option<&Path>) -> Outcome<()> {
    let mut command = service_process(args)?;
    if let Some(data) = data {
        command.arg("--data-dir").arg(data);
    }
    wait_for(command)
}

/// The sidecars share the desktop bundle's resources. Explicit serve flags win.
pub(super) fn service_process(args: &[String]) -> Outcome<Process> {
    let program = orbynd_path()?;
    let mut command = Process::new(&program);
    orbyn_core::host::child_env::for_tool(&mut command);
    command.arg("serve");
    if let Some(folder) = program.parent() {
        let roots = [folder.join("../Resources"), folder.to_path_buf()];
        if let Some(root) = roots
            .iter()
            .find(|root| root.join("ui/index.html").is_file())
        {
            let supplied = |flag: &str| {
                args.iter()
                    .any(|arg| arg == flag || arg.starts_with(&format!("{flag}=")))
            };
            if !supplied("--ui-dir") {
                command.arg("--ui-dir").arg(root.join("ui"));
            }
            if root.join("library/library.tar").is_file()
                && !supplied("--library-bundle")
                && std::env::var_os("ORBYN_LIBRARY_BUNDLE").is_none()
            {
                command.arg("--library-bundle").arg(root.join("library"));
            }
            // Release packages stage the bundled DeepSeek runtime beside the UI. Passing the
            // folder even when incomplete lets the service report Repair Orbyn.
            if std::env::var_os("ORBYN_DEEPSEEK_RUNTIME").is_none() {
                command.env("ORBYN_DEEPSEEK_RUNTIME", root.join("deepseek"));
            }
        }
    }
    command.args(args);
    Ok(command)
}

/// Reaches a service that answers, since `service.json` can outlive a crash.
pub(super) async fn live_service(data: &Path) -> Option<Service> {
    let service = Service::find(data).ok()?;
    service.call(Method::GET, "/api/info", None).await.ok()?;
    Some(service)
}

/// Leaves a service running after this process ends, its output in the data folder.
fn start_detached(data: &Path) -> Outcome<()> {
    std::fs::create_dir_all(data)
        .map_err(|error| Failure::new(format!("{}: {error}", data.display())))?;
    let log = std::fs::File::create(data.join("service.log"))
        .map_err(|error| Failure::new(format!("The service log: {error}")))?;
    let mut command = service_process(&[])?;
    command
        .arg("--data-dir")
        .arg(data)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        // Redirection supplies new handles, but CreateProcess also inherits
        // existing handles marked inheritable, including the caller's pipes.
        cli_stdio::detach_standard_streams()
            .map_err(|error| Failure::new(format!("Could not detach service output: {error}")))?;
        command.creation_flags(DETACHED_PROCESS);
    }
    command
        .spawn()
        .map_err(|error| Failure::new(format!("orbynd did not start: {error}")))?;
    Ok(())
}

async fn ensure_service(data: &Path) -> Outcome<(Service, bool)> {
    if let Some(service) = live_service(data).await {
        return Ok((service, false));
    }
    start_detached(data)?;
    let started = Instant::now();
    while started.elapsed() < START_LIMIT {
        if let Some(service) = live_service(data).await {
            return Ok((service, true));
        }
        tokio::time::sleep(WAIT_POLL).await;
    }
    Err(Failure::new(format!(
        "The service did not start. See {}.",
        data.join("service.log").display()
    )))
}

/// The project for a folder: the one registered there, or a new one.
pub(super) async fn project_for(service: &Service, path: &Path) -> Outcome<String> {
    let real = std::fs::canonicalize(path)
        .map_err(|_| Failure::new(format!("{} does not exist.", path.display())))?;
    let projects = service.call(Method::GET, "/api/projects", None).await?;
    let known = projects.as_array().into_iter().flatten().find(|project| {
        project["path"]
            .as_str()
            .and_then(|known| std::fs::canonicalize(known).ok())
            .is_some_and(|known| known == real)
    });
    let project = match known {
        Some(project) => project.clone(),
        None => {
            let body = json!({ "path": real });
            service
                .call(Method::POST, "/api/projects/add", Some(body))
                .await
                .or_else(|failure| {
                    if let Some(error) = &failure.api_error
                        && error["code"] == "project_exists"
                        && error["detail"]["id"].is_string()
                    {
                        return Ok(error["detail"].clone());
                    }
                    Err(failure)
                })?
        }
    };
    project["id"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| Failure::new("The service did not name that project."))
}

pub(super) fn open(target: &str) -> Outcome<()> {
    let opener = std::env::var(OPENER_VARIABLE).ok();
    let mut command = match opener.as_deref() {
        Some("-") => {
            println!("{target}");
            return Ok(());
        }
        Some(program) => Process::new(program),
        None if cfg!(target_os = "macos") => Process::new("open"),
        None if cfg!(windows) => {
            let mut start = Process::new("cmd");
            start.args(["/C", "start", ""]);
            start
        }
        None => Process::new("xdg-open"),
    };
    orbyn_core::host::child_env::for_tool(&mut command);
    command
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let msg = "Nothing here could open that. The service is still running.";
    match command.status() {
        Ok(status) if status.success() => Ok(()),
        _ => Err(Failure::new(msg)),
    }
}

pub(super) async fn start(cli: &Cli, path: Option<&Path>, no_open: bool) -> Outcome<()> {
    let data = data_dir(cli)?;
    let (service, started) = ensure_service(&data).await?;
    let project = match path {
        Some(path) => Some(project_for(&service, path).await?),
        None => None,
    };
    if !no_open {
        let route = project
            .as_deref()
            .map_or_else(|| "#/".to_owned(), |id| format!("#/new/{id}"));
        open(&format!("{}/?token={}{route}", service.url, service.token))?;
    }
    if cli.json {
        let report = json!({ "url": service.url, "started": started, "project": project });
        println!("{report}");
    } else if started {
        println!("Started at {}", service.url);
    } else {
        println!("Already running at {}", service.url);
    }
    Ok(())
}

/// Whether `start` or a parent holds `.git`: a filesystem check, so nothing runs.
pub(super) fn inside_git_repo(start: &Path) -> bool {
    start
        .ancestors()
        .any(orbyn_core::source_control::git::is_git_repo)
}
