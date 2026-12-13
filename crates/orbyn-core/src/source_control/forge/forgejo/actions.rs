//! Browser URLs carry a repository-local run index and a zero-based job
//! position. Neither is an API ID. Verify both against fresh Actions evidence
//! before offering a job operation. Older servers retain the status link.

use super::{
    Repository,
    reads::{check_url, head, statuses},
};
use crate::error::{CoreError, Result};
use crate::util::{json::field, sha256_hex};
use orbyn_contracts::PullCheck;
use serde_json::{Value, json};
use std::path::Path;

const MAX_RUN_LOOKUPS: usize = 8;
const PREFIX: &str = "forgejo-job-";

struct Job {
    id: u64,
    attempt: u64,
    selector: String,
    writable: bool,
}

fn unavailable() -> CoreError {
    CoreError::Unsupported("This job cannot be verified for the current pull request. Refresh or open the check on Forgejo.".into())
}

fn number(value: &Value) -> Option<u64> {
    value.as_u64().filter(|id| *id > 0)
}

fn run_number(repo: &Repository<'_>, url: &str) -> Option<u64> {
    let root = format!("{}/{}/actions/runs/", repo.base, repo.repo);
    let (index, job) = url.strip_prefix(&root)?.split_once("/jobs/")?;
    let run = index.parse::<u64>().ok()?;
    let pos = job.parse::<u64>().ok()?;
    (run > 0 && run.to_string() == index && pos.to_string() == job).then_some(run)
}

fn validate_run(repo: &Repository<'_>, pull: &Value, run: &Value, index: u64) -> Option<u64> {
    let sha = head(pull).ok()?;
    let repo_id = number(&pull["base"]["repo"]["id"])?;
    let pr = number(&pull["number"])?;
    let payload: Value = serde_json::from_str(field(run, "event_payload")).ok()?;
    let event_pull = &payload["pull_request"];
    if !crate::source_control::forge::crew::is_commit(field(&pull["base"], "sha"))
        || field(&pull["head"], "ref").is_empty()
        || field(&pull["base"], "ref").is_empty()
        || run["index_in_repo"] != index
        || run["html_url"] != format!("{}/{}/actions/runs/{index}", repo.base, repo.repo)
        || run["repository"]["id"] != repo_id
        || !field(&run["repository"], "full_name").eq_ignore_ascii_case(repo.repo())
        || run["commit_sha"] != sha
        || run["trigger_event"] != "pull_request"
        || run["is_fork_pull_request"] != false
        || run["need_approval"] != false
        || run["status"] != "failure"
        || pull["head"]["repo"]["id"] != repo_id
        || event_pull["number"] != pr
        || event_pull["head"]["sha"] != sha
        || event_pull["head"]["repo"]["id"] != repo_id
        || event_pull["base"]["repo"]["id"] != repo_id
        || event_pull["base"]["ref"] != pull["base"]["ref"]
        || event_pull["head"]["ref"] != pull["head"]["ref"]
    {
        return None;
    }
    number(&run["id"])
}

fn identify(
    repo: &Repository<'_>,
    pull: &Value,
    run: &Value,
    job: &Value,
    url: &str,
    context: &str,
) -> Option<Job> {
    let run_id = validate_run(repo, pull, run, run_number(repo, url)?)?;
    let id = number(&job["id"])?;
    let attempt = number(&job["attempt"])?;
    let repo_id = number(&job["repo_id"])?;
    let task_id = number(&job["task_id"])?;
    let name = field(job, "name");
    if job["run_id"] != run_id
        || run["repository"]["id"] != repo_id
        || job["status"] != "failure"
        || job["html_url"] != format!("{url}/attempt/{attempt}")
        || name.is_empty()
        || !context.ends_with(&format!(" / {name} (pull_request)"))
    {
        return None;
    }
    let binding = json!([
        repo.base,
        repo.repo,
        repo.user,
        repo_id,
        pull["number"],
        pull["head"]["sha"],
        pull["base"]["sha"],
        run_id,
        id,
        attempt,
        task_id,
        context
    ]);
    Some(Job {
        id,
        attempt,
        selector: format!("{PREFIX}{}", sha256_hex(binding.to_string().as_bytes())),
        writable: run["repository"]["permissions"]["push"] == true
            && pull["state"] == "open"
            && pull["merged"] == false,
    })
}

