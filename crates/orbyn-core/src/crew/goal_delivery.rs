//! Only a live, person-scoped goal can request publication. PR-only delivery has no
//! merge intent. A merge uses a passed Autopilot task and the normal forge lane.

mod publish;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use orbyn_contracts::{ActionKind, CrewGoal, Thread};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::governance::approvals::ActionAsk;
use crate::source_control::forge::crew::{CrewPullReceipt, CrewRepository, goals, is_commit};
use crate::source_control::forge::{Forge, forge_of};
use crate::source_control::git::{git, text};
use crate::tools::mcp::McpBinding;

pub(in crate::crew) enum DeliveryOutcome {
    Confirmed(String),
    Pending(String),
    Held(String),
}

/// Constructed only by the live delivery tool. Never serialized or reused across turns.
pub(super) struct GoalGrant<'a> {
    pub(super) id: &'a str,
    pub(super) head: &'a str,
    pending_ci: AtomicBool,
    authority: Authority<'a>,
}

enum Authority<'a> {
    Live {
        core: &'a Core,
        thread: &'a Thread,
        binding: &'a McpBinding,
        goal: &'a CrewGoal,
        task: Option<&'a str>,
    },
    #[cfg(test)]
    Fixture(&'a (dyn Fn() -> Result<()> + Sync)),
}

impl<'a> GoalGrant<'a> {
    #[cfg(test)]
    pub(super) fn fixture(
        id: &'a str,
        head: &'a str,
        guard: &'a (dyn Fn() -> Result<()> + Sync),
    ) -> Self {
        Self {
            id,
            head,
            pending_ci: AtomicBool::new(false),
            authority: Authority::Fixture(guard),
        }
    }

    pub(super) fn source(&self, task: &str) -> String {
        format!("crew/goals/{}/{}", self.id, task.replace(':', "-"))
    }

    pub(super) fn note_pending_ci(&self) {
        self.pending_ci.store(true, Ordering::Relaxed);
    }

