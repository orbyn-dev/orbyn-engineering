//! Minimal Planner view. Never serialize a project, thread or forge row directly.
mod refresh;
use crate::source_control::forge::{Forge, PullFilter};
use crate::{Core, error::Result, util::now};
use orbyn_contracts::{Project, PullRequest, RunState};
pub(super) use refresh::Retained;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

#[derive(Serialize)]
pub struct Progress {
    version: u8,
    generated_at: String,
    truncated: bool,
    projects: Vec<ProjectName>,
    items: Vec<Item>,
}

#[derive(Serialize)]
struct ProjectName {
    id: String,
    name: String,
}

#[derive(Clone, Serialize)]
struct Item {
    #[serde(skip)]
    forge: Option<Forge>,
    key: String,
    project_id: String,
    kind: &'static str,
    title: String,
    state: &'static str,
    number: Option<u64>,
    url: Option<String>,
    updated_at: String,
    merged_at: Option<String>,
}

fn thread_state(state: Option<RunState>) -> &'static str {
    match state {
        Some(RunState::AwaitingApproval) => "needs_you",
        Some(RunState::Starting | RunState::Running | RunState::Admitted) => "running",
        Some(RunState::Failed | RunState::Interrupted) => "failed",
        Some(RunState::Completed | RunState::Cancelled) => "closed",
        None => "open",
    }
}

// A key names the repository, never a checkout or a branch. Only accept
// browser links for this pull. Drop credentials, queries and fragments.
fn pull_item(project_id: String, pull: PullRequest) -> Option<Item> {
    let url = reqwest::Url::parse(&pull.url).ok()?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || pull.number == 0
    {
        return None;
    }
    let path = url.path().trim_matches('/');
    let (base, id) = path.rsplit_once('/')?;
    if id.parse::<u64>().ok()? != pull.number {
        return None;
    }
    let (repo, kind) = base.rsplit_once('/')?;
    let (repo, forge) = match kind {
        "pull" => (repo, Forge::GitHub),
        "pulls" => (repo, Forge::Forgejo),
        "pullrequest" => (repo, Forge::Azure),
        "merge_requests" => (repo.strip_suffix("/-").unwrap_or(repo), Forge::GitLab),
        _ => return None,
    };
    if !repo.contains('/') || repo.split('/').any(str::is_empty) {
        return None;
    }
    let state = match pull.state.as_str() {
        "merged" => "merged",
        "closed" => "closed",
        "open"
            if !pull.draft && !matches!(pull.checks_state.as_deref(), Some("fail" | "pending")) =>
        {
            "needs_you"
        }
        "open" => "open",
        _ => return None,
    };
    Some(Item {
        forge: Some(forge),
        key: format!("pull:{repo}#{}", pull.number),
        project_id,
        kind: "pull",
        title: crate::redaction::redact(&pull.title),
        state,
        number: Some(pull.number),
        url: Some(url.into()),
        updated_at: pull.updated_at?,
        merged_at: pull
            .merged_at
            .filter(|t| state == "merged" && OffsetDateTime::parse(t, &Rfc3339).is_ok()),
    })
}