async fn lookup(repo: &Repository<'_>, pull: &Value, url: &str, context: &str) -> Result<Job> {
    let index = run_number(repo, url).ok_or_else(unavailable)?;
    let sha = head(pull)?;
    let runs = repo
        .get(&format!(
            "actions/runs?run_number={index}&head_sha={sha}&limit=2"
        ))
        .await?;
    let [run] = runs["workflow_runs"]
        .as_array()
        .ok_or_else(unavailable)?
        .as_slice()
    else {
        return Err(unavailable());
    };
    let run_id = validate_run(repo, pull, run, index).ok_or_else(unavailable)?;
    let jobs = repo.array(&format!("actions/runs/{run_id}/jobs")).await?;
    let mut matches = jobs
        .iter()
        .filter_map(|job| identify(repo, pull, run, job, url, context));
    let job = matches.next().ok_or_else(unavailable)?;
    if matches.next().is_some() {
        return Err(unavailable());
    }
    Ok(job)
}

pub(super) async fn annotate(repo: &Repository<'_>, pull: &Value, checks: &mut [PullCheck]) {
    // Reading commit statuses remains useful without Actions permissions.
    let mut budget = MAX_RUN_LOOKUPS;
    for check in checks {
        check.can_view_log = Some(false);
        check.can_rerun = Some(false);
        if check.state != "fail" || budget == 0 {
            continue;
        }
        let Some(url) = check
            .url
            .as_deref()
            .filter(|s| run_number(repo, s).is_some())
        else {
            continue;
        };
        budget -= 1;
        if let Ok(job) = lookup(repo, pull, url, &check.name).await {
            check.action_selector = Some(job.selector);
            check.can_view_log = Some(true);
            check.can_rerun = Some(job.writable);
        }
    }
}

async fn selected(repo: &Repository<'_>, pr: u64, selector: &str) -> Result<Job> {
    if !selector
        .strip_prefix(PREFIX)
        .is_some_and(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(unavailable());
    }
    let pull = repo.pull(pr).await?;
    let mut budget = MAX_RUN_LOOKUPS;
    for row in statuses(repo, &pull).await? {
        if !matches!(field(&row, "status"), "failure" | "error") || budget == 0 {
            continue;
        }
        let Some(url) =
            check_url(repo, field(&row, "target_url")).filter(|s| run_number(repo, s).is_some())
        else {
            continue;
        };
        budget -= 1;
        let Ok(job) = lookup(repo, &pull, &url, field(&row, "context")).await else {
            continue;
        };
        if job.selector == selector {
            let latest = repo.pull(pr).await?;
            if latest["head"]["ref"] != pull["head"]["ref"]
                || latest["base"]["ref"] != pull["base"]["ref"]
                || latest["head"]["sha"] != pull["head"]["sha"]
                || latest["base"]["sha"] != pull["base"]["sha"]
                || latest["state"] != pull["state"]
                || latest["merged"] != pull["merged"]
                || latest["head"]["repo"]["id"] != pull["head"]["repo"]["id"]
                || latest["base"]["repo"]["id"] != pull["base"]["repo"]["id"]
            {
                return Err(CoreError::PullHeadChanged);
            }
            return Ok(job);
        }
    }
    Err(unavailable())
}

pub(in super::super) async fn job_log(cwd: &Path, pr: u64, selector: &str) -> Result<String> {
    let repo = Repository::open(cwd).await?;
    let job = selected(&repo, pr, selector).await?;
    repo.raw(&format!(
        "actions/jobs/{}/logs?attempt={}",
        job.id, job.attempt
    ))
    .await
}

