use reqwest::Method;
use serde_json::{Value, json};

use super::client::{
    Failure, Outcome, REPAIR_HINT_BYTES, Service, data_dir, encoded, finished, print_project,
    print_thread, show, text_of,
};
use super::update::needs_the_desktop_app;
use super::{Cli, ProjectCommand, ThemeCommand, ThreadCommand};

pub(super) async fn thread_command(
    service: &Service,
    command: ThreadCommand,
    json_output: bool,
) -> Outcome<()> {
    match command {
        ThreadCommand::List { project, archived } => {
            let project =
                project.map_or_else(String::new, |id| format!("&project_id={}", encoded(&id)));
            let list = service
                .get(&format!("/api/threads?archived={archived}{project}"))
                .await?;
            show(json_output, &list, |list| {
                list.as_array().into_iter().flatten().for_each(print_thread);
            })
        }
        ThreadCommand::Start(args) => {
            let thread = service
                .post(
                    "/api/threads",
                    json!({
                        "project_id": args.project, "engine": args.engine, "model": null,
                        "title": args.title, "worktree": null, "skill_profile": null,
                    }),
                )
                .await?;
            let id = text_of(&thread, "id").to_owned();
            service
                .post(
                    &format!("/api/threads/{id}/queue"),
                    json!({ "prompt": args.prompt }),
                )
                .await?;
            show(json_output, &thread, |_| println!("{id}"))?;
            finished(service, &id, args.wait).await
        }
        ThreadCommand::Send {
            thread,
            prompt,
            wait,
        } => {
            let id = encoded(&thread);
            let queued = service
                .post(
                    &format!("/api/threads/{id}/queue"),
                    json!({ "prompt": prompt }),
                )
                .await?;
            show(json_output, &queued, |_| println!("queued"))?;
            finished(service, &id, wait).await
        }
        ThreadCommand::Show {
            thread,
            wait,
            limit,
        } => {
            let id = encoded(&thread);
            if wait {
                service.wait(&id).await?;
            }
            let body = service.get(&format!("/api/threads/{id}")).await?;
            let messages = service
                .get(&format!("/api/threads/{id}/messages?limit={limit}"))
                .await?;
            let both = json!({ "thread": body, "messages": messages });
            show(json_output, &both, |both| {
                print_thread(&both["thread"]);
                for message in both["messages"].as_array().into_iter().flatten() {
                    println!(
                        "\n[{}]\n{}",
                        text_of(message, "role"),
                        text_of(message, "text")
                    );
                }
            })
        }
    }
}

pub(super) async fn project_command(
    service: &Service,
    command: ProjectCommand,
    json_output: bool,
) -> Outcome<()> {
    let printed = match command {
        ProjectCommand::List => {
            let list = service.get("/api/projects").await?;
            return show(json_output, &list, |list| {
                list.as_array()
                    .into_iter()
                    .flatten()
                    .for_each(print_project);
            });
        }
        ProjectCommand::Add { path } => {
            let path = std::path::absolute(&path)
                .map_err(|error| Failure::new(format!("That path is not usable: {error}")))?;
            service
                .post("/api/projects/add", json!({ "path": path }))
                .await?
        }
        ProjectCommand::Remove { project } => {
            let path = format!("/api/projects/{}", encoded(&project));
            return service
                .call(Method::DELETE, &path, None)
                .await
                .and_then(|removed| show(json_output, &removed, |_| println!("removed")));
        }
        ProjectCommand::Rename { project, name } => {
            let path = format!("/api/projects/{}", encoded(&project));
            service
                .call(Method::PATCH, &path, Some(json!({ "name": name })))
                .await?
        }
    };
    let project = printed.get("project").unwrap_or(&printed).clone();
    show(json_output, &project, print_project)
}

pub(super) async fn theme_command(
    service: &Service,
    command: ThemeCommand,
    json_output: bool,
) -> Outcome<()> {
    let value = match command {
        ThemeCommand::Show => {
            let views = service.get("/api/preferences").await?;
            views
                .as_array()
                .into_iter()
                .flatten()
                .find(|view| view["key"] == "default_theme")
                .map_or(Value::Null, |view| view["value"].clone())
        }
        ThemeCommand::Set { name } => {
            set_theme(service, json!(name), "set").await?;
            json!(name)
        }
        ThemeCommand::Clear => {
            set_theme(service, Value::Null, "clear").await?;
            json!("")
        }
    };
    show(json_output, &value, |value| {
        println!("{}", value.as_str().unwrap_or(""));
    })
}

async fn set_theme(service: &Service, value: Value, verb: &str) -> Outcome<()> {
    let body = json!({ "values": { "default_theme": value } });
    service
        .call(Method::PUT, "/api/preferences", Some(body))
        .await
        .map(|_| ())
        .map_err(|failure| theme_refusal(failure, verb))
}

/// Setting or clearing the theme writes `PUT /api/preferences`, an enforced `Person` route, so a program
/// that holds only the service token never reaches it: a service started by `orbyn start` has no person
/// key either (`docs/worker-token-isolation.md`). Name the desktop app instead of relaying the route's
/// one-line refusal, which says nothing about where the theme is changed. The command still fails, because
/// the write did not happen.
fn theme_refusal(failure: Failure, verb: &str) -> Failure {
    if !needs_the_desktop_app(&failure) {
        return failure;
    }
    Failure {
        message: format!(
            "Only the desktop app can {verb} the theme: the write is a `Person` route, and this program \
             holds only the service token. Change it in the desktop app's Appearance settings."
        ),
        code: failure.code,
        api_error: failure.api_error,
    }
}

pub(super) async fn status(cli: &Cli) -> Outcome<()> {
    let service = Service::find(&data_dir(cli)?)?;
    let info = service.get("/api/info").await?;
    let diagnostics = service.get("/api/diagnostics").await?;
    let workspace = service.get("/api/workspace").await?;
    let summary = json!({
        "url": service.url,
        "version": info["version"],
        "remote": info["remote"],
        "pid": diagnostics["pid"],
        "active_runs": diagnostics["active_runs"],
        "terminals": diagnostics["terminals"],
        "workspace_configured": workspace["configured"],
    });
    show(cli.json, &summary, |summary| {
        println!(
            "Running at {} (version {})",
            service.url,
            text_of(summary, "version")
        );
        println!(
            "{} active runs, {} terminals",
            summary["active_runs"], summary["terminals"]
        );
    })
}

pub(super) async fn doctor(cli: &Cli, fix: bool) -> Outcome<()> {
    let service = Service::find(&data_dir(cli)?)?;
    let before = service.get("/api/diagnostics").await?;
    let free = before["database"]["reclaimable_bytes"]
        .as_u64()
        .unwrap_or(0);
    if fix {
        service.post("/api/diagnostics/repair", json!({})).await?;
    }
    let after = service.get("/api/diagnostics").await?;
    let report =
        json!({ "repaired": fix, "before": before["database"], "after": after["database"] });
    show(cli.json, &report, |_| {
        if fix {
            println!("Repaired. {free} bytes were free before.");
        } else if free >= REPAIR_HINT_BYTES {
            println!("{free} bytes could be reclaimed. Run `orbyn doctor --fix`.");
        } else {
            println!("Nothing needs fixing: {free} bytes reclaimable.");
        }
    })
}
