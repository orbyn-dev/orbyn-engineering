//! `orbyn app`: opens the desktop app through the `orbyn://` link and says whether it took it.
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::json;

use super::{
    Cli, Failure, Outcome, Service, WAIT_POLL, data_dir, inside_git_repo, open, project_for,
};

/// How long `orbyn app` waits for the desktop app to report it took the link.
const APP_ACK_WAIT: Duration = Duration::from_millis(5000);
/// Milliseconds to wait for an acknowledgement; `0` opens and reports nothing.
const APP_ACK_WAIT_VARIABLE: &str = "ORBYN_APP_ACK_WAIT_MS";
pub(super) async fn open_app(cli: &Cli, path: Option<&Path>) -> Outcome<()> {
    let Some(path) = path else {
        return open_current_folder_in_app(cli).await;
    };
    let service = Service::find(&data_dir(cli)?)?;
    let project = project_for(&service, path).await?;
    open_and_acknowledge(cli, &service, &format!("orbyn://new/{project}")).await
}

/// With no folder, the current one only when it is in a Git repository and a service runs.
async fn open_current_folder_in_app(cli: &Cli) -> Outcome<()> {
    let Some(folder) = std::env::current_dir()
        .ok()
        .filter(|folder| inside_git_repo(folder))
    else {
        return open("orbyn://");
    };
    let Some(service) = data_dir(cli).and_then(|data| Service::find(&data)).ok() else {
        return open("orbyn://");
    };
    match project_for(&service, &folder).await {
        Ok(project) => open_and_acknowledge(cli, &service, &format!("orbyn://new/{project}")).await,
        Err(_) => open_and_acknowledge(cli, &service, "orbyn://").await,
    }
}

/// Opens a link through the system opener, then reports whether the desktop app took it.
async fn open_and_acknowledge(cli: &Cli, service: &Service, link: &str) -> Outcome<()> {
    let nonce = new_nonce()?;
    open(&format!("{link}?ack={nonce}"))?;
    let wait = app_ack_wait();
    if wait.is_zero() {
        return Ok(());
    }
    let acknowledged = wait_for_ack(service, &nonce, wait).await;
    if cli.json {
        println!("{}", json!({ "acknowledged": acknowledged }));
    } else if acknowledged {
        println!("Opened in the desktop app.");
    } else {
        println!("Sent the link; no desktop app confirmed it. Is the app installed and running?");
    }
    Ok(())
}

/// 128 random bits as lowercase hex, so each opening has its own acknowledgement.
fn new_nonce() -> Outcome<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|error| Failure::new(format!("Could not make a link acknowledgement: {error}")))?;
    Ok(orbyn_core::util::hex(&bytes))
}

fn app_ack_wait() -> Duration {
    std::env::var(APP_ACK_WAIT_VARIABLE)
        .ok()
        .and_then(|value| value.parse().ok())
        .map(Duration::from_millis)
        .unwrap_or(APP_ACK_WAIT)
}

/// Polls until the desktop app takes the link, or the wait runs out. A request that fails
/// counts as no answer.
async fn wait_for_ack(service: &Service, nonce: &str, wait: Duration) -> bool {
    let started = Instant::now();
    loop {
        let answer = service.get(&format!("/api/links/ack/{nonce}")).await;
        if answer.is_ok_and(|body| body["acknowledged"].as_bool() == Some(true)) {
            return true;
        }
        let elapsed = started.elapsed();
        if elapsed >= wait {
            return false;
        }
        tokio::time::sleep(WAIT_POLL.min(wait - elapsed)).await;
    }
}