pub(in super::super) async fn rerun_job(cwd: &Path, pr: u64, selector: &str) -> Result<()> {
    let repo = Repository::open(cwd).await?;
    let job = selected(&repo, pr, selector).await?;
    if !job.writable {
        return Err(unavailable());
    }
    let (status, response) = repo
        .request_with_status(
            "POST",
            &format!("repos/{}/actions/jobs/{}/rerun", repo.repo(), job.id),
            None,
        )
        .await?;
    if status != Some(204) || !response.trim().is_empty() {
        return Err(CoreError::Git(
            "Forgejo did not confirm this retry. Refresh the check before trying again.".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "https://ci.example:8443/git/org/repo/actions/runs/4/jobs/0";
    const NAME: &str = "Build / Linux (pull_request)";

    #[test]
    fn native_action_requires_matching_event_attempt_and_job() {
        let repo = Repository {
            cwd: Path::new("."),
            base: "https://ci.example:8443/git".into(),
            repo: "org/repo".into(),
            user: "ada".into(),
        };
        let head = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let pull = json!({"number":5,"state":"open","merged":false,
            "head":{"sha":head,"repo":{"id":6},"ref":"fix"},
            "base":{"sha":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","repo":{"id":6},"ref":"main"}});
        let run = json!({"id":414,"index_in_repo":4,"html_url":"https://ci.example:8443/git/org/repo/actions/runs/4",
            "commit_sha":head,"trigger_event":"pull_request","need_approval":false,"is_fork_pull_request":false,
            "event_payload":json!({"pull_request":pull}).to_string(),
            "repository":{"id":6,"full_name":"org/repo","permissions":{"push":true}},"status":"failure"});
        let job = json!({"id":919,"run_id":414,"repo_id":6,"status":"failure","name":"Linux","attempt":2,
            "task_id":118,"html_url":format!("{URL}/attempt/2")});
        let selected = identify(&repo, &pull, &run, &job, URL, NAME).unwrap();
        assert!(selected.writable);
        assert_eq!((selected.id, selected.attempt), (919, 2));
        for url in [
            URL.replace(":8443", ""),
            URL.replace("/4/", "/414/"),
            URL.replace("/0", "/919"),
            format!("{URL}?x=1"),
        ] {
            assert!(identify(&repo, &pull, &run, &job, &url, NAME).is_none());
        }
        for (key, value) in [
            ("need_approval", json!(true)),
            ("is_fork_pull_request", json!(true)),
            ("trigger_event", json!("push")),
            ("event_payload", json!("{}")),
            ("commit_sha", json!("stale")),
        ] {
            let mut changed = run.clone();
            changed[key] = value;
            assert!(
                identify(&repo, &pull, &changed, &job, URL, NAME).is_none(),
                "{key}"
            );
        }
        let mut fork = pull.clone();
        fork["head"]["repo"]["id"] = json!(7);
        assert!(identify(&repo, &fork, &run, &job, URL, NAME).is_none());
        let mut changed = run.clone();
        changed["event_payload"] = json!(json!({"pull_request":fork}).to_string());
        assert!(identify(&repo, &pull, &changed, &job, URL, NAME).is_none());
        changed = run.clone();
        changed["repository"]["permissions"]["push"] = json!(false);
        assert!(
            !identify(&repo, &pull, &changed, &job, URL, NAME)
                .unwrap()
                .writable
        );
        let mut next = job.clone();
        next["attempt"] = json!(3);
        assert!(identify(&repo, &pull, &run, &next, URL, NAME).is_none());
        next["html_url"] = json!(format!("{URL}/attempt/3"));
        assert_ne!(
            identify(&repo, &pull, &run, &next, URL, NAME)
                .unwrap()
                .selector,
            selected.selector
        );
        next["run_id"] = json!(4);
        assert!(identify(&repo, &pull, &run, &next, URL, NAME).is_none());
    }
}
