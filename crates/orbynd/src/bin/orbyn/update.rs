use serde_json::{Value, json};

use super::Cli;
use super::client::{Failure, Outcome, Service, data_dir, show, text_of};

/// What `orbyn update` was asked for.
pub(super) struct Wanted<'a> {
    pub(super) check: bool,
    pub(super) version: Option<&'a str>,
    pub(super) channel: Option<&'a str>,
    pub(super) downgrade: bool,
}

/// Why a version request cannot be met, before anything is asked of the service.
/// The installer that owns the app only installs the latest signed release.
fn refused_request(wanted: &Wanted) -> Option<String> {
    const MANUAL: &str = "To run another release, install that release's desktop \
                          bundle yourself; threads and settings stay in the data folder.";
    if wanted.downgrade {
        return Some(format!(
            "Downgrading is not supported: the app's installer only moves to the latest \
             release. {MANUAL}"
        ));
    }
    None
}

/// A build follows the channel it was compiled for; the installer cannot switch it.
fn refused_channel(wanted: &str, built: &str) -> Option<String> {
    (wanted != built).then(|| {
        format!(
            "This build follows the `{built}` channel and cannot switch to `{wanted}`. \
             To change channels, install a `{wanted}` build yourself; threads and settings \
             stay in the data folder."
        )
    })
}

/// Keep consent bound to the checked response, including when talking to an older service.
pub(super) fn checked_app_request(app: &Value) -> Outcome<orbyn_contracts::AppUpdateRequest> {
    let release = app["release_id"]
        .as_str()
        .filter(|id| !id.trim().is_empty());
    let operation = app["operation"]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok());
    match (release, operation) {
        (Some(release_id), Some(operation)) => Ok(orbyn_contracts::AppUpdateRequest {
            release_id: release_id.to_owned(),
            operation,
        }),
        _ => Err(Failure::new(
            "The service did not identify the checked update. Check again before updating.",
        )),
    }
}

/// Checks through the running service and, unless only checking, asks it to have the
/// desktop shell install the latest release; where the person key is enforced it only
/// checks and says to install from the desktop app. A version that is not the latest is
/// refused: the installer only offers the latest.
pub(super) async fn update(cli: &Cli, wanted: &Wanted<'_>) -> Outcome<()> {
    if let Some(message) = refused_request(wanted) {
        return Err(Failure::new(message));
    }
    let service = Service::find(&data_dir(cli)?)?;
    if let Some(channel) = wanted.channel {
        let info = service.get("/api/info").await?;
        if let Some(message) = refused_channel(channel, text_of(&info, "channel")) {
            return Err(Failure::new(message));
        }
    }
    let checked = service.post("/api/updates/check", json!({})).await?;
    let app = checked["app"].clone();
    let current = text_of(&app, "current").to_owned();
    let latest = app["latest"].as_str().map(str::to_owned);
    let newer = latest
        .as_deref()
        .is_some_and(|latest| orbyn_core::agents::engines::manifest::is_newer(latest, &current));
    if let Some(version) = wanted.version {
        let version = version.trim_start_matches('v');
        if version == current {
            return show(cli.json, &app, |_| {
                println!("Orbyn {current} is already installed.")
            });
        }
        if latest.as_deref() != Some(version) {
            let offered = latest.as_deref().unwrap_or("no release");
            let older = orbyn_core::agents::engines::manifest::is_newer(&current, version);
            return Err(Failure::new(if older {
                format!(
                    "{version} is older than {current}, and downgrading is not supported. \
                     The update channel offers {offered}."
                )
            } else {
                format!(
                    "{version} is not available: the update channel offers {offered}, \
                     and only the latest release can be installed."
                )
            }));
        }
    }
    let reason = text_of(&app, "blocked_reason").to_owned();
    if wanted.check || !newer {
        return show(cli.json, &app, |_| match (&latest, newer) {
            (Some(latest), true) => println!("Orbyn {latest} is available (running {current})."),
            _ if app["unconfigured"] == true => println!("{reason}"),
            _ => println!("Orbyn {current} is up to date."),
        });
    }
    if app["can_apply"] != true {
        return Err(Failure::new(format!(
            "Orbyn {} is available but cannot be installed from here: {reason}",
            latest.unwrap_or_default()
        )));
    }
    let request = checked_app_request(&app)?;
    let applied = service
        .post(
            "/api/updates/app/apply?complete=true",
            json!({
                "release_id": request.release_id, "operation": request.operation,
            }),
        )
        .await;
    match applied {
        Ok(_) => {}
        // Installing is a person action and this program holds only the service token, so a
        // build that enforces the person key refuses it. That is not a failure: this run only
        // checked, and the desktop app installs.
        Err(failure) if needs_the_desktop_app(&failure) => {
            return show(cli.json, &app, |_| {
                println!(
                    "Orbyn {} is available (running {current}). Install it from the desktop app.",
                    latest.as_deref().unwrap_or_default()
                )
            });
        }
        Err(failure) => return Err(failure),
    }
    show(cli.json, &app, |_| {
        println!(
            "Installing Orbyn {} through the desktop app. It restarts when done.",
            latest.unwrap_or_default()
        );
    })
}

/// The service answered that the action belongs to the person at the desktop app.
pub(super) fn needs_the_desktop_app(failure: &Failure) -> bool {
    failure
        .api_error
        .as_ref()
        .and_then(|error| error["code"].as_str())
        .is_some_and(|code| matches!(code, "person_required" | "desktop_required"))
}
