//! Whether a forge CLI is installed and signed in, who the signed-in person is, and
//! what that person's own CLI says they starred.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use orbyn_host::process::resolve;
use serde_json::Value;
use tokio::process::Command;

use super::Forge;
use super::parse::person;
use super::process::{call_json, gt_version_supported, spawn, use_gt};

/// A fixed, read-only product-repository check through the person's own CLI.
/// Missing sign-in and unavailable tools are not a reason to interrupt a send.
pub async fn repository_star_status(data_dir: &Path) -> orbyn_contracts::RepositoryStarStatus {
    let starred = async {
        let resolved = resolve("gh")?;
        let mut command = Command::new(resolved.program);
        command
            .args(resolved.prefix)
            .args([
                "api",
                "--method",
                "GET",
                "--hostname",
                "github.com",
                "user/starred/orbyn-dev/orbyn-engineering",
                "--silent",
            ])
            .current_dir(data_dir)
            .env("GH_PROMPT_DISABLED", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        orbyn_host::child_env::for_tool(command.as_std_mut());
        let mut child = orbyn_host::process::ManagedChild::spawn(command).ok()?;
        match tokio::time::timeout(Duration::from_secs(3), child.wait()).await {
            Ok(Ok(status)) => Some(status.success()),
            _ => {
                child.terminate();
                let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
                None
            }
        }
    }
    .await
    .unwrap_or(false);
    orbyn_contracts::RepositoryStarStatus { starred }
}

fn initial_status(forge: Forge) -> orbyn_contracts::ForgeStatus {
    orbyn_contracts::ForgeStatus {
        id: forge.id().to_owned(),
        name: forge.name().to_owned(),
        program: forge.program().map(str::to_owned),
        installed: false,
        version: None,
        signed_in: false,
        enabled: true,
        accounts: Vec::new(),
        host_accounts: Vec::new(),
        viewer: None,
        problem: None,
    }
}

/// What the CLI says about itself, without touching a token.
pub async fn forge_status(forge: Forge) -> orbyn_contracts::ForgeStatus {
    let cwd = std::env::temp_dir();
    let mut status = initial_status(forge);
    let Some(program) = forge.program() else {
        status.problem =
            Some("Bitbucket has no command line tool, and Orbyn holds no forge tokens.".into());
        return status;
    };
    if resolve(program).is_none() {
        status.problem = Some(if forge == Forge::Forgejo {
            "Install gt 2 or later and sign in with gt auth login. For basic use, install tea."
                .into()
        } else {
            format!("Install {program} and sign in to it to use this.")
        });
        return status;
    }
    status.installed = true;
    if forge == Forge::Azure {
        azure_status(&cwd, &mut status).await;
        return status;
    }
    if let Ok(output) = spawn(forge, &cwd, &["--version"], None).await
        && output.success
    {
        status.version = output.stdout.lines().next().map(str::to_owned);
    }
    if forge == Forge::Forgejo {
        forgejo_status(&cwd, &mut status).await;
        return status;
    }
    if let Ok(output) = spawn(forge, &cwd, &["auth", "status"], None).await {
        let combined = format!("{}\n{}", output.stdout, output.stderr);
        status.signed_in = output.success;
        status.accounts = auth_accounts(&combined);
        if forge == Forge::GitHub {
            status.host_accounts = auth_host_accounts(&combined);
        }
        if output.success {
            status.viewer = viewer(forge, &cwd).await;
        }
    }
    status
}

/// Global readiness describes the CLI only. The per-repository viewer is
/// resolved separately, since an organization can use a different identity.
async fn azure_status(cwd: &Path, status: &mut orbyn_contracts::ForgeStatus) {
    let Ok(version) = call_json(Forge::Azure, cwd, &["version", "--output", "json"]).await else {
        status.problem = Some("Check the Azure CLI installation with az version.".into());
        return;
    };
    status.version = version["azure-cli"].as_str().map(str::to_owned);
    if version["extensions"]["azure-devops"]
        .as_str()
        .is_none_or(str::is_empty)
    {
        status.problem = Some(
            "Install the Azure DevOps extension with az extension add --name azure-devops.".into(),
        );
        return;
    }
    let account = call_json(
        Forge::Azure,
        cwd,
        &[
            "account",
            "show",
            "--query",
            "user.name",
            "--output",
            "json",
        ],
    )
    .await
    .ok();
    if let Some(name) = account
        .as_ref()
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        status.accounts.push(name.to_owned());
        status.signed_in = true;
    } else {
        status.problem = Some("No active Azure CLI account. Sign in with az login or check your organization’s az devops login.".into());
    }
}

