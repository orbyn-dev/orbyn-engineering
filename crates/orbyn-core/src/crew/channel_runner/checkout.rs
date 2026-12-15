//! Bind Team verification to a server-selected Git checkout and the baseline
//! observed before the builder ran. A brief may name a batch, never a path.

use std::path::{Path, PathBuf};

use orbyn_contracts::{Brief, BriefEffect, BriefInput, BriefKind, CrewCommit, Thread};

use super::Core;
use super::verification::current_checkout;
use crate::crew::verify;
use crate::source_control::git::{git_hardened_capped, worktree_records_hardened};
use crate::util::canonicalize;

const STALE: &str = "The Team batch or checkout changed. Finish the builders on clean, committed work and request verification again.";
const INTEGRATE: &str = "Unverified. Integrate all successful builder heads in one recorded builder checkout before requesting checks. For separate repositories, use separate Team batches.";

#[derive(Clone, Debug)]
pub(in crate::crew) struct BuilderStart {
    root: PathBuf,
    primary: PathBuf,
    base: CrewCommit,
}

#[derive(Debug, PartialEq)]
pub(in crate::crew) struct TeamReviewCheckout {
    pub(in crate::crew) cwd: String,
    pub(in crate::crew) base: String,
    pub(in crate::crew) commit: CrewCommit,
}

impl BuilderStart {
    pub(in crate::crew) fn same_checkout(&self, other: &Self) -> bool {
        self.root == other.root && self.primary == other.primary
    }

    pub(super) async fn capture(path: &str) -> Option<Self> {
        let root = canonicalize(Path::new(path)).ok()?;
        let records = worktree_records_hardened(&root).await.ok()?;
        let primary = canonicalize(&records.first()?.path).ok()?;
        let base = verify::head(&root).await?;
        records
            .iter()
            .any(|wt| {
                !wt.bare
                    && !wt.prunable
                    && canonicalize(&wt.path).ok().as_ref() == Some(&root)
                    && wt.revision == base.as_str()
            })
            .then_some(Self {
                root,
                primary,
                base,
            })
    }
}

async fn ancestor(root: &Path, old: &CrewCommit, new: &CrewCommit) -> bool {
    old == new
        || git_hardened_capped(
            root,
            &["merge-base", "--is-ancestor", old.as_str(), new.as_str()],
            128,
        )
        .await
        .is_ok()
}

impl Core {
    pub(in crate::crew) async fn team_review_checkout(
        &self,
        lead: &Thread,
        brief: &Brief,
    ) -> Result<Option<TeamReviewCheckout>, &'static str> {
        let mut markers = brief.inputs.iter().filter_map(|input| match input {
            BriefInput::Text { text } => text.as_str().strip_prefix("team-review:"),
            _ => None,
        });
        let Some(id) = markers.next() else {
            return Ok(None);
        };
        if markers.next().is_some()
            || brief.kind != BriefKind::Test
            || brief.crew_id.as_str() != lead.id
            || brief.write_paths().next().is_some()
            || !brief.allowed_effects.contains(&BriefEffect::RunChecks)
            || brief
                .allowed_effects
                .iter()
                .any(|effect| !matches!(effect, BriefEffect::ReadRepo | BriefEffect::RunChecks))
            || self.ready_team_profile_for_thread(lead).is_none()
        {
            return Err(
                "Team verification requires a current Team batch and a read-only Test brief limited to read_repo and run_checks.",
            );
        }
        let starts = self
            .crew
            .channels
            .review_starts(&lead.id, id)
            .ok_or(STALE)?;
        let primary = &starts.first().ok_or(STALE)?.1.primary;
        let project = self.store.project(&lead.project_id).map_err(|_| STALE)?;
        let project_root = canonicalize(Path::new(&project.path)).map_err(|_| STALE)?;
        if !project.trusted {
            return Err(STALE);
        }
        // Allow the project's primary repository and its trusted nested Git targets.
        if !primary.starts_with(&project_root)
            && worktree_records_hardened(&project_root)
                .await
                .ok()
                .and_then(|records| canonicalize(&records.first()?.path).ok())
                .as_ref()
                != Some(primary)
        {
            return Err(STALE);
        }
        let projects = self.store.list_projects().map_err(|_| STALE)?;
        let mut heads = Vec::new();
        let mut bases = Vec::new();
        for (child, start, finished) in &starts {
            if &start.primary != primary {
                return Err(INTEGRATE);
            }
            let thread = self.store.thread(child).map_err(|_| STALE)?;
            if thread.project_id != lead.project_id
                || thread.active_run.is_some()
                || thread
                    .lifecycle
                    .as_ref()
                    .and_then(|l| l.parent_thread_id.as_deref())
                    != Some(lead.id.as_str())
                || projects.iter().any(|p| {
                    !p.trusted
                        && canonicalize(Path::new(&p.path))
                            .is_ok_and(|path| path == start.root || path == start.primary)
                })
            {
                return Err(STALE);
            }
            let current = BuilderStart::capture(&thread.cwd).await.ok_or(STALE)?;
            if !current.same_checkout(start)
                || !finished.same_checkout(start)
                || !ancestor(primary, &start.base, &finished.base).await
                || !current_checkout(&current.root, &current.base).await
                || !ancestor(&current.root, &start.base, &current.base).await
            {
                return Err(STALE);
            }
            heads.push((thread.cwd, current.base));
            bases.push(start.base.as_str());
        }
        // A merge must already exist. Do not combine branches or check out code
        // as a side effect of verification.
        let mut selected = &heads[0];
        for item in &heads[1..] {
            if ancestor(primary, &selected.1, &item.1).await {
                selected = item;
            }
        }
        for (_, head) in &heads {
            if !ancestor(primary, head, &selected.1).await {
                return Err(INTEGRATE);
            }
        }
        // A reset can erase a reported commit from every live checkout.
        for (_, _, finished) in &starts {
            if !ancestor(primary, &finished.base, &selected.1).await {
                return Err(INTEGRATE);
            }
        }
        let base = if bases.len() == 1 {
            bases[0].to_owned()
        } else {
            let mut args = vec!["merge-base", "--octopus"];
            args.extend(bases);
            let result = git_hardened_capped(primary, &args, 128)
                .await
                .map_err(|_| INTEGRATE)?;
            String::from_utf8(result)
                .map_err(|_| STALE)?
                .trim()
                .to_owned()
        };
        let base = CrewCommit::new(base).map_err(|_| STALE)?;
        let trees = git_hardened_capped(
            primary,
            &[
                "rev-parse",
                &format!("{base}^{{tree}}"),
                &format!("{}^{{tree}}", selected.1),
            ],
            256,
        )
        .await
        .map_err(|_| STALE)?;
        let trees = std::str::from_utf8(&trees)
            .map_err(|_| STALE)?
            .lines()
            .collect::<Vec<_>>();
        if trees.len() != 2 || trees[0] == trees[1] {
            return Err(
                "Unverified. Commit the builder changes before running checks. There is no candidate diff against the pre-builder baseline.",
            );
        }
        if self.crew.channels.review_starts(&lead.id, id).is_none() {
            return Err(STALE);
        }
        Ok(Some(TeamReviewCheckout {
            cwd: selected.0.clone(),
            base: base.to_string(),
            commit: selected.1.clone(),
        }))
    }
}
