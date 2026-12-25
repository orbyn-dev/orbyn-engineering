//! Pin lifecycle: resolve the allowed skills for an attempt, keep its generation in the
//! library store while the pin lives, and release it when the attempt ends or is pruned.

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsStr;
use std::sync::Arc;

use orbyn_contracts::SkillSelectionBasis;

use crate::error::{CoreError, Result};
use crate::tools::skills_index::SkillOrigin;
use crate::tools::skills_pin::{PinnedSkill, RunSkills};

use super::readiness;
use super::{DEFAULT_PROFILE, SkillService};

impl SkillService {
    /// Resolve and pin the allowed skills for one attempt before dispatch. A running
    /// attempt keeps this snapshot; a new attempt resolves the latest inventory. When
    /// `require_all` is true (an explicit profile selection), every selected name must
    /// resolve or the attempt stops before it starts.
    pub fn pin_run(&self, run_id: &str, allowed: &[String], require_all: bool) -> Result<()> {
        self.ensure_pin(run_id, allowed, require_all).map(|_| ())
    }

    #[cfg(test)]
    pub(crate) fn pin_with_path(&self, id: &str, a: &[String], p: Option<&OsStr>) -> Result<()> {
        self.ensure_pin_with_path(id, a, false, Some(p)).map(|_| ())
    }

    /// The attempt's pinned inventory, when one was resolved at assignment.
    pub fn pinned(&self, run_id: &str) -> Option<Arc<RunSkills>> {
        self.pins.get(run_id)
    }

    /// Drop the pinned inventory of an attempt that has ended.
    pub fn forget_run(&self, run_id: &str) {
        if let Some(pin) = self.pins.forget(run_id) {
            self.revisions.unpin_generation(pin.library_generation());
            self.forget_selection(run_id);
        }
    }

    pub(super) fn ensure_pin(&self, id: &str, a: &[String], req: bool) -> Result<Arc<RunSkills>> {
        self.ensure_pin_with_path(id, a, req, None)
    }

    fn ensure_pin_with_path(
        &self,
        run_id: &str,
        allowed: &[String],
        require_all: bool,
        path_override: Option<Option<&OsStr>>,
    ) -> Result<Arc<RunSkills>> {
        // A retried start of the same run keeps the assignment's original pin.
        if let Some(pin) = self.pins.get(run_id) {
            return Ok(pin);
        }
        // Hold readers and pin the current generation atomically before reading the
        // inventory, so a rebuild cannot swap content between the read and the pin.
        let _files = self.revisions.read_files();
        let generation = self.revisions.pin_current_generation();
        let library_root = self
            .library_root_for_generation(generation)
            .inspect_err(|_| self.revisions.unpin_generation(generation))?;
        let index = self
            .index
            .snapshot(library_root.as_deref(), &self.local)
            .inspect_err(|_| self.revisions.unpin_generation(generation))?;
        let closure = self
            .closure_cache
            .get(library_root.as_deref(), &index.inventory_digest());
        let env_path =
            path_override.map_or_else(|| std::env::var_os("PATH"), |p| p.map(OsStr::to_os_string));
        let mut skills = BTreeMap::new();
        let mut bases = BTreeMap::new();
        let mut missing = Vec::new();
        // A chosen profile is explicit even when the caller did not require all names;
        // otherwise the index origin decides between default allowance and device.
        let explicit_profile = self
            .store
            .run(run_id)
            .ok()
            .and_then(|run| self.store.thread(&run.thread_id).ok())
            .and_then(|thread| thread.skill_profile)
            .is_some_and(|profile| profile != DEFAULT_PROFILE);
        for name in allowed {
            match index.find(name) {
                Some(entry) => {
                    let basis = if explicit_profile {
                        SkillSelectionBasis::ExplicitProfile
                    } else if entry.origin == SkillOrigin::Device {
                        SkillSelectionBasis::DeviceApproved
                    } else {
                        SkillSelectionBasis::DefaultAllowed
                    };
                    let mut pinned = PinnedSkill::from_indexed(entry);
                    pinned.readiness = readiness::skill_readiness(
                        entry,
                        library_root.as_deref(),
                        self.local.root(),
                        &closure,
                        env_path.as_deref(),
                    );
                    bases.insert(name.clone(), basis);
                    skills.insert(name.clone(), pinned);
                }
                None => missing.push(name.clone()),
            }
        }
        if require_all && !missing.is_empty() {
            self.revisions.unpin_generation(generation);
            return Err(CoreError::Invalid(format!(
                "Selected skill{} unavailable: {}. Update the skill profile or the library before sending.",
                if missing.len() == 1 { " is" } else { "s are" },
                missing.join(", ")
            )));
        }
        let pin = Arc::new(
            RunSkills::new(
                run_id,
                allowed,
                skills,
                index.inventory_digest(),
                index.complete,
            )
            .with_library_generation(generation)
            .with_selection_bases(bases),
        );
        self.pins.insert(pin.clone());
        // A closed run's pin is no longer useful; keep active attempts only (and this
        // new one, which may be a warm-process placeholder not yet in the store).
        // Skip pruning on store read errors so a transient failure cannot evict other active runs' pins.
        match self.store.active_runs() {
            Ok(runs) => {
                let active: HashSet<String> = runs.into_iter().map(|run| run.id).collect();
                let removed = self
                    .pins
                    .retain(|pin_run| pin_run == run_id || active.contains(pin_run));
                for old in removed {
                    self.revisions.unpin_generation(old.library_generation());
                    self.forget_selection(old.run_id());
                }
            }
            Err(error) => {
                tracing::warn!(%error, "could not read active runs while pruning skill pins");
            }
        }
        Ok(pin)
    }
}

