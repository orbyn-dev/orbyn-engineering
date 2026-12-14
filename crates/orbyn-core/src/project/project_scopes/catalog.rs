use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::{StreamExt, stream};
use orbyn_contracts::{
    Project, ProjectGroupingMode, ProjectScopeCatalog, ProjectScopeCheckout, ProjectScopeGroup,
    ProjectScopeUnavailableReason, ProjectScopesQuery, ProjectSettingsSelection,
    ResolvedProjectSettingsScope,
};

use super::git_facts::ScopeGitFacts;
use super::git_probe::observe;
use super::remote::opaque;
use super::{MAX_PATH_BYTES, MAX_PROJECTS};
use crate::error::{CoreError, Result};
use crate::project::workspace::Workspace;
use crate::store::Store;
use crate::util::{canonicalize, sha256_hex, swr};

pub(super) const CATALOG_BUDGET: Duration = Duration::from_secs(3);

pub(super) async fn checkout(
    cache: &ScopeGitFacts,
    project: Project,
    mode: ProjectGroupingMode,
    deadline: Instant,
) -> ProjectScopeCheckout {
    let mut member = ProjectScopeCheckout {
        physical_key: opaque("checkout", &[&project.path]),
        project_id: project.id,
        name: project.name,
        project_icon: project.project_icon,
        favicon_path: project.favicon_path,
        metadata_revision: project.metadata_revision,
        path: None,
        repository_key: None,
        repository_label: None,
        repository_relative_path: None,
        grouping_mode: mode,
        metadata_complete: false,
        unavailable: None,
    };
    if project.path.len() > MAX_PATH_BYTES {
        member.unavailable = Some(ProjectScopeUnavailableReason::InvalidPath);
        return member;
    }
    member.path = Some(project.path.clone());
    let path = Path::new(&project.path);
    let Ok(real) = canonicalize(path) else {
        member.unavailable = Some(ProjectScopeUnavailableReason::CheckoutMissing);
        return member;
    };
    if !real.is_dir() {
        member.unavailable = Some(ProjectScopeUnavailableReason::CheckoutMissing);
        return member;
    }
    if real != path {
        member.unavailable = Some(ProjectScopeUnavailableReason::CheckoutChanged);
        return member;
    }
    // A read that already observed this folder reuses what it found while every file
    // Git read is unchanged; anything else observes the folder again. An observation
    // needs no process, so it also fits a budget another reader has spent.
    let facts = match cache
        .kept(&project.path, &real)
        .filter(|facts| facts.root().is_some() || !project.is_git)
    {
        Some(facts) => facts,
        None => {
            let Some(facts) = observe(path, &real, project.is_git, deadline).await else {
                return member;
            };
            cache.keep(&project.path, facts.clone());
            facts
        }
    };
    let Some(root) = facts.root() else {
        // Git found no work tree here, and the folder is not registered as one.
        member.metadata_complete = true;
        return member;
    };
    let Ok(relative) = real.strip_prefix(root) else {
        return member;
    };
    member.repository_relative_path = Some(relative.to_string_lossy().replace('\\', "/"));
    member.metadata_complete = true;
    if let Some(repository) = facts.repository() {
        member.repository_key = Some(opaque("repository", &[&repository.canonical]));
        member.repository_label = Some(repository.label.clone());
    }
    member
}

fn group_key(member: &ProjectScopeCheckout) -> String {
    if member.grouping_mode != ProjectGroupingMode::Separate
        && let Some(repository) = &member.repository_key
    {
        let relative = if member.grouping_mode == ProjectGroupingMode::RepositoryPath {
            member.repository_relative_path.as_deref().unwrap_or("")
        } else {
            ""
        };
        return opaque("group", &["repository", repository, relative]);
    }
    opaque("group", &["physical", &member.physical_key])
}