async fn forgejo_status(cwd: &Path, status: &mut orbyn_contracts::ForgeStatus) {
    let gt = status.program.as_deref() == Some("gt");
    if gt && !status.version.as_deref().is_some_and(gt_version_supported) {
        status.problem = Some("Install Gitea CLI (gt 2 or later) for Forgejo API access.".into());
        return;
    }
    let args: &[&str] = if gt {
        &[
            "auth",
            "status",
            "--json",
            "host,user,active,credential_available",
        ]
    } else {
        &["login", "list", "--output", "json"]
    };
    let rows = call_json(Forge::Forgejo, cwd, args).await.ok();
    status.accounts = rows
        .as_ref()
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|row| {
            if gt {
                if row["active"] != true || row["credential_available"] != true {
                    return None;
                }
                let user = row["user"].as_str().filter(|name| !name.is_empty())?;
                let host = reqwest::Url::parse(row["host"].as_str()?).ok()?;
                if host.scheme() != "https"
                    || host.password().is_some()
                    || !host.username().is_empty()
                {
                    return None;
                }
                Some(format!(
                    "{user} @ {}{}",
                    host.origin().ascii_serialization(),
                    host.path().trim_end_matches('/')
                ))
            } else {
                row["name"]
                    .as_str()
                    .or_else(|| row["Name"].as_str())
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned)
            }
        })
        .collect();
    status.signed_in = !status.accounts.is_empty();
    if !status.signed_in {
        status.problem = Some(if gt {
            "Sign in to the Forgejo instance with gt auth login.".into()
        } else {
            "Sign in using tea login or install gt 2 for code review.".into()
        });
    }
}

/// Who the CLI is signed in as, so a watch can skip your own comments.
pub async fn viewer(forge: Forge, cwd: &Path) -> Option<String> {
    let args: &[&str] = match forge {
        Forge::GitHub | Forge::GitLab => &["api", "user"],
        Forge::Azure => return super::azure::viewer(cwd).await,
        Forge::Forgejo if use_gt() => return super::forgejo::viewer(cwd).await,
        _ => return None,
    };
    person(&call_json(forge, cwd, args).await.ok()?)
}

/// Picks `account NAME` out of `gh auth status`; tokens are never printed by it.
/// Failed or invalid logins are skipped so unavailable accounts are not reported as signed in.
pub(super) fn auth_accounts(output: &str) -> Vec<String> {
    let mut accounts = Vec::new();
    for line in output.lines() {
        let lower = line.to_ascii_lowercase();
        if lower.contains("failed to log in") || lower.contains("not logged in") {
            continue;
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        if let Some(index) = words.iter().position(|word| *word == "account")
            && let Some(name) = words.get(index + 1)
        {
            let name = name.trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '_');
            if !name.is_empty() && !accounts.iter().any(|known| known == name) {
                accounts.push(name.to_owned());
            }
        }
    }
    accounts
}

fn parse_auth_line_host_and_account(
    trimmed: &str,
    current_host: &Option<String>,
) -> Option<(String, String)> {
    let words: Vec<&str> = trimmed.split_whitespace().collect();
    let host = words
        .windows(2)
        .position(|pair| pair[0].eq_ignore_ascii_case("in") && pair[1].eq_ignore_ascii_case("to"))
        .and_then(|idx| words.get(idx + 2))
        .map(|host| host.trim_end_matches('.').to_ascii_lowercase())
        .filter(|host| !host.is_empty())
        .or_else(|| current_host.clone())?;
    let account = words
        .iter()
        .position(|word| word.eq_ignore_ascii_case("account"))
        .and_then(|idx| words.get(idx + 1))
        .map(|name| name.trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '_'))
        .filter(|name| !name.is_empty())?;
    Some((host, account.to_owned()))
}