#[cfg(test)]
mod tests {
    use orbyn_contracts::WorkspaceSetup;

    use super::*;
    use crate::project::workspace::Workspace;
    use crate::store::Store;
    use crate::testing::{TempDir, library};

    async fn service_fixture() -> (TempDir, SkillService) {
        let dir = TempDir::new();
        let root = library(&dir.path().join("library"));
        let data = dir.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        let store = Arc::new(Store::open(&data.join("db"), "e").unwrap());
        let workspace =
            Arc::new(Workspace::new(store.clone(), data.clone(), "u".into(), None).unwrap());
        workspace
            .setup(WorkspaceSetup {
                url: None,
                adopt_path: Some(root.to_string_lossy().into_owned()),
            })
            .await
            .unwrap();
        (dir, SkillService::new(store, workspace, data))
    }

    #[tokio::test]
    async fn pin_pruning_preserves_other_active_pins_when_store_read_fails() {
        let (dir, service) = service_fixture().await;
        service.pin_run("run-active-1", &[], false).unwrap();
        assert!(service.pinned("run-active-1").is_some());

        // Force store.active_runs() to return Err by dropping the runs table in SQLite.
        let conn = rusqlite::Connection::open(dir.path().join("data/db")).unwrap();
        conn.execute("DROP TABLE runs", []).unwrap();
        drop(conn);

        service.pin_run("run-active-2", &[], false).unwrap();
        assert!(
            service.pinned("run-active-1").is_some(),
            "a transient store error while reading active_runs must not evict existing active pins"
        );
        assert!(service.pinned("run-active-2").is_some());
    }

    #[tokio::test]
    async fn load_rejects_empty_file_argument_as_not_found() {
        let (_dir, service) = service_fixture().await;
        let allowed = vec!["how".to_owned()];
        assert!(matches!(
            service.load("how", Some(""), &allowed),
            Err(CoreError::NotFound(what)) if what == "skill file"
        ));
        let skill_text = "---\nname: local-one\ndescription: \"Desc\"\n---\nbody\n";
        service
            .write_local_skill(crate::tools::local_skills::LocalSkillWrite::create(
                skill_text,
            ))
            .unwrap();
        assert!(matches!(
            service.local.read("local-one", Some("")),
            Err(CoreError::NotFound(what)) if what == "skill file"
        ));
    }
}