/// A selected key must still name the same group/checkout. Unavailable targets
/// never become All projects, including when their folder disappeared.
pub fn resolve_project_settings_scope(
    groups: &[ProjectScopeGroup],
    selection: Option<&ProjectSettingsSelection>,
    metadata_complete: bool,
) -> ResolvedProjectSettingsScope {
    let unavailable = |reason| ResolvedProjectSettingsScope::Unavailable { reason };
    let Some(selection) = selection else {
        return ResolvedProjectSettingsScope::AllProjects;
    };
    let (key, project_id) = match selection {
        ProjectSettingsSelection::AllProjects {} => {
            return ResolvedProjectSettingsScope::AllProjects;
        }
        ProjectSettingsSelection::ProjectGroup { group_key } => (group_key, None),
        ProjectSettingsSelection::Checkout {
            group_key,
            project_id,
        } => (group_key, Some(project_id)),
    };
    let Some(group) = groups.iter().find(|group| &group.key == key) else {
        return unavailable(if metadata_complete {
            ProjectScopeUnavailableReason::ProjectMissing
        } else {
            ProjectScopeUnavailableReason::MetadataUnavailable
        });
    };
    if let Some(id) = project_id {
        let Some(member) = group.members.iter().find(|member| &member.project_id == id) else {
            return unavailable(ProjectScopeUnavailableReason::CheckoutMissing);
        };
        if let Some(reason) = member.unavailable {
            return unavailable(reason);
        }
        return ResolvedProjectSettingsScope::Checkout {
            group_key: key.clone(),
            project_id: id.clone(),
        };
    }
    if let Some(reason) = group.members.iter().find_map(|member| member.unavailable) {
        return unavailable(reason);
    }
    if !metadata_complete
        && group
            .members
            .iter()
            .any(|member| member.repository_key.is_some())
    {
        return unavailable(ProjectScopeUnavailableReason::MetadataUnavailable);
    }
    ResolvedProjectSettingsScope::ProjectGroup {
        group_key: key.clone(),
        project_ids: group
            .members
            .iter()
            .map(|member| member.project_id.clone())
            .collect(),
    }
}

/// Every scoped writer uses the same metadata boundary, including a checkout
/// selected from a partially observed repository group.
pub(crate) fn selected_members(catalog: &ProjectScopeCatalog) -> Result<Vec<String>> {
    let (key, ids) = match &catalog.selection {
        ResolvedProjectSettingsScope::AllProjects => return Ok(Vec::new()),
        ResolvedProjectSettingsScope::Unavailable { .. } => {
            return Err(CoreError::SettingsScopeUnavailable);
        }
        ResolvedProjectSettingsScope::ProjectGroup {
            group_key,
            project_ids,
        } => (group_key, project_ids.clone()),
        ResolvedProjectSettingsScope::Checkout {
            group_key,
            project_id,
        } => (group_key, vec![project_id.clone()]),
    };
    let group = catalog
        .groups
        .iter()
        .find(|group| &group.key == key)
        .ok_or(CoreError::SettingsScopeUnavailable)?;
    for id in &ids {
        let member = group
            .members
            .iter()
            .find(|member| &member.project_id == id)
            .ok_or(CoreError::SettingsScopeUnavailable)?;
        if member.unavailable.is_some()
            || (!member.metadata_complete && member.grouping_mode != ProjectGroupingMode::Separate)
        {
            return Err(CoreError::SettingsScopeUnavailable);
        }
    }
    Ok(ids)
}

pub(crate) fn visible_members(catalog: &ProjectScopeCatalog) -> BTreeMap<String, String> {
    catalog
        .groups
        .iter()
        .flat_map(|group| &group.members)
        .filter_map(|member| Some((member.project_id.clone(), member.path.clone()?)))
        .collect()
}

/// Fence physical registration in the same SQLite transaction as the write.
/// Git/filesystem observations are bounded earlier and are not a filesystem lock.
pub(crate) fn fence_members(
    projects: &[Project],
    catalog: &ProjectScopeCatalog,
    library_root: &Path,
) -> Result<()> {
    let current: BTreeMap<_, _> = projects
        .iter()
        .filter(|project| !project.scratch && Path::new(&project.path) != library_root)
        .map(|project| (project.id.clone(), project.path.clone()))
        .collect();
    if current != visible_members(catalog) {
        return Err(CoreError::SettingsConflict);
    }
    Ok(())
}

// ECMAScript WhiteSpace and LineTerminator, matching the reference Name field.
// Rust trim includes NEL and omits BOM, so its Unicode predicate is different.
pub(super) fn trim_project_title(name: &str) -> &str {
    crate::project::project_icon_override::js_trim(name)
}

/// Every input of one catalog observation: the grouping recipe and the selection.
/// Reads with the same key observe the same workspace, so they share one observation.
pub(super) fn catalog_read_key(query: &ProjectScopesQuery) -> String {
    fn mode(mode: ProjectGroupingMode) -> &'static str {
        match mode {
            ProjectGroupingMode::Repository => "repository",
            ProjectGroupingMode::RepositoryPath => "repository_path",
            ProjectGroupingMode::Separate => "separate",
        }
    }
    // Overrides name one project each; their order is not an input of the observation.
    // Every field is length-prefixed, so a project id cannot stand in for a separator
    // plus another override and two different recipes never share a key.
    let mut overrides: Vec<(&str, &'static str)> = query
        .recipe
        .overrides
        .iter()
        .map(|entry| (entry.project_id.as_str(), mode(entry.mode)))
        .collect();
    overrides.sort_unstable();
    let fields: Vec<&str> = overrides
        .iter()
        .flat_map(|(project, mode)| [*project, *mode])
        .collect();
    let overrides = opaque("overrides", &fields);
    let selection = match &query.selection {
        None | Some(ProjectSettingsSelection::AllProjects {}) => "all".to_owned(),
        Some(ProjectSettingsSelection::ProjectGroup { group_key }) => format!("group:{group_key}"),
        Some(ProjectSettingsSelection::Checkout {
            group_key,
            project_id,
        }) => format!("checkout:{group_key}:{project_id}"),
    };
    swr::key(&["catalog", mode(query.recipe.mode), &overrides, &selection])
}