    pub(super) async fn check(&self) -> Result<()> {
        let (core, thread, binding, goal, task) = match &self.authority {
            Authority::Live {
                core,
                thread,
                binding,
                goal,
                task,
            } => (*core, *thread, *binding, *goal, *task),
            #[cfg(test)]
            Authority::Fixture(guard) => return guard(),
        };
        if core.clean_goal_delivery_head(thread).await? != self.head
            || goal.origin.as_deref()
                != Some(
                    core.goal_destination(thread, &goal.plan.delivery)
                        .await?
                        .pin()
                        .as_str(),
                )
        {
            return Err(invalid(
                "The checkout or delivery destination changed. Reverify before publication.",
            ));
        }
        core.publication_live(&binding.scope)?;
        let lead = core.store.thread(&thread.id)?;
        let current = core
            .store
            .crew_goal(&thread.id)?
            .ok_or_else(|| invalid("Missing goal."))?;
        core.validate_goal_checks(&lead, &current)?;
        core.require_delivery_proof(&current, self.head)?;
        if let Some(task) = task {
            core.require_goal_candidate(&lead, task, self.head)?;
            if current.plan.delivery != "merge"
                || core.store.crew_goal_candidate_task(&current.id)?.as_deref() != Some(task)
                || core
                    .store
                    .crew_goal_subject(task)?
                    .is_none_or(|(id, base, head)| {
                        id != current.id || base != current.baseline_head || head != self.head
                    })
            {
                return Err(invalid(
                    "Use a passed work task bound to this goal, baseline and reviewed revision.",
                ));
            }
        }
        if binding.scope.thread_id != thread.id
            || binding.scope.project_id != lead.project_id
            || lead
                .active_run
                .as_ref()
                .is_none_or(|run| run.id != binding.scope.run_id)
            || !core.goal_lead_allowed(&lead)
            || !core.store.project(&lead.project_id)?.trusted
            || current.id != goal.id
            || current.state != "active"
            || current.origin != goal.origin
            || current.plan.delivery != goal.plan.delivery
            || !current
                .plan
                .steps
                .iter()
                .filter(|step| step.kind == "delivery")
                .any(|step| {
                    current.attempts.iter().any(|a| {
                        a.step_id == step.id && a.state == "running" && a.superseded_at.is_none()
                    })
                })
        {
            return Err(invalid(
                "Delivery authority changed. Check the live goal, run and permissions.",
            ));
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    head: String,
    pull: Option<u64>,
    task_id: Option<String>,
}

struct Delivery {
    head: String,
    pull: u64,
}

pub(super) struct Destination {
    pub(super) repo: CrewRepository,
    pub(super) root: PathBuf,
    pub(super) target: String,
}

impl Destination {
    fn pin(&self) -> String {
        format!("{}#{}", self.repo.selector(), self.target)
    }

    fn verify(
        &self,
        request: &Delivery,
        outcome: &str,
        receipt: &CrewPullReceipt,
    ) -> Result<String> {
        if (matches!(self.repo.forge, Forge::Azure | Forge::Forgejo) && outcome != "pr")
            || receipt.host != self.repo.host
            || receipt.repository != self.repo.repository
            || receipt.number != request.pull
            || receipt.target != self.target
            || receipt.head != request.head
            || receipt.source == receipt.target
        {
            return Err(invalid(
                "The pull request does not match the reviewed change and destination.",
            ));
        }
        let proof = format!(
            "{} #{} at {}",
            self.repo.selector(),
            request.pull,
            request.head
        );
        match (
            outcome,
            receipt.state.as_str(),
            receipt.merge_commit.as_deref(),
        ) {
            ("pr", "open", None) => Ok(format!("Opened {proof}")),
            ("merge", "merged", Some(commit)) if is_commit(commit) => {
                Ok(format!("Merged {proof} as {commit}"))
            }
            _ => Err(invalid(
                "The forge has not confirmed the requested delivery state.",
            )),
        }
    }
}

fn invalid(message: &str) -> CoreError {
    CoreError::Invalid(message.into())
}

async fn origin(core: &Core, root: &Path, delivery: &str) -> Result<CrewRepository> {
    let remote = text(&git(root, &["remote", "get-url", "origin"]).await?);
    let forge = forge_of(root).await?;
    core.ensure_host_enabled(forge)?;
    if matches!(forge, Forge::Azure | Forge::Forgejo) && delivery != "pr" {
        return Err(invalid(
            "Azure and Forgejo support PR-only Crew delivery. Automated merge is unavailable.",
        ));
    }
    goals::repository(forge, root, &remote).await
}

impl Core {
    async fn goal_destination(&self, thread: &Thread, delivery: &str) -> Result<Destination> {
        self.crew_preview_only()?;
        let project = self.store.project(&thread.project_id)?;
        if !project.trusted || !project.is_git {
            return Err(invalid("Delivery requires a trusted Git project."));
        }
        let root = PathBuf::from(project.path);
        let repo = origin(self, &root, delivery).await?;
        if origin(self, Path::new(&thread.cwd), delivery).await? != repo {
            return Err(invalid("The thread and project must use the same origin."));
        }
        let target = super::classes::pinned_ref(&root)
            .await
            .filter(|r| r.remote)
            .and_then(|r| r.name.strip_prefix("origin/").map(str::to_owned))
            .ok_or_else(|| {
                invalid("Fetch the project's default branch before starting delivery.")
            })?;
        Ok(Destination { repo, root, target })
    }

    pub(super) async fn pin_crew_goal_origin(
        &self,
        thread: &Thread,
        delivery: &str,
    ) -> Result<String> {
        Ok(self.goal_destination(thread, delivery).await?.pin())
    }

    pub(super) async fn crew_goal_delivery(
        self: &Arc<Self>,
        thread: &Thread,
        goal: &CrewGoal,
        delivery: &Value,
        binding: &McpBinding,
    ) -> Result<DeliveryOutcome> {
        let request: Request = serde_json::from_value(delivery.clone()).map_err(|_| {
            invalid("Supply the reviewed commit and the appropriate delivery details.")
        })?;
        if !is_commit(&request.head) || goal.state != "active" {
            return Err(invalid(
                "Delivery needs an active goal and a full commit ID.",
            ));
        }
        let dest = self.goal_destination(thread, &goal.plan.delivery).await?;
        if goal.origin.as_deref() != Some(dest.pin().as_str()) {
            return Err(invalid(
                "The project's delivery destination changed. Start a new goal.",
            ));
        }
        let grant = GoalGrant {
            id: &goal.id,
            head: &request.head,
            pending_ci: AtomicBool::new(false),
            authority: Authority::Live {
                core: self,
                thread,
                binding,
                goal,
                task: request.task_id.as_deref(),
            },
        };
        grant.check().await?;
        let task = match (
            goal.plan.delivery.as_str(),
            request.pull,
            request.task_id.as_deref(),
        ) {
            ("pr", Some(pull), None) if pull > 0 => {
                let receipt = goals::receipt(&dest.repo, &dest.root, pull).await?;
                grant.check().await?;
                return dest
                    .verify(
                        &Delivery {
                            head: request.head.clone(),
                            pull,
                        },
                        "pr",
                        &receipt,
                    )
                    .map(DeliveryOutcome::Confirmed);
            }
            ("pr", None, None) if dest.repo.forge == Forge::Forgejo => {
                return Err(invalid(
                    "Forgejo requires an existing PR number and the reviewed head. Crew cannot create a verified draft on this host.",
                ));
            }
            ("pr", None, None) => None,
            ("merge", None, Some(task)) => Some(task),
            _ => {
                return Err(invalid(
                    "Use head alone for a draft, head and pull for PR verification, or head and task_id for a merge.",
                ));
            }
        };
        let ask = ActionAsk {
            kind: ActionKind::Network,
            target: dest.repo.selector(),
            summary: format!(
                "{} {} at {} into {}",
                if task.is_some() {
                    "Publish and request a verified merge for"
                } else {
                    "Push and open a draft pull request for"
                },
                dest.repo.selector(),
                request.head,
                dest.target
            ),
            paths: vec![],
            detail: json!({"crew_goal":goal.id,"operation":goal.plan.delivery,"head":request.head,"task_id":task,"destination":dest.pin()}),
        };
        if !self.gate.request(&binding.scope, ask).await.is_allowed() {
            return Err(invalid("Publication was not authorized."));
        }
        if self
            .goal_destination(thread, &goal.plan.delivery)
            .await?
            .pin()
            != dest.pin()
        {
            return Err(invalid("The pinned destination changed during approval."));
        }
        grant.check().await?;
        if let Some(task) = task {
            let target = self.crew_merge_target(task, &dest.target).await?;
            if self.store.crew_forge_merge(task)?.is_some_and(|intent| {
                CrewRepository::from_remote(&intent.remote).ok().as_ref() != Some(&dest.repo)
                    || intent.candidate != request.head
            }) || target.repo != dest.root
                || target.branch != dest.target
            {
                return Err(invalid("The task has a different forge target."));
            }
            self.deliver_goal_merge(&target, &thread.id, task, &grant)
                .await
        } else {
            let _serial = self.crew.merges.lock().await;
            dest.publish_draft(&grant).await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn pr_only_origins_reject_merge_before_forge_lookup() {
        use crate::source_control::forge::{process::GT_AVAILABLE, with_crew_fixture};
        use crate::testing::{TempDir, run_git};

        let dir = TempDir::new();
        let mut config =
            crate::app::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        for remote in [
            "https://dev.azure.com/org/project/_git/repo",
            "https://codeberg.org/org/repo.git",
        ] {
            let repo = TempDir::new();
            run_git(repo.path(), &["init", "-q"]);
            run_git(repo.path(), &["remote", "add", "origin", remote]);
            let denied = GT_AVAILABLE
                .scope(
                    true,
                    with_crew_fixture(
                        Arc::new(|forge, _, args| panic!("unexpected {forge:?} call: {args:?}")),
                        origin(&core, repo.path(), "merge"),
                    ),
                )
                .await;
            assert!(
                matches!(&denied, Err(CoreError::Invalid(reason)) if reason.contains("PR-only Crew delivery")),
                "{remote}: {denied:?}"
            );
        }
    }

    #[test]
    fn proof_binds_repository_revision_base_and_requested_operation() {
        let dest = Destination {
            repo: CrewRepository::from_remote("https://github.com/example/invoices.git").unwrap(),
            root: PathBuf::new(),
            target: "main".into(),
        };
        let request = Delivery {
            pull: 12,
            head: "b".repeat(40),
        };
        let mut receipt = CrewPullReceipt {
            host: dest.repo.host.clone(),
            repository: dest.repo.repository.clone(),
            number: 12,
            source: "fix/csv".into(),
            target: "main".into(),
            head: request.head.clone(),
            base: "a".repeat(40),
            state: "open".into(),
            merge_commit: None,
            checks: vec![],
        };
        assert!(dest.verify(&request, "pr", &receipt).is_ok());
        assert!(dest.verify(&request, "merge", &receipt).is_err());
        receipt.state = "merged".into();
        assert!(dest.verify(&request, "merge", &receipt).is_err());
        receipt.merge_commit = Some("c".repeat(40));
        assert!(dest.verify(&request, "merge", &receipt).is_ok());
        assert!(dest.verify(&request, "pr", &receipt).is_err());
        for forge in [Forge::Azure, Forge::Forgejo] {
            let pr_only = Destination {
                repo: CrewRepository {
                    forge,
                    ..dest.repo.clone()
                },
                root: dest.root.clone(),
                target: dest.target.clone(),
            };
            assert!(pr_only.verify(&request, "merge", &receipt).is_err());
        }
        for changed in [
            CrewPullReceipt {
                repository: "other/repo".into(),
                ..receipt.clone()
            },
            CrewPullReceipt {
                number: 13,
                ..receipt.clone()
            },
            CrewPullReceipt {
                target: "dev".into(),
                ..receipt.clone()
            },
            CrewPullReceipt {
                head: "d".repeat(40),
                ..receipt.clone()
            },
            CrewPullReceipt {
                state: "closed".into(),
                ..receipt.clone()
            },
        ] {
            assert!(dest.verify(&request, "merge", &changed).is_err());
        }
    }
}