/// Parses per-host accounts, their active flags, and availability from `gh auth status` output.
/// Failed or invalid logins are recorded with `available: false` and `active: false` so callers
/// never treat a host with a broken second account as an unambiguous single-account setup.
pub fn auth_host_accounts(output: &str) -> Vec<orbyn_contracts::ForgeHostAccount> {
    let mut current_host: Option<String> = None;
    let mut current_account_index: Option<usize> = None;
    let mut host_accounts: Vec<orbyn_contracts::ForgeHostAccount> = Vec::new();

    for raw_line in output.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            current_account_index = None;
            continue;
        }
        // Top-level host header lines have no leading whitespace and no spaces (e.g. `github.com`).
        if !raw_line.starts_with(char::is_whitespace) && !trimmed.contains(char::is_whitespace) {
            let host = trimmed.trim_end_matches('.').to_ascii_lowercase();
            if host.contains('.') || host == "localhost" {
                current_host = Some(host);
                current_account_index = None;
                continue;
            }
        }

        let lower = trimmed.to_ascii_lowercase();
        if lower.contains("failed to log in") || lower.contains("not logged in") {
            if let Some((host, account)) = parse_auth_line_host_and_account(trimmed, &current_host)
            {
                current_host = Some(host.clone());
                if !host_accounts.iter().any(|entry| {
                    entry.host.eq_ignore_ascii_case(&host)
                        && entry.account.eq_ignore_ascii_case(&account)
                }) {
                    host_accounts.push(orbyn_contracts::ForgeHostAccount {
                        host,
                        account,
                        active: false,
                        available: false,
                    });
                }
            }
            current_account_index = None;
            continue;
        }

        if let Some(active_rest) = lower
            .strip_prefix("- active account:")
            .or_else(|| lower.strip_prefix("active account:"))
        {
            if let Some(index) = current_account_index {
                let value = active_rest.trim();
                if value == "true" {
                    host_accounts[index].active = true;
                } else if value == "false" {
                    host_accounts[index].active = false;
                }
            }
            continue;
        }

        if lower.contains("logged in to") {
            if let Some((host, account)) = parse_auth_line_host_and_account(trimmed, &current_host)
            {
                current_host = Some(host.clone());
                if let Some(existing) = host_accounts.iter().position(|entry| {
                    entry.host.eq_ignore_ascii_case(&host)
                        && entry.account.eq_ignore_ascii_case(&account)
                }) {
                    host_accounts[existing].available = true;
                    current_account_index = Some(existing);
                } else {
                    host_accounts.push(orbyn_contracts::ForgeHostAccount {
                        host,
                        account,
                        active: true,
                        available: true,
                    });
                    current_account_index = Some(host_accounts.len() - 1);
                }
            } else {
                current_account_index = None;
            }
        }
    }

    host_accounts
}

/// One page of the person's starred repositories: the most a read returns.
const STARRED_PAGE: usize = 100;
/// A starred-list read stays short: a CLI that hangs must not hold a request.
const STARRED_TIMEOUT: Duration = Duration::from_secs(10);

/// The signed-in person's starred GitHub repositories through their own CLI. This
/// is the same `/user/starred` resource the fixed star check reads, one page of
/// it. A missing tool, a signed-out login or a failed read is `unavailable`,
/// never an empty list.
pub async fn starred_repositories(cwd: &Path) -> orbyn_contracts::StarredRepositories {
    let page = format!("user/starred?per_page={STARRED_PAGE}");
    let args = ["api", page.as_str(), "--hostname", "github.com"];
    let output =
        match tokio::time::timeout(STARRED_TIMEOUT, spawn(Forge::GitHub, cwd, &args, None)).await {
            Err(_) => return unavailable("The GitHub CLI did not answer in time."),
            Ok(Err(error)) => {
                let reason = match error {
                    orbyn_util::error::CoreError::Unsupported(message)
                    | orbyn_util::error::CoreError::Git(message) => message,
                    _ => "The GitHub CLI could not start. Check that it is installed.".to_owned(),
                };
                return unavailable(&reason);
            }
            Ok(Ok(output)) if !output.success => {
                let reason = orbyn_util::util::tail(&output.stderr, 1024);
                let reason = reason.trim();
                return unavailable(if reason.is_empty() {
                    "The GitHub CLI could not read your starred repositories."
                } else {
                    reason
                });
            }
            Ok(Ok(output)) => output,
        };
    let rows = match serde_json::from_str::<serde_json::Value>(&output.stdout) {
        Ok(serde_json::Value::Array(rows)) => rows,
        _ => {
            return unavailable(
                "The GitHub CLI answered with something other than a starred list.",
            );
        }
    };
    // A full page may hide older stars: say so rather than present a partial list as all.
    let truncated = rows.len() >= STARRED_PAGE;
    orbyn_contracts::StarredRepositories {
        repositories: rows.iter().filter_map(starred_repository).collect(),
        truncated,
        unavailable: None,
    }
}

fn unavailable(reason: &str) -> orbyn_contracts::StarredRepositories {
    orbyn_contracts::StarredRepositories {
        repositories: Vec::new(),
        truncated: false,
        unavailable: Some(reason.to_owned()),
    }
}

