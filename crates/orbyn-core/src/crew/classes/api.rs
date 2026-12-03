//! The read-only views the routes serve: the rules at the commit, a path tester and a task's routing. They read git and the
//! ledger and change nothing. With the Crew Preview flag off none of them exists. The rules and the tester are read for a thread (its
//! working folder) or for a project (the checkout it is registered at, which has no thread); the two reads share one path.

use std::path::{Path, PathBuf};

use orbyn_contracts as wire;

use super::classify::CHANGED_RULE;
use super::pin::{self, Shown};
use super::record::{ROUTE_CLASS, Stored};
use super::{
    BUILT_IN, ClassFile, PathClasses, base_commit, classify_paths, is_linked_worktree,
    path_problem, read_class_file,
};
use crate::app::Core;
use crate::crew::EngineView;
use crate::crew::RULES_FILE;
use crate::crew::valid_id;
use crate::error::{CoreError, Result};
use crate::source_control::git::{git_hardened as git, text};

/// Paths the tester takes at once.
pub const TEST_PATHS_MAX: usize = 10;
const PATH_MAX: usize = 512;

fn engine(id: &str, views: &[EngineView]) -> wire::CrewClassEngine {
    match views.iter().find(|v| v.id.as_str() == id) {
        Some(view) => wire::CrewClassEngine {
            id: id.to_owned(),
            name: view.name.clone(),
            on_this_machine: true,
        },
        None => wire::CrewClassEngine {
            id: id.to_owned(),
            name: id.to_owned(),
            on_this_machine: false,
        },
    }
}

