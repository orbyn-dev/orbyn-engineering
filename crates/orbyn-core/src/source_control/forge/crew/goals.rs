//! Goal-only destinations. These identities never enter the automated merge queue.
//! Azure can create an explicit draft. Forgejo can verify an existing PR only.
//! Neither supplies Crew's combined-state and independent review proofs here.
use super::super::{azure::Target, create::check_branch_operand, forgejo::Repository};
use super::{
    CrewPullReceipt, CrewRepository, Forge, Path, Result, Value, commit, crew_find_pull, crew_pull,
    invalid, string,
};

fn azure_pin(target: &Target) -> Result<CrewRepository> {
    let org = target
        .organization
        .strip_prefix("https://dev.azure.com/")
        .ok_or_else(|| invalid("Azure organization"))?;
    Ok(CrewRepository {
        forge: Forge::Azure,
        host: "dev.azure.com".into(),
        repository: format!("{org}/{}/_git/{}", target.project, target.repository)
            .to_ascii_lowercase(),
    })
}

async fn pinned_azure(repo: &CrewRepository, cwd: &Path) -> Result<Target> {
    let target = Target::resolve(cwd).await?;
    if azure_pin(&target)? != *repo {
        return Err(invalid("Azure repository changed"));
    }
    Ok(target)
}

async fn forgejo_pin(api: &Repository<'_>) -> Result<(CrewRepository, u64)> {
    let row = api.get("").await?;
    let id = row["id"]
        .as_u64()
        .filter(|id| *id > 0)
        .ok_or_else(|| invalid("Forgejo repository identity"))?;
    let browser = api.browser_url(1);
    let url = browser
        .strip_suffix("/pulls/1")
        .ok_or_else(|| invalid("Forgejo URL"))?;
    if !string(&row, "full_name")?.eq_ignore_ascii_case(api.repo())
        || !string(&row, "html_url")?.eq_ignore_ascii_case(url)
    {
        return Err(invalid("Forgejo repository mismatch"));
    }
    let (host, path) = url
        .strip_prefix("https://")
        .and_then(|v| v.split_once('/'))
        .ok_or_else(|| invalid("Forgejo host"))?;
    Ok((
        CrewRepository {
            forge: Forge::Forgejo,
            host: host.into(),
            repository: format!("{path}?id={id}"),
        },
        id,
    ))
}

// Azure's standard clone URL uses the organization name as a username.
// Never allow an arbitrary username or password to reach a Crew push.
fn azure_login_allowed(remote: &str) -> bool {
    let Some((authority, path)) = remote
        .strip_prefix("https://")
        .and_then(|rest| rest.split_once('/'))
    else {
        return true;
    };
    let Some((user, host)) = authority.split_once('@') else {
        return true;
    };
    host.trim_end_matches(":443")
        .eq_ignore_ascii_case("dev.azure.com")
        && !user.is_empty()
        && user.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        && path
            .split('/')
            .next()
            .is_some_and(|org| org.eq_ignore_ascii_case(user))
}

pub(crate) async fn repository(forge: Forge, cwd: &Path, remote: &str) -> Result<CrewRepository> {
    match forge {
        Forge::Azure => {
            if !azure_login_allowed(remote) {
                return Err(invalid("Use a credential-free Azure origin"));
            }
            azure_pin(&Target::resolve_remote(cwd, remote).await?)
        }
        Forge::Forgejo if !super::super::process::gt_ready(cwd).await => {
            Err(invalid("Forgejo PR verification requires gt 2 or later."))
        }
        Forge::Forgejo => Ok(forgejo_pin(&Repository::from_url(cwd, remote).await?)
            .await?
            .0),
        _ => CrewRepository::from_remote(remote),
    }
}

fn azure_refs(row: &Value) -> Result<(&str, &str)> {
    if !row["forkSource"].is_null() {
        return Err(invalid("Azure fork source"));
    }
    let branch = |key| {
        string(row, key)?
            .strip_prefix("refs/heads/")
            .filter(|s| !s.is_empty())
            .ok_or_else(|| invalid("Azure branch"))
    };
    Ok((branch("sourceRefName")?, branch("targetRefName")?))
}

