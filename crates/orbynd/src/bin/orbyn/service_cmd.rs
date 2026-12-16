use std::path::{Path, PathBuf};
use std::process::{Command as Process, Stdio};

use serde_json::{Value, json};

use super::cli_service;
use super::client::{Failure, Outcome, data_dir, show};
use super::launch::{live_service, service_process, wait_for};
use super::{Cli, ServiceCommand};

fn home_dir() -> Outcome<PathBuf> {
    orbyn_core::util::home_dir().ok_or_else(|| Failure::new("No home folder was found."))
}

#[cfg(unix)]
fn user_id(home: &Path) -> u32 {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(home).map_or(0, |meta| meta.uid())
}

#[cfg(not(unix))]
fn user_id(_home: &Path) -> u32 {
    0
}

fn run_step(step: &cli_service::Step) -> Outcome<std::process::Output> {
    let mut command = Process::new(&step.program);
    orbyn_core::host::child_env::for_tool(&mut command);
    let output = command
        .args(&step.args)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| Failure::new(format!("{}: {error}", step.program)))?;
    if output.status.success() || step.may_fail {
        return Ok(output);
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(Failure::new(format!(
        "{} failed: {}",
        step.program,
        stderr.trim()
    )))
}

fn plan_json(plan: &cli_service::Plan) -> Value {
    let steps: Vec<Value> = plan
        .steps
        .iter()
        .map(|step| json!({ "program": step.program, "args": step.args }))
        .collect();
    json!({
        "file": plan.file.as_ref().map(|(path, _)| path),
        "text": plan.file.as_ref().map(|(_, text)| text),
        "remove": plan.remove,
        "steps": steps,
    })
}

fn show_plan(plan: &cli_service::Plan, json_output: bool) {
    if json_output {
        println!("{}", plan_json(plan));
        return;
    }
    if let Some((path, text)) = &plan.file {
        println!("Would write {}:\n{text}", path.display());
    }
    if let Some(path) = &plan.remove {
        println!("Would remove {}", path.display());
    }
    for step in &plan.steps {
        println!("Would run {} {}", step.program, step.args.join(" "));
    }
}

fn apply_plan(plan: &cli_service::Plan) -> Outcome<()> {
    if let Some((path, text)) = &plan.file {
        let failed = |error: std::io::Error| Failure::new(format!("{}: {error}", path.display()));
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(failed)?;
        }
        std::fs::write(path, text).map_err(failed)?;
    }
    for step in &plan.steps {
        run_step(step)?;
    }
    if let Some(path) = &plan.remove {
        match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                return Err(Failure::new(format!("{}: {error}", path.display())));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Starts `orbynd` with `service.env` in its environment and stays with it, so the
/// service manager watches the real process.
fn run_as_service(data: &Path) -> Outcome<()> {
    let values = match std::fs::read_to_string(data.join("service.env")) {
        Ok(text) => cli_service::parse_env(&text)
            .map_err(|error| Failure::new(format!("service.env: {error}")))?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            std::collections::BTreeMap::new()
        }
        Err(error) => {
            return Err(Failure::new(format!(
                "service.env could not be read: {error}"
            )));
        }
    };
    let values = values
        .into_iter()
        .filter(|(name, _)| !cli_service::managed_env_name(name))
        .collect::<std::collections::BTreeMap<_, _>>();
    let args = values
        .get("ORBYN_LIBRARY_BUNDLE")
        .map_or_else(Vec::new, |path| {
            vec!["--library-bundle".to_owned(), path.clone()]
        });
    let mut command = service_process(&args)?;
    command.arg("--data-dir").arg(data).envs(values);
    wait_for(command)
}

/// How to remove the app itself. The installer that put it there owns it, and a
/// running program cannot reliably delete its own bundle, so this only says how.
fn app_removal(program: &Path) -> String {
    if cfg!(windows) {
        return "Remove Orbyn Engineering in Settings > Apps > Installed apps.".to_owned();
    }
    match program
        .ancestors()
        .find(|path| path.extension().is_some_and(|extension| extension == "app"))
    {
        Some(bundle) => format!("Quit Orbyn, then move {} to the Trash.", bundle.display()),
        None => format!(
            "This `orbyn` runs from {}, outside an installed app. Remove that folder yourself.",
            program.parent().unwrap_or(program).display()
        ),
    }
}

/// Removes what Orbyn registered with the OS: the background service. The app has
/// no separate launcher on PATH and keeps no side-by-side versions, so the rest is
/// the installer's to remove, and the data folder stays unless the user deletes it.
pub(super) async fn uninstall(cli: &Cli, dry_run: bool) -> Outcome<()> {
    let data = data_dir(cli)?;
    let home = home_dir()?;
    let program = std::env::current_exe()
        .map_err(|error| Failure::new(format!("This program's path: {error}")))?;
    let plan = cli_service::Os::current().ok().map(|os| {
        cli_service::Install {
            os,
            home: &home,
            program: &program,
            data: &data,
            uid: user_id(&home),
        }
        .uninstall()
    });
    let running = live_service(&data).await.map(|service| service.url);
    let removal = app_removal(&program);
    let kept = format!(
        "Threads and settings stay in {}. Delete that folder yourself to remove them.",
        data.display()
    );
    if !dry_run && let Some(plan) = &plan {
        apply_plan(plan)?;
    }
    let report = json!({
        "dry_run": dry_run,
        "service": plan.as_ref().map(plan_json),
        "running": running,
        "launcher": null,
        "versions": [],
        "app": removal,
        "data": data,
    });
    show(cli.json, &report, |_| {
        match (&plan, dry_run) {
            (Some(plan), true) => show_plan(plan, false),
            (Some(_), false) => println!("Removed the background service."),
            (None, _) => println!("No background service is registered on this system."),
        }
        if let Some(url) = &running {
            println!("A service is still running at {url}. Quit Orbyn to stop it.");
        }
        println!("There is no separate launcher or older version to remove.");
        println!("{removal}");
        println!("{kept}");
    })
}

pub(super) fn service_command(cli: &Cli, command: &ServiceCommand) -> Outcome<()> {
    let data = data_dir(cli)?;
    if matches!(command, ServiceCommand::Run) {
        return run_as_service(&data);
    }
    let os = cli_service::Os::current().map_err(Failure::new)?;
    let home = home_dir()?;
    let program = std::env::current_exe()
        .map_err(|error| Failure::new(format!("This program's path: {error}")))?;
    let install = cli_service::Install {
        os,
        home: &home,
        program: &program,
        data: &data,
        uid: user_id(&home),
    };
    let chosen = |plan: cli_service::Plan, dry_run: bool| {
        if dry_run {
            show_plan(&plan, cli.json);
            Ok(())
        } else {
            apply_plan(&plan)
        }
    };
    match command {
        ServiceCommand::Install { dry_run } => chosen(install.install(), *dry_run),
        ServiceCommand::Uninstall { dry_run } => chosen(install.uninstall(), *dry_run),
        ServiceCommand::Restart => chosen(install.restart(), false),
        ServiceCommand::Status => {
            let mut step = install.status();
            step.may_fail = true;
            let output = run_step(&step)?;
            print!("{}", String::from_utf8_lossy(&output.stdout));
            if !output.status.success() {
                return Err(Failure::new("The service is not installed."));
            }
            Ok(())
        }
        ServiceCommand::Run => Ok(()),
    }
}
