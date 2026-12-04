//! Every request Orbyn makes without being asked, for a person to read. A new
//! automatic request belongs in this list in the same change.

use orbyn_contracts::NetworkRequest;

use crate::app::Core;
use crate::error::Result;

const UPDATE_CHECKS: &str = "The background_update_checks setting, or ORBYN_OFFLINE for versions";
const PROVIDER_CHECKS: &str =
    "The enable_provider_update_checks setting, or ORBYN_OFFLINE for versions";
const PROVIDER_SETTING: &str = "enable_provider_update_checks";
const UPDATE_SETTING: &str = "background_update_checks";
const PULLS_SETTING: &str = "poll_pull_requests";
const AUTO_PULL_SETTING: &str = "auto_pull";
const TELEMETRY_CONTROL: &str = "Clear the endpoint URLs under OpenTelemetry export";
const TELEMETRY_SETTING: &str = "observability";
const TITLES_SETTING: &str = crate::agents::titles::AUTO_TITLES_SETTING;
const BRANCH_SETTING: &str = "branch_naming_mode";
const BRANCH_INSTRUCTIONS: &str = "branch_name_instructions";

/// The list with no state filled in, which is what stays true of it.
fn listed() -> Vec<NetworkRequest> {
    let row = |purpose: &str, host: &str, cadence: &str, control: &str| NetworkRequest {
        purpose: purpose.to_owned(),
        host: host.to_owned(),
        cadence: cadence.to_owned(),
        control: control.to_owned(),
        setting: None,
        enabled: false,
    };
    vec![
        row(
            "Latest engine versions",
            "registry.npmjs.org",
            "At startup, every six hours and on Refresh",
            PROVIDER_CHECKS,
        ),
        row(
            "Skills library updates (git fetch)",
            "The library's origin",
            "At startup, every six hours and on Refresh",
            UPDATE_CHECKS,
        ),
        row(
            "Skills library first clone (git clone)",
            "The library's URL",
            "Soon after first launch, then less often until it lands",
            UPDATE_CHECKS,
        ),
        row(
            "App update check",
            "The configured update endpoint or manifest",
            "At startup and every six hours",
            UPDATE_CHECKS,
        ),
        row(
            "Linked pull requests, through the forge's own CLI",
            "The forge of each linked repository",
            "Every two minutes while a pull request is linked",
            "The poll_pull_requests preference, or unlink the pull request",
        ),
        row(
            "Fast-forward of a clean checkout",
            "That checkout's origin",
            "Every 30 minutes where turned on",
            "The auto_pull preference, off by default",
        ),
        row(
            "A thread's title, through the engine's own CLI",
            "The thread's engine",
            "Once, when a new thread gets its first message",
            "The auto_thread_titles preference",
        ),
        row(
            "A new worktree's custom branch name, through the engine's own CLI",
            "The thread's engine",
            "Once, when a custom-named worktree is created with branch name instructions",
            "The branch_naming_mode preference, custom, with branch_name_instructions set",
        ),
        row(
            "Warnings, errors, resource samples and request timings, as OpenTelemetry",
            "The configured collector",
            "Every 15 seconds while there is something new to send",
            TELEMETRY_CONTROL,
        ),
        row(
            "Dependency health check (GitHub and each provider's service)",
            "api.github.com, api.anthropic.com, api.openai.com",
            "Only when asked to check",
            "Offline mode makes no request",
        ),
        row(
            "OTLP connection check",
            "The configured collector",
            "Only when asked to test it",
            "Leave it unconfigured",
        ),
    ]
}

impl Core {
    /// Every automatic request, and whether it is happening now.
    pub fn network_requests(&self) -> Result<Vec<NetworkRequest>> {
        let settings = self.store.settings()?;
        let updates = settings.background_update_checks != Some(false);
        let providers = self.engines.provider_checks_on();
        let on = |key: &str| -> Result<bool> { Ok(self.preference(key, None)? == true) };
        let (pulls, auto_pull) = (on(PULLS_SETTING)?, on(AUTO_PULL_SETTING)?);
        let titles = on(TITLES_SETTING)?;
        let custom_branch = self.preference(BRANCH_SETTING, None)?.as_str() == Some("custom")
            && self
                .preference(BRANCH_INSTRUCTIONS, None)?
                .as_str()
                .is_some_and(|text| !text.trim().is_empty());
        let telemetry = self.telemetry_export_configured()?;
        Ok(listed()
            .into_iter()
            .map(|mut row| {
                let (setting, enabled) = if row.control == PROVIDER_CHECKS {
                    (Some(PROVIDER_SETTING), providers)
                } else if row.control == UPDATE_CHECKS {
                    (Some(UPDATE_SETTING), updates)
                } else if row.control.contains(PULLS_SETTING) {
                    (Some(PULLS_SETTING), pulls)
                } else if row.control.contains(AUTO_PULL_SETTING) {
                    (Some(AUTO_PULL_SETTING), auto_pull)
                } else if row.control == TELEMETRY_CONTROL {
                    (Some(TELEMETRY_SETTING), telemetry)
                } else if row.control.contains(TITLES_SETTING) {
                    (Some(TITLES_SETTING), titles)
                } else if row.control.contains(BRANCH_SETTING) {
                    (Some(BRANCH_SETTING), custom_branch)
                } else {
                    (None, false)
                };
                row.setting = setting.map(str::to_owned);
                row.enabled = enabled;
                row
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::listed;

    /// The app data-handling notice, read at compile time. Forward slashes are
    /// fine in `include_str!` on Windows too.
    const NOTICE: &str = include_str!("../../../../web/src/product/dataNotice/appDataNotice.txt");

    /// Lowercase, with every run of whitespace (including CRLF and the notice's
    /// line wraps) collapsed to one space, so the match ignores layout and case.
    fn flat(text: &str) -> String {
        text.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    }

    /// Section 4 of the notice: from its heading up to the heading of section 5.
    fn section_four() -> String {
        let start = NOTICE
            .find("\n4. WHAT THE APP REQUESTS WITHOUT ASKING")
            .expect("appDataNotice.txt must keep a section headed `4. WHAT THE APP REQUESTS WITHOUT ASKING`");
        let rest = &NOTICE[start + 1..];
        let end = rest
            .find("\n5. ")
            .expect("appDataNotice.txt must keep a section 5 heading after section 4");
        flat(&rest[..end])
    }

    /// The notice must state every automatic request in `listed()`. A row's
    /// purpose must appear in section 4 verbatim, and so must each host it
    /// names (a comma-separated host column counts as several hosts), ignoring
    /// case and line wrapping. The notice may add detail around a host, such as
    /// "the thread's engine, for an engine that answers a one-off request".
    #[test]
    fn data_notice_lists_every_network_request() {
        let section = section_four();
        let mut missing = Vec::new();
        for row in listed() {
            if !section.contains(&flat(&row.purpose)) {
                missing.push(format!("purpose {:?}", row.purpose));
            }
            for host in row.host.split(',').map(flat).filter(|h| !h.is_empty()) {
                if !section.contains(&host) {
                    missing.push(format!("host {host:?} (row {:?})", row.purpose));
                }
            }
        }
        assert!(
            missing.is_empty(),
            "section 4 of web/src/product/dataNotice/appDataNotice.txt no longer matches \
             listed() in crates/orbyn-core/src/governance/network.rs. Missing: {}. \
             Update the notice's section 4 and its version line in the same \
             change as the inventory.",
            missing.join("; ")
        );
    }
}