pub(crate) async fn find(
    repo: &CrewRepository,
    cwd: &Path,
    source: &str,
    base: &str,
) -> Result<Option<u64>> {
    match repo.forge {
        Forge::Forgejo => {
            return Err(invalid(
                "Forgejo requires an existing PR number for verification. No branch was pushed.",
            ));
        }
        Forge::Azure => (),
        _ => return crew_find_pull(repo, cwd, source, base).await,
    }
    check_branch_operand(source)?;
    check_branch_operand(base)?;
    let target = pinned_azure(repo, cwd).await?;
    let rows = target
        .pr_command(
            cwd,
            "list",
            &[
                "--project",
                &target.project,
                "--repository",
                &target.repository,
                "--status",
                "all",
                "--source-branch",
                source,
                "--target-branch",
                base,
                "--top",
                "2",
            ],
        )
        .await?;
    match rows.as_array().map(Vec::as_slice) {
        Some([]) => Ok(None),
        Some([row]) if azure_refs(row)? == (source, base) => Ok(Some(target.validate(row, None)?)),
        _ => Err(invalid(
            "Reconcile ambiguous Azure pull requests before retrying.",
        )),
    }
}

pub(in crate::source_control::forge) async fn draft(
    repo: &CrewRepository,
    cwd: &Path,
    source: &str,
    title: &str,
    body: &str,
    base: &str,
) -> Result<String> {
    check_branch_operand(source)?;
    check_branch_operand(base)?;
    let target = pinned_azure(repo, cwd).await?;
    let row = target
        .pr_command(
            cwd,
            "create",
            &[
                "--project",
                &target.project,
                "--repository",
                &target.repository,
                "--source-branch",
                source,
                "--target-branch",
                base,
                "--draft",
                "true",
                &format!("--title={title}"),
                &format!("--description={body}"),
            ],
        )
        .await?;
    let n = target.validate(&row, None)?;
    if azure_refs(&row)? != (source, base) || row["isDraft"] != true || row["status"] != "active" {
        return Err(invalid("Reconcile the Azure draft before retrying."));
    }
    Ok(target.pull_url(n))
}

pub(crate) async fn receipt(
    repo: &CrewRepository,
    cwd: &Path,
    number: u64,
) -> Result<CrewPullReceipt> {
    let (source, target, head, base) = match repo.forge {
        Forge::Azure => {
            let row = pinned_azure(repo, cwd).await?.pull(cwd, number).await?;
            if row["status"] != "active"
                || row["isDraft"] != true
                || !row["autoCompleteSetBy"].is_null()
            {
                return Err(invalid(
                    "Expected an active Azure draft without auto-completion.",
                ));
            }
            let (source, target) = azure_refs(&row)?;
            (
                source.into(),
                target.into(),
                commit(&row["lastMergeSourceCommit"], "commitId")?,
                commit(&row["lastMergeTargetCommit"], "commitId")?,
            )
        }
        Forge::Forgejo => {
            let api = Repository::open(cwd).await?;
            let (pin, id) = forgejo_pin(&api).await?;
            if pin != *repo {
                return Err(invalid("Forgejo repository changed"));
            }
            let row = api.pull(number).await?;
            if row["state"] != "open"
                || row["merged"] != false
                || row["base"]["repo"]["id"] != id
                || row["head"]["repo"]["id"] != id
            {
                return Err(invalid("Expected an open same-repository Forgejo PR."));
            }
            (
                string(&row["head"], "ref")?.into(),
                string(&row["base"], "ref")?.into(),
                commit(&row["head"], "sha")?,
                commit(&row["base"], "sha")?,
            )
        }
        _ => return crew_pull(repo, cwd, number).await,
    };
    Ok(CrewPullReceipt {
        host: repo.host.clone(),
        repository: repo.repository.clone(),
        number,
        source,
        target,
        head,
        base,
        state: "open".into(),
        merge_commit: None,
        checks: Vec::new(),
    })
}

#[cfg(test)]
mod tests;

#[test]
fn azure_clone_login_must_be_the_organization_name() {
    for good in [
        "https://org@dev.azure.com/org/p/_git/r",
        "https://dev.azure.com/org/p/_git/r",
        "git@ssh.dev.azure.com:v3/org/p/r",
    ] {
        assert!(azure_login_allowed(good));
    }
    for bad in [
        "https://other@dev.azure.com/org/p/_git/r",
        "https://org:password@dev.azure.com/org/p/_git/r",
        "https://org@other.invalid/org/p/_git/r",
    ] {
        assert!(!azure_login_allowed(bad));
    }
}