/// `Claude, Codex`, with an engine this machine lacks said so, or `none`.
pub(in crate::crew) fn engine_words(ids: &[String], views: &[EngineView]) -> String {
    if ids.is_empty() {
        return "none".to_owned();
    }
    ids.iter()
        .map(|id| {
            let one = engine(id, views);
            if one.on_this_machine {
                one.name
            } else {
                format!("{id} (not on this machine)")
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// What a route card says about a set of classes.
fn route_card(classes: &PathClasses, views: &[EngineView]) -> String {
    let card = route_card_base(classes, views);
    match classes.differs() {
        Some(words) => format!("{card} {words}"),
        None => card,
    }
}

fn route_card_base(classes: &PathClasses, views: &[EngineView]) -> String {
    if classes.invalid() {
        let fix = if classes.setup_problem() {
            "until this is fixed"
        } else {
            "until the file is fixed and committed"
        };
        return format!(
            "{}: {}. Every engine is blocked {fix}.",
            classes.invalid_rule(),
            classes.problem_text()
        );
    }
    let allowed = classes.allowed();
    let hits = classes.matched();
    match (hits.as_slice(), allowed) {
        ([], _) | (_, None) => format!("{BUILT_IN}: any signed-in engine can take this."),
        ([hit], Some(ids)) => {
            format!(
                "{}: {} Allowed engines: {}.",
                hit.name,
                hit.reason,
                engine_words(&ids, views)
            )
        }
        (_, Some(ids)) => {
            let names = classes.names().join(" and ");
            if ids.is_empty() {
                format!(
                    "In {names}: no engine is allowed by all of them, so nothing can take this."
                )
            } else {
                format!(
                    "In {names}: the engines all of them allow are {}.",
                    engine_words(&ids, views)
                )
            }
        }
    }
}

/// Where a class read looks, and what the view says it read.
struct ClassRoot {
    root: PathBuf,
    project_id: String,
    /// Set when the read was by thread.
    thread: Option<String>,
    /// The checkout's label, set when the read was by thread.
    worktree: Option<String>,
}

impl Core {
    async fn class_machine(&self, project_id: &str) -> Vec<EngineView> {
        self.crew_machine(Some(project_id))
            .await
            .map(|m| m.views)
            .unwrap_or_default()
    }

    /// The checkout a class read is for. A thread reads at its own working folder; a project reads at the repository checkout
    /// the project is registered at, never at a worktree path from the client, and only a trusted one (as a thread's diff is). Exactly one of the two is named.
    fn class_root(&self, thread_id: Option<&str>, project_id: Option<&str>) -> Result<ClassRoot> {
        self.crew_preview_only()?;
        match (thread_id, project_id) {
            (Some(_), Some(_)) => Err(CoreError::Invalid(
                "give thread or project, not both".into(),
            )),
            (None, None) => Err(CoreError::Invalid("thread or project is required".into())),
            (Some(id), None) => {
                valid_id(id)?;
                let thread = self.store.thread(id)?;
                let label = match &thread.worktree {
                    Some(tree) => tree.branch.clone(),
                    None => Path::new(&thread.cwd)
                        .file_name()
                        .map_or_else(|| thread.cwd.clone(), |n| n.to_string_lossy().into_owned()),
                };
                Ok(ClassRoot {
                    root: PathBuf::from(&thread.cwd),
                    project_id: thread.project_id,
                    thread: Some(thread.id),
                    worktree: Some(label),
                })
            }
            (None, Some(id)) => {
                valid_id(id)?;
                let project = self.store.project(id)?;
                if !project.trusted {
                    return Err(CoreError::FolderUntrusted);
                }
                // The project's checkout is labelled by its folder, as a thread outside a worktree is, so a page that also has a
                // thread open can tell whether the file it reads is in that thread's worktree.
                let label = Path::new(&project.path).file_name().map_or_else(
                    || project.path.clone(),
                    |n| n.to_string_lossy().into_owned(),
                );
                Ok(ClassRoot {
                    root: PathBuf::from(&project.path),
                    project_id: project.id,
                    thread: None,
                    worktree: Some(label),
                })
            }
        }
    }

    /// `GET /api/crew/classes`: the rules at the commit a task started in this thread would start from, or, with a project, at the
    /// commit of the project's own checkout. Give `thread` or `project`, one of them.
    pub async fn crew_classes_view(
        &self,
        thread_id: Option<&str>,
        project_id: Option<&str>,
    ) -> Result<wire::CrewClassesView> {
        let target = self.class_root(thread_id, project_id)?;
        let root = target.root.as_path();
        let base = base_commit(root).await;
        let file = read_class_file(root, base.as_deref()).await;
        let views = self.class_machine(&target.project_id).await;
        let differs = working_copy_differs(root, &file).await;
        let mut notes = file.notes.clone();
        match pin::show(&self.store, &target.project_id, root).await? {
            Shown::None => {}
            Shown::Side { pin, file: there } => {
                let both = PathClasses::of_file(file.clone()).with_pinned(
                    pin.name,
                    pin.commit,
                    PathClasses::of_file(there),
                );
                notes.extend(both.differs());
            }
            Shown::Blocked { reason, .. } => {
                notes.push(format!(
                    "{CHANGED_RULE}: {reason}. Every engine is blocked until a person confirms or resets the remembered default branch."
                ));
            }
        }
        Ok(wire::CrewClassesView {
            thread: target.thread,
            commit: file.commit.clone(),
            blob: file.blob.clone(),
            worktree: target.worktree,
            linked_worktree: is_linked_worktree(root).await,
            built_in: BUILT_IN.to_owned(),
            rules: file
                .rules
                .iter()
                .map(|rule| wire::CrewClassRule {
                    name: rule.name.clone(),
                    paths: rule.paths.clone(),
                    engines: rule.engines.iter().map(|id| engine(id, &views)).collect(),
                    reason: rule.reason.clone(),
                })
                .collect(),
            problems: file.problems.clone(),
            notes,
            working_copy_differs: differs,
            working_copy_note: differs.then(|| {
                "This checkout's copy of the file differs from the committed one. An edit is not in force until it is committed."
                    .to_owned()
            }),
        })
    }

    /// `GET /api/crew/classes/test`: up to 10 paths against the rules at the commit, read as `crew_classes_view` reads them.
    pub async fn crew_class_test(
        &self,
        thread_id: Option<&str>,
        project_id: Option<&str>,
        paths: &[String],
    ) -> Result<wire::CrewClassTest> {
        let target = self.class_root(thread_id, project_id)?;
        if paths.is_empty() || paths.len() > TEST_PATHS_MAX {
            return Err(CoreError::Invalid(format!(
                "give 1 to {TEST_PATHS_MAX} paths"
            )));
        }
        let root = target.root.as_path();
        let base = base_commit(root).await;
        let file = read_class_file(root, base.as_deref()).await;
        let views = self.class_machine(&target.project_id).await;
        let shown = pin::show(&self.store, &target.project_id, root).await?;
        let mut results = Vec::new();
        for path in paths {
            let problem = if path.chars().count() > PATH_MAX {
                Some(format!("is longer than {PATH_MAX} characters"))
            } else {
                path_problem(path).map(str::to_owned)
            };
            if let Some(why) = problem {
                results.push(wire::CrewClassTestPath {
                    path: path.chars().take(PATH_MAX).collect(),
                    valid: false,
                    problem: Some(format!("This path {why}.")),
                    classes: Vec::new(),
                    allowed_engines: None,
                    route_card: "Not a repository path, so nothing was checked.".to_owned(),
                });
                continue;
            }
            let mut classes = classify_paths(
                root,
                base.as_deref(),
                file.clone(),
                std::slice::from_ref(path),
            )
            .await;
            match &shown {
                Shown::None => {}
                Shown::Side { pin, file: there } => {
                    let side = classify_paths(
                        root,
                        base.as_deref(),
                        there.clone(),
                        std::slice::from_ref(path),
                    )
                    .await;
                    classes = classes.with_pinned(pin.name.clone(), pin.commit.clone(), side);
                }
                Shown::Blocked {
                    name,
                    commit,
                    reason,
                } => {
                    classes =
                        classes.with_pinned_blocked(name.clone(), commit.clone(), reason.clone());
                }
            }
            results.push(wire::CrewClassTestPath {
                path: path.clone(),
                valid: true,
                problem: None,
                classes: classes
                    .matched()
                    .into_iter()
                    .map(|hit| wire::CrewClassMatch {
                        pattern: hit.shown_pattern(),
                        name: hit.name,
                    })
                    .collect(),
                allowed_engines: classes
                    .allowed()
                    .map(|ids| ids.iter().map(|id| engine(id, &views)).collect()),
                route_card: route_card(&classes, &views),
            });
        }
        Ok(wire::CrewClassTest {
            thread: target.thread,
            commit: file.commit.clone(),
            blob: file.blob.clone(),
            problems: file.problems.clone(),
            paths: results,
        })
    }

    /// `GET /api/crew/route/{task}`: the decision or refusal of a task's routing, and its ledger rows.
    pub fn crew_route_view(&self, task_id: &str) -> Result<wire::CrewRouteView> {
        self.crew_preview_only()?;
        valid_id(task_id)?;
        let task = self
            .store
            .crew_task(task_id)?
            .ok_or_else(|| CoreError::NotFound("task".into()))?;
        let decision = self.store.crew_route_decisions(task_id)?.pop();
        let rows: Vec<wire::CrewRouteClassRow> = self
            .store
            .crew_autopilot_events(task_id)?
            .into_iter()
            .filter(|event| event.kind == ROUTE_CLASS)
            .map(|event| {
                let stored: Stored = serde_json::from_value(event.body).unwrap_or_default();
                wire::CrewRouteClassRow {
                    id: event.id.to_string(),
                    at: event.at,
                    commit: stored.commit,
                    blob: stored.blob,
                    problem: stored.problem,
                    unknown: stored.unknown,
                    classes: stored.classes,
                    blocked: stored.blocked,
                    chosen: stored.chosen,
                    rejected: stored.rejected,
                    message: stored.message,
                    requested: stored.requested,
                    withheld: stored.withheld,
                }
            })
            .collect();
        let refusal = match &decision {
            Some(_) => None,
            None => rows
                .iter()
                .rev()
                .find(|row| row.chosen.is_none() && row.message.is_some())
                .map(|row| wire::CrewRouteRefusal {
                    message: row.message.clone().unwrap_or_default(),
                    requested: row.requested.clone(),
                    rejected: row.rejected.clone(),
                }),
        };
        Ok(wire::CrewRouteView {
            task: task.id,
            state: task.state,
            decision,
            refusal,
            rows,
        })
    }
}

/// Whether the checkout's copy of the file is not the committed one. Anything unreadable counts as different.
async fn working_copy_differs(root: &Path, file: &ClassFile) -> bool {
    let path = root.join(RULES_FILE);
    let meta = match std::fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return file.blob.is_some();
        }
        Err(_) => return true,
    };
    if !meta.is_file() || meta.len() > super::FILE_MAX {
        return true;
    }
    match git(root, &["hash-object", "--no-filters", "--", RULES_FILE]).await {
        Ok(out) => file.blob.as_deref() != Some(text(&out).as_str()),
        Err(_) => true,
    }
}
