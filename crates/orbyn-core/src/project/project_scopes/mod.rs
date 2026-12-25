//! Local settings targets derived from registered physical projects. Git is read
//! without transport or helpers. Remote URLs never leave this module or enter storage.

mod catalog;
pub(crate) mod git_facts;
mod git_probe;
mod remote;

use std::collections::BTreeSet;
use std::path::Path;
use std::time::{Duration, Instant};

use futures_util::{StreamExt, stream};
use orbyn_contracts::{
    Project, ProjectGroupingMode, ProjectScopeCatalog, ProjectScopeCheckout, ProjectScopesQuery,
};

use crate::app::Core;
use crate::error::{CoreError, Result};
pub(crate) use crate::util::primitives::MAX_PROJECT_METADATA_BYTES;

pub use catalog::resolve_project_settings_scope;
use catalog::{CATALOG_BUDGET, catalog_read_key, checkout, observe_catalog, trim_project_title};
pub(crate) use catalog::{fence_members, selected_members, visible_members};
#[cfg(test)]
use git_probe::{discovery_window, git_spawns};

const MAX_PROJECTS: usize = 512;
pub(super) const MAX_PATH_BYTES: usize = 8 * 1024;

impl Core {
    pub async fn change_project_image(
        &self,
        request: &orbyn_contracts::ChangeProjectImage,
    ) -> Result<Vec<Project>> {
        crate::project::project_image_picker::validate_hint(&request.path)?;
        self.apply_project_image(
            &request.scope,
            &request.membership_version,
            &request.expected_revisions,
            &request.path,
        )
        .await
    }

    /// Copies an image chosen outside the project into the data directory, then
    /// applies that copy exactly as a project image is applied, with the same fences.
    /// `source` comes from the desktop app's file dialog, never from a caller.
    pub async fn import_project_image(
        &self,
        request: &orbyn_contracts::ChooseProjectImage,
        source: &std::path::Path,
    ) -> Result<Vec<Project>> {
        let hint = crate::project::project_image_import::import(&self.config.data_dir, source)?;
        self.apply_project_image(
            &request.scope,
            &request.membership_version,
            &request.expected_revisions,
            &hint,
        )
        .await
    }

    async fn apply_project_image(
        &self,
        scope: &orbyn_contracts::ProjectScopesQuery,
        membership_version: &str,
        expected_revisions: &std::collections::BTreeMap<String, String>,
        hint: &str,
    ) -> Result<Vec<Project>> {
        if expected_revisions.is_empty() || expected_revisions.len() > MAX_PROJECTS {
            return Err(CoreError::Invalid(
                "Choose the selected projects once.".into(),
            ));
        }
        for revision in expected_revisions.values() {
            crate::project::project_icon_override::revision(revision)?;
        }
        let catalog = self.project_scope_catalog(scope).await?;
        if membership_version != catalog.version {
            return Err(CoreError::SettingsConflict);
        }
        let ids = selected_members(&catalog)?;
        if ids.is_empty() {
            return Err(CoreError::SettingsScopeUnavailable);
        }
        if ids.iter().collect::<BTreeSet<_>>() != expected_revisions.keys().collect::<BTreeSet<_>>()
        {
            return Err(CoreError::SettingsConflict);
        }
        let root = self.workspace.root()?;
        let remember = crate::project::project_image_import::imported_name(hint).is_none();
        self.store
            .change_selected_project_image(&root, expected_revisions, hint, remember, |p| {
                fence_members(p, &catalog, &root)
            })
    }
    pub async fn change_project_icon(
        &self,
        request: &orbyn_contracts::ChangeProjectIcon,
    ) -> Result<Vec<Project>> {
        if request.expected_revisions.is_empty() || request.expected_revisions.len() > MAX_PROJECTS
        {
            return Err(CoreError::Invalid(
                "Choose the selected projects once.".into(),
            ));
        }
        for revision in request.expected_revisions.values() {
            crate::project::project_icon_override::revision(revision)?;
        }
        let icon = request
            .icon
            .as_ref()
            .map(crate::project::project_icon_override::validate)
            .transpose()?;
        let catalog = self.project_scope_catalog(&request.scope).await?;
        if request.membership_version != catalog.version {
            return Err(CoreError::SettingsConflict);
        }
        let ids = selected_members(&catalog)?;
        if ids.is_empty() {
            return Err(CoreError::SettingsScopeUnavailable);
        }
        if ids.iter().collect::<BTreeSet<_>>()
            != request.expected_revisions.keys().collect::<BTreeSet<_>>()
        {
            return Err(CoreError::SettingsConflict);
        }
        let root = self.workspace.root()?;
        self.store
            .change_selected_project_icon(&root, &request.expected_revisions, &icon, |p| {
                fence_members(p, &catalog, &root)
            })
    }
    /// Rename only an explicitly selected, still-current set of physical projects.
    pub async fn rename_selected_projects(
        &self,
        request: &orbyn_contracts::RenameSelectedProjects,
    ) -> Result<Vec<Project>> {
        let name = trim_project_title(&request.name);
        if name.is_empty() {
            return Err(CoreError::Invalid("Enter a project name.".into()));
        }
        if request.expected_names.is_empty() || request.expected_names.len() > MAX_PROJECTS {
            return Err(CoreError::Invalid(
                "Choose the selected projects once.".into(),
            ));
        }
        // Bound aggregate fan-out/response work, not the title's character count.
        if name.len().saturating_mul(request.expected_names.len()) > MAX_PROJECT_METADATA_BYTES {
            return Err(CoreError::Invalid(
                "This settings scope is too large.".into(),
            ));
        }
        let catalog = self.project_scope_catalog(&request.scope).await?;
        if request.membership_version != catalog.version {
            return Err(CoreError::SettingsConflict);
        }
        let ids = selected_members(&catalog)?;
        if ids.is_empty() {
            return Err(CoreError::SettingsScopeUnavailable);
        }
        if ids.iter().collect::<BTreeSet<_>>()
            != request.expected_names.keys().collect::<BTreeSet<_>>()
        {
            return Err(CoreError::SettingsConflict);
        }
        let root = self.workspace.root()?;
        self.store
            .rename_selected_projects(&root, &request.expected_names, name, |p| {
                fence_members(p, &catalog, &root)
            })
    }