/// One catalog observation: the registered projects and each one's Git metadata,
/// bounded together under one deadline.
pub(super) async fn observe_catalog(
    store: Arc<Store>,
    workspace: Arc<Workspace>,
    scope_git: Arc<ScopeGitFacts>,
    query: ProjectScopesQuery,
) -> Result<ProjectScopeCatalog> {
    // Match the existing project sidebar: the harness library is not a
    // selectable project. Missing workspace state must not broaden targets.
    let library_root = workspace.root()?;
    let projects: Vec<_> = store
        .list_projects()?
        .into_iter()
        .filter(|project| Path::new(&project.path) != library_root)
        .collect();
    if projects.len() > MAX_PROJECTS || query.recipe.overrides.len() > MAX_PROJECTS {
        return Err(CoreError::Invalid("Too many local project scopes.".into()));
    }
    let known: BTreeSet<_> = projects.iter().map(|project| project.id.as_str()).collect();
    let mut overrides = BTreeMap::new();
    for entry in &query.recipe.overrides {
        if !known.contains(entry.project_id.as_str()) {
            return Err(CoreError::NotFound("project grouping override".into()));
        }
        if overrides
            .insert(entry.project_id.clone(), entry.mode)
            .is_some()
        {
            return Err(CoreError::Invalid(
                "A project grouping override is repeated.".into(),
            ));
        }
    }
    let reader = tokio::time::timeout(CATALOG_BUDGET, workspace.library_reader())
        .await
        .ok();
    // A busy library prevents observing Git, not reading environment defaults.
    // Return physical targets with incomplete metadata rather than claim a
    // complete group or misclassify the contention as an app install.
    let deadline = Instant::now()
        + if reader.is_some() {
            CATALOG_BUDGET
        } else {
            Duration::ZERO
        };
    let members = stream::iter(projects)
        .map(|project| {
            let mode = overrides
                .get(&project.id)
                .copied()
                .unwrap_or(query.recipe.mode);
            checkout(&scope_git, project, mode, deadline)
        })
        .buffer_unordered(4)
        .collect::<Vec<_>>()
        .await;
    let mut grouped: BTreeMap<String, Vec<ProjectScopeCheckout>> = BTreeMap::new();
    for member in members {
        grouped.entry(group_key(&member)).or_default().push(member);
    }
    let mut groups = Vec::new();
    for (key, mut members) in grouped {
        members.sort_by(|a, b| a.project_id.cmp(&b.project_id));
        let names: BTreeSet<_> = members.iter().map(|member| member.name.as_str()).collect();
        let first = &members[0];
        let repository_label = first.repository_label.as_deref();
        let shared_custom_name = names.len() == 1
            && repository_label.is_none_or(|label| {
                first.name != label && Some(first.name.as_str()) != label.rsplit('/').next()
            });
        let label = if members.len() == 1 || shared_custom_name {
            first.name.clone()
        } else {
            first
                .repository_label
                .as_ref()
                .unwrap_or(&first.name)
                .clone()
        };
        groups.push(ProjectScopeGroup {
            key,
            label,
            members,
        });
    }
    let metadata_complete = groups
        .iter()
        .flat_map(|group| &group.members)
        .all(|member| member.metadata_complete);
    let membership: Vec<_> = groups
        .iter()
        .map(|group| {
            (
                &group.key,
                group
                    .members
                    .iter()
                    .map(|member| {
                        (
                            &member.project_id,
                            &member.physical_key,
                            member.grouping_mode,
                            member.unavailable,
                            member.metadata_complete,
                        )
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    let bytes = serde_json::to_vec(&(query.recipe.mode, overrides, membership))?;
    let version = opaque("catalog", &[&sha256_hex(&bytes)]);
    let selection =
        resolve_project_settings_scope(&groups, query.selection.as_ref(), metadata_complete);
    Ok(ProjectScopeCatalog {
        version,
        groups,
        metadata_complete,
        selection,
    })
}