/// One row of the forge's starred list. A row the CLI printed without the name or
/// address the app shows is left out rather than shown half empty.
fn starred_repository(row: &serde_json::Value) -> Option<orbyn_contracts::StarredRepository> {
    let full_name = row["full_name"].as_str().filter(|name| !name.is_empty())?;
    let (owner, name) = full_name.split_once('/')?;
    if owner.is_empty() || name.is_empty() || name.contains('/') {
        return None;
    }
    let url = row["html_url"].as_str().filter(|url| !url.is_empty())?;
    Some(orbyn_contracts::StarredRepository {
        owner: owner.to_owned(),
        name: name.to_owned(),
        full_name: full_name.to_owned(),
        url: url.to_owned(),
        description: row["description"].as_str().map(str::to_owned),
        private: row["private"].as_bool().unwrap_or_default(),
        archived: row["archived"].as_bool().unwrap_or_default(),
        default_branch: row["default_branch"].as_str().map(str::to_owned),
        language: row["language"].as_str().map(str::to_owned),
        stars: u32::try_from(row["stargazers_count"].as_u64().unwrap_or(0)).unwrap_or(u32::MAX),
    })
}

#[cfg(test)]
mod starred_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_starred_row_needs_the_name_and_address_the_app_shows() {
        assert!(starred_repository(&json!({"full_name": "o/r"})).is_none());
        assert!(
            starred_repository(&json!({"full_name": "o", "html_url": "https://github.com/o"}))
                .is_none()
        );
        let row = starred_repository(&json!({
            "full_name": "o/r",
            "html_url": "https://github.com/o/r",
            "description": null,
            "private": true,
            "archived": false,
            "default_branch": "main",
            "language": null,
            "stargazers_count": 9_000_000_000u64,
        }))
        .unwrap();
        assert_eq!(row.owner, "o");
        assert_eq!(row.name, "r");
        assert_eq!(row.stars, u32::MAX);
        assert!(row.private && !row.archived);
        assert!(row.description.is_none() && row.language.is_none());
        assert_eq!(row.default_branch.as_deref(), Some("main"));
    }
}

#[cfg(test)]
mod readiness_tests {
    use super::*;
    use crate::forge::with_crew_fixture;
    use std::sync::Arc;

    #[tokio::test]
    async fn azure_cli_without_the_extension_is_not_ready() {
        let mut status = initial_status(Forge::Azure);
        with_crew_fixture(
            Arc::new(|forge, _, args| {
                assert_eq!(forge, Forge::Azure);
                assert_eq!(args, ["version", "--output", "json"]);
                Ok(r#"{"azure-cli":"2.1","extensions":{}}"#.into())
            }),
            azure_status(Path::new("."), &mut status),
        )
        .await;
        assert_eq!(status.version.as_deref(), Some("2.1"));
        assert!(!status.signed_in);
        assert!(status.problem.unwrap().contains("azure-devops"));
    }

    #[tokio::test]
    async fn azure_reports_the_selected_account_without_assuming_repository_identity() {
        let mut status = initial_status(Forge::Azure);
        with_crew_fixture(
            Arc::new(|_, _, args| match args {
                ["version", ..] => {
                    Ok(r#"{"azure-cli":"2.1","extensions":{"azure-devops":"1.0"}}"#.into())
                }
                [
                    "account",
                    "show",
                    "--query",
                    "user.name",
                    "--output",
                    "json",
                ] => Ok(r#""ada""#.into()),
                _ => panic!("unexpected command {args:?}"),
            }),
            azure_status(Path::new("."), &mut status),
        )
        .await;
        assert!(status.signed_in);
        assert_eq!(status.accounts, ["ada"]);
        assert_eq!(status.viewer, None);
    }

    #[tokio::test]
    async fn a_successful_gt_exit_is_insufficient_without_an_active_credential() {
        let mut status = initial_status(Forge::Forgejo);
        status.program = Some("gt".into());
        status.version = Some("gt version 2.1.0".into());
        for (reply, available) in [
            ("[]", false),
            (
                r#"[{"host":"https://codeberg.org","user":"ada","active":true,"credential_available":false}]"#,
                false,
            ),
            (
                r#"[{"host":"https://codeberg.org","user":"ada","active":false,"credential_available":true}]"#,
                false,
            ),
            (
                r#"[{"host":"https://codeberg.org","user":"ada","active":true,"credential_available":true}]"#,
                true,
            ),
        ] {
            with_crew_fixture(
                Arc::new(move |_, _, args| {
                    assert_eq!(
                        args,
                        [
                            "auth",
                            "status",
                            "--json",
                            "host,user,active,credential_available"
                        ]
                    );
                    Ok(reply.to_owned())
                }),
                forgejo_status(Path::new("."), &mut status),
            )
            .await;
            assert_eq!(status.signed_in, available);
            assert_eq!(status.accounts.len(), usize::from(available));
        }
    }
}