fn normalized(text: &str) -> String {
    let text = text
        .trim()
        .trim_start_matches(|c: char| c.is_whitespace() || "#>-*+".contains(c));
    let numbered = text.trim_start_matches(|c: char| c.is_ascii_digit());
    let text = numbered
        .strip_prefix(['.', ')'])
        .filter(|s| numbered.len() < text.len() && s.starts_with(char::is_whitespace))
        .unwrap_or(text);
    let text = text.trim_matches(['*', '_', '`', '"', '\'', ' ']);
    text.strip_suffix("...")
        .or_else(|| text.strip_suffix('\u{2026}'))
        .unwrap_or(text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

impl Core {
    fn progress_title(&self, id: &str) -> String {
        if let Ok((title, message)) = self.store.progress_title(id) {
            let prompt = normalized(&message);
            let name = normalized(&title);
            if !name.is_empty() && !prompt.is_empty() && !prompt.contains(&name) {
                return crate::redaction::redact(&title);
            }
        }
        "New thread".into()
    }

    fn cached_progress_pulls(
        self: &Arc<Self>,
        projects: &[Project],
        mut add: impl FnMut(Item),
    ) -> Result<()> {
        let disabled = self.disabled_source_control_hosts()?;
        let trusted: Vec<_> = projects.iter().filter(|p| p.trusted && p.is_git).collect();
        let covered: HashSet<_> = trusted
            .iter()
            .filter(|p| !p.scratch && !p.library)
            .map(|p| p.id.as_str())
            .collect();
        let allowed = |row: &Item| {
            covered.contains(row.project_id.as_str())
                && row
                    .forge
                    .is_some_and(|forge| !disabled.iter().any(|host| host == forge.id()))
        };
        for state in ["all", "open", "closed", "merged"] {
            let filter = PullFilter {
                state: state.into(),
                search: None,
                author: None,
                label: None,
                head: None,
            };
            let key = super::list_key::all(trusted.iter().copied(), &filter, &disabled);
            if state == "all"
                && let Some(rows) =
                    self.with_planner_grant(|| self.retained_pulls(&key, &filter, allowed))
            {
                rows.into_iter().for_each(&mut add);
            }
            let mut push = |id, pull| {
                if let Some(item) = pull_item(id, pull).filter(allowed) {
                    add(item)
                }
            };
            if let Some(list) = self.scm_reads.list.peek(&key) {
                for row in list.pulls {
                    push(row.project_id, row.pull);
                }
            }
            for project in &trusted {
                if project.library {
                    continue;
                }
                let key = super::list_key::project(project, &filter, &disabled);
                if let Some(list) = self.scm_reads.project_list.peek(&key) {
                    for pull in list {
                        push(project.id.clone(), pull);
                    }
                }
            }
        }
        Ok(())
    }

    pub fn planner_progress(self: &Arc<Self>, since: Option<OffsetDateTime>) -> Result<Progress> {
        let projects = self.projects()?;
        let visible: HashSet<_> = projects
            .iter()
            .filter(|p| !p.scratch && !p.library)
            .map(|p| p.id.as_str())
            .collect();
        let mut rows = HashMap::new();
        let mut add = |item: Item| {
            if !visible.contains(item.project_id.as_str()) {
                return;
            }
            let Ok(at) = OffsetDateTime::parse(&item.updated_at, &Rfc3339) else {
                return;
            };
            if since.is_some_and(|s| at < s) {
                return;
            }
            let key = item.key.clone();
            if rows.get(&key).is_none_or(|(old, _)| at >= *old) {
                rows.insert(key, (at, item));
            }
        };
        for thread in self.store.progress_threads()? {
            add(Item {
                forge: None,
                key: format!("thread:{}", thread.id),
                project_id: thread.project_id,
                kind: "thread",
                title: String::new(),
                state: thread_state(thread.last_run_state),
                number: None,
                url: None,
                updated_at: thread.updated_at,
                merged_at: None,
            });
        }
        self.cached_progress_pulls(&projects, add)?;
        let mut rows: Vec<_> = rows.into_values().collect();
        rows.sort_unstable_by(|(a, x), (b, y)| b.cmp(a).then_with(|| x.key.cmp(&y.key)));
        Ok(Progress {
            version: 1,
            generated_at: now(),
            truncated: rows.len() > 200,
            projects: projects
                .iter()
                .filter(|p| visible.contains(p.id.as_str()))
                .map(|p| ProjectName {
                    id: p.id.clone(),
                    name: crate::redaction::redact(&p.name),
                })
                .collect(),
            items: rows
                .into_iter()
                .take(200)
                .map(|(_, mut item)| {
                    if let Some(id) = item.key.strip_prefix("thread:") {
                        item.title = self.progress_title(id);
                    }
                    item
                })
                .collect(),
        })
    }
}

#[cfg(test)]
mod refresh_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;
    #[tokio::test]
    async fn planner_reads_only_live_cached_pulls() {
        let dir = crate::testing::TempDir::new();
        let mut config =
            crate::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Arc::new(Core::open(config).unwrap());
        let path = dir.path().join("repo").to_string_lossy().into_owned();
        let project = core
            .store
            .add_project(crate::store::NewProject {
                path: &path,
                name: "orbyn-planner",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "test").unwrap();
        let filter = PullFilter {
            state: "all".into(),
            search: None,
            author: None,
            label: None,
            head: None,
        };
        let key = crate::util::swr::key(&[&project.id, &format!("{filter:?}"), &path, ""]);
        let at = "2026-12-29T15:20:00Z";
        let url = "https://github.com/orbyn-dev/orbyn-planner/pull/251";
        let mut merged=serde_json::from_value::<orbyn_contracts::PullRequest>(json!({"number":251,"head":"private","base":"main","title":"","url":"","state":"merged"})).unwrap();
        merged.title = "Today project cards".into();
        merged.state = "merged".into();
        merged.updated_at = Some(at.into());
        merged.merged_at = Some(at.into());
        merged.url = url.into();
        let mut rows = vec![merged.clone()];
        for (number, draft, checks) in [
            (252, false, "pass"),
            (253, true, "pass"),
            (254, false, "fail"),
            (255, false, "pending"),
        ] {
            let mut row = merged.clone();
            row.number = number;
            row.state = "open".into();
            row.merged_at = None;
            row.url = format!("https://github.com/orbyn-dev/orbyn-planner/pull/{number}");
            row.updated_at = Some(at.into());
            row.draft = draft;
            row.checks_state = Some(checks.into());
            rows.push(row);
        }
        let all_key = crate::util::swr::key(&[
            "all",
            &format!("{filter:?}"),
            &format!("{}={path}", project.id),
            "",
        ]);
        core.scm_reads.list.put(
            &all_key,
            orbyn_contracts::PullList {
                pulls: vec![orbyn_contracts::PullListEntry {
                    project_id: project.id.clone(),
                    pull: merged.clone(),
                }],
                failed: vec![],
            },
        );
        merged.url = "http://github.com/orbyn-dev/orbyn-planner/pull/251".into();
        rows.push(merged);
        core.scm_reads.project_list.put(&key, rows);
        let read = || serde_json::to_value(core.planner_progress(None).unwrap()).unwrap();
        let items = read()["items"].clone();
        assert_eq!(items.as_array().unwrap().len(), 5);
        assert_eq!(
            items[0],
            json!({"key":"pull:orbyn-dev/orbyn-planner#251","project_id":project.id,"kind":"pull","title":"Today project cards","state":"merged","number":251,"url":url,"updated_at":at,"merged_at":at})
        );
        assert_eq!(items[1]["state"], "needs_you");
        for i in 2..5 {
            assert_eq!(items[i]["state"], "open");
        }
        core.scm_reads.project_list.age_all(Duration::from_secs(61));
        assert_eq!(read()["items"].as_array().unwrap().len(), 1);
        core.scm_reads.list.age_all(Duration::from_secs(61));
        assert_eq!(read()["items"], json!([]));
    }
}