    /// Read-only full-app catalog. Client grouping recipes do not edit project
    /// registration, preferences, remotes or any project file.
    ///
    /// One observation spawns Git for every registered project, and a settings screen
    /// asks several preference questions at once, so identical reads made together
    /// share one observation. Direct reads and mutation fences force a fresh observation.
    pub async fn project_scope_catalog(
        &self,
        query: &ProjectScopesQuery,
    ) -> Result<ProjectScopeCatalog> {
        self.read_project_scope(query, true).await
    }

    /// Settings screens can briefly reuse a catalog until the next store write.
    pub(crate) async fn read_project_scope(
        &self,
        query: &ProjectScopesQuery,
        refresh: bool,
    ) -> Result<ProjectScopeCatalog> {
        let observation = catalog_read_key(query);
        let key = format!("{}:{observation}", self.store.write_revision());
        let (store, workspace, query) = (self.store.clone(), self.workspace.clone(), query.clone());
        let scope_git = self.scope_git.clone();
        self.project_scope_reads
            .get(&key, "project-scopes", refresh, move || async move {
                #[cfg(test)]
                observation_hooks::observe(&observation).await;
                observe_catalog(store, workspace, scope_git, query).await
            })
            .await
    }

    /// The registered projects and the checkout record the settings scope catalog
    /// serves for each, read once per project with the same bounds. The source-control
    /// repository lookup matches these records; no remote URL leaves them.
    pub(crate) async fn repository_checkouts(
        &self,
    ) -> Result<Vec<(Project, ProjectScopeCheckout)>> {
        let library_root = self.workspace.root()?;
        let projects: Vec<_> = self
            .store
            .list_projects()?
            .into_iter()
            .filter(|project| Path::new(&project.path) != library_root)
            .collect();
        if projects.len() > MAX_PROJECTS {
            return Err(CoreError::Invalid("Too many local project scopes.".into()));
        }
        let reader = tokio::time::timeout(CATALOG_BUDGET, self.workspace.library_reader())
            .await
            .ok();
        let deadline = Instant::now()
            + if reader.is_some() {
                CATALOG_BUDGET
            } else {
                Duration::ZERO
            };
        let scope_git = &self.scope_git;
        let records = stream::iter(projects)
            .map(|project| async move {
                let checkout = checkout(
                    scope_git,
                    project.clone(),
                    ProjectGroupingMode::Repository,
                    deadline,
                )
                .await;
                (project, checkout)
            })
            .buffer_unordered(4)
            .collect::<Vec<_>>()
            .await;
        Ok(records)
    }
}

/// Test seam: the shared-observation test holds one observation of a read key open and
/// counts the observations made for that key. Production builds do not include it.
#[cfg(test)]
pub(crate) mod observation_hooks {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, OnceLock};

    use tokio::sync::Notify;

    pub(crate) struct Observation {
        count: AtomicUsize,
        started: Notify,
        release: Notify,
        released: AtomicBool,
    }

    impl Observation {
        pub(crate) fn count(&self) -> usize {
            self.count.load(Ordering::SeqCst)
        }

        /// Resolves when the first observation of this key has started.
        pub(crate) async fn started(&self) {
            self.started.notified().await;
        }

        /// Lets the held observation finish. Later observations pass straight through.
        pub(crate) fn release(&self) {
            self.released.store(true, Ordering::SeqCst);
            self.release.notify_one();
        }
    }

    fn held() -> &'static Mutex<HashMap<String, Arc<Observation>>> {
        static HELD: OnceLock<Mutex<HashMap<String, Arc<Observation>>>> = OnceLock::new();
        HELD.get_or_init(|| Mutex::new(HashMap::new()))
    }

    /// Hands the test the gate it holds for `key`.
    pub(crate) fn hold(key: &str) -> Arc<Observation> {
        let observation = Arc::new(Observation {
            count: AtomicUsize::new(0),
            started: Notify::new(),
            release: Notify::new(),
            released: AtomicBool::new(false),
        });
        held()
            .lock()
            .unwrap()
            .insert(key.to_owned(), observation.clone());
        observation
    }

    /// Counts an observation of `key` and waits at the gate the test holds.
    pub(crate) async fn observe(key: &str) {
        let observation = held().lock().unwrap().get(key).cloned();
        let Some(observation) = observation else {
            return;
        };
        observation.count.fetch_add(1, Ordering::SeqCst);
        observation.started.notify_one();
        if !observation.released.load(Ordering::SeqCst) {
            observation.release.notified().await;
        }
    }
}

#[cfg(test)]
mod tests;
