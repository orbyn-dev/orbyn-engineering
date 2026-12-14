//! Local settings targets derived from registered physical projects. Git is read
//! without transport or helpers. Remote URLs never leave this module or enter storage.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::{StreamExt, stream};
use orbyn_contracts::{
    Project, ProjectGroupingMode, ProjectScopeCatalog, ProjectScopeCheckout, ProjectScopeGroup,
    ProjectScopeUnavailableReason, ProjectScopesQuery, ProjectSettingsSelection,
    ResolvedProjectSettingsScope,
};
use tokio::io::AsyncReadExt;

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::host::process::ManagedChild;
use crate::project::workspace::Workspace;
use crate::store::Store;
use crate::util::{canonicalize, sha256_hex, swr};

pub(crate) mod git_facts;

use git_facts::{GitFacts, ScopeGitFacts, Watch};

const MAX_PROJECTS: usize = 512;
pub(crate) use crate::util::primitives::MAX_PROJECT_METADATA_BYTES;
const MAX_PATH_BYTES: usize = 8 * 1024;
const MAX_REMOTE_BYTES: usize = 8 * 1024;
const MAX_CAPTURE: u64 = 64 * 1024;
const CATALOG_BUDGET: Duration = Duration::from_secs(3);
const GIT_BUDGET: Duration = Duration::from_secs(2);
const REAP_BUDGET: Duration = Duration::from_secs(1);

fn opaque(namespace: &str, pieces: &[&str]) -> String {
    let mut bytes = Vec::new();
    for piece in pieces {
        bytes.extend_from_slice(&(piece.len() as u64).to_be_bytes());
        bytes.extend_from_slice(piece.as_bytes());
    }
    format!("{namespace}_{}", sha256_hex(&bytes))
}

#[derive(Clone)]
struct Repository {
    canonical: String,
    label: String,
}

/// Equivalence is deliberately limited to ordinary HTTPS/SSH/SCP locators.
/// Keep path case and explicit ports; discard userinfo, query and fragment.
fn remote_repository(raw: &str) -> Option<Repository> {
    if raw.is_empty()
        || raw.len() > MAX_REMOTE_BYTES
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let (authority, path) = if let Some((scheme, rest)) = raw.split_once("://") {
        if !matches!(scheme.to_ascii_lowercase().as_str(), "https" | "ssh") {
            return None;
        }
        let parsed = reqwest::Url::parse(raw).ok()?;
        parsed.host_str()?;
        let boundary = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        (
            &rest[..boundary],
            rest.get(boundary..)?.trim_start_matches('/'),
        )
    } else {
        if raw.contains("::") || raw.contains('\\') {
            return None;
        }
        let (host, path) = raw.split_once(':')?;
        if host.contains('/')
            || host.len() == 1
            || matches!(host, "http" | "https" | "ssh" | "file" | "git" | "ext")
        {
            return None;
        }
        (host, path)
    };
    let endpoint = authority.rsplit('@').next()?;
    // Validate the endpoint without retaining or returning any userinfo.
    reqwest::Url::parse(&format!("ssh://{endpoint}/"))
        .ok()?
        .host_str()?;
    let path = path.split(['?', '#']).next()?.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    if path.is_empty()
        || path.contains('\\')
        || path.split('/').any(|part| matches!(part, "" | "." | ".."))
    {
        return None;
    }
    let lowered = path.to_ascii_lowercase();
    if lowered.contains("%2f") || lowered.contains("%5c") || lowered.contains("%2e") {
        return None;
    }
    Some(Repository {
        canonical: format!("{}/{path}", endpoint.to_ascii_lowercase()),
        label: path.to_owned(),
    })
}

fn local_remote(raw: &str) -> bool {
    if raw.to_ascii_lowercase().starts_with("file:") {
        return true;
    }
    if raw.contains("://") {
        return false;
    }
    let Some(colon) = raw.find(':') else {
        return true;
    };
    (colon == 1 && raw.as_bytes().first().is_some_and(u8::is_ascii_alphabetic))
        || raw[..colon].contains(['/', '\\'])
}

fn repository_from_config(bytes: &[u8]) -> std::result::Result<Option<Repository>, ()> {
    let mut remotes = BTreeMap::new();
    for entry in bytes
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
    {
        let entry = std::str::from_utf8(entry).map_err(|_| ())?;
        let (key, value) = entry.split_once('\n').ok_or(())?;
        // Do not follow arbitrary include files or guess Git URL rewrites.
        if key.starts_with("include.") || key.starts_with("includeif.") || key.starts_with("url.") {
            return Err(());
        }
        let name = key
            .strip_prefix("remote.")
            .and_then(|key| key.strip_suffix(".url"))
            .ok_or(())?;
        if name.is_empty() || value.len() > MAX_REMOTE_BYTES {
            return Err(());
        }
        // Git fetch uses the first URL, including across common/worktree config.
        remotes.entry(name).or_insert(value);
    }
    for name in ["origin", "upstream"] {
        if let Some(raw) = remotes.get(name)
            && !local_remote(raw)
        {
            return Ok(remote_repository(raw));
        }
    }
    Ok(remotes
        .values()
        .filter(|raw| !local_remote(raw))
        .find_map(|raw| remote_repository(raw)))
}

/// Counts the Git processes `metadata` starts, so a test shows how many a catalog read
/// spawns instead of trusting a number. Recording the folder each one ran in keeps a
/// parallel test's processes out of another test's count.
#[cfg(test)]
pub(super) mod git_spawns {
    use std::path::Path;
    use std::sync::{Mutex, PoisonError};

    static SPAWNED: Mutex<Vec<String>> = Mutex::new(Vec::new());

    pub(super) fn record(folder: &Path) {
        let mut spawned = SPAWNED.lock().unwrap_or_else(PoisonError::into_inner);
        spawned.push(folder.to_string_lossy().into_owned());
    }

    /// The Git processes started in `folder` so far.
    pub(super) fn count(folder: &Path) -> usize {
        let folder = folder.to_string_lossy();
        let spawned = SPAWNED.lock().unwrap_or_else(PoisonError::into_inner);
        spawned
            .iter()
            .filter(|spawned| spawned.as_str() == folder)
            .count()
    }
}

/// Changes a folder after the discovery that named its work tree and Git directory, and before
/// the watch that has to describe that answer, which is otherwise only a timing window. Keyed by
/// the folder, so a test running beside another one arms only its own observation.
#[cfg(test)]
pub(super) mod discovery_window {
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, PoisonError};

    type Change = Box<dyn FnOnce(&Path) + Send>;

    static ARMED: Mutex<Option<(PathBuf, Change)>> = Mutex::new(None);

    /// Runs `change` after `folder` is next discovered, once.
    pub(super) fn arm(folder: &Path, change: impl FnOnce(&Path) + Send + 'static) {
        let folder = crate::util::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
        let mut armed = ARMED.lock().unwrap_or_else(PoisonError::into_inner);
        *armed = Some((folder, Box::new(change)));
    }

    /// Changes `folder` if a test armed it for this observation.
    pub(super) fn run(folder: &Path) {
        let change = {
            let mut armed = ARMED.lock().unwrap_or_else(PoisonError::into_inner);
            let mine = matches!(armed.as_ref(), Some((key, _)) if key == folder);
            if mine { armed.take() } else { None }
        };
        // Run outside the lock: the change reads and writes the filesystem, and a held lock would
        // turn a panicking change into a poisoned one.
        if let Some((_, change)) = change {
            change(folder);
        }
    }
}

async fn metadata(path: &Path, args: &[&str], deadline: Instant) -> Option<(i32, Vec<u8>)> {
    let budget = deadline
        .saturating_duration_since(Instant::now())
        .min(GIT_BUDGET);
    if budget.is_zero() {
        return None;
    }
    let mut command = crate::source_control::git::command(&std::env::temp_dir());
    command
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "credential.helper=",
            "-c",
            "protocol.allow=never",
        ])
        .arg("-C")
        .arg(path)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "Never")
        .stderr(Stdio::null());
    // Metadata must come from this checkout, not an enclosing Git invocation.
    // Disable trace sinks too: config tracing can otherwise emit remote userinfo.
    for (name, _) in std::env::vars_os() {
        let text = name.to_string_lossy();
        if text.starts_with("GIT_TRACE")
            || text.starts_with("GIT_CONFIG_")
            || matches!(
                text.as_ref(),
                "GIT_DIR"
                    | "GIT_WORK_TREE"
                    | "GIT_COMMON_DIR"
                    | "GIT_INDEX_FILE"
                    | "GIT_CONFIG"
                    | "GIT_CEILING_DIRECTORIES"
                    | "GIT_DISCOVERY_ACROSS_FILESYSTEM"
            )
        {
            command.env_remove(name);
        }
    }
    #[cfg(unix)]
    let null = "/dev/null";
    #[cfg(windows)]
    let null = "NUL";
    command
        .env("GIT_CONFIG_GLOBAL", null)
        .env("GIT_CONFIG_SYSTEM", null);
    #[cfg(unix)]
    command.process_group(0);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    #[cfg(test)]
    git_spawns::record(path);
    let mut child = ManagedChild::spawn(command).ok()?;
    let mut stdout = child.child_mut().stdout.take()?.take(MAX_CAPTURE + 1);
    let result = tokio::time::timeout(budget, async {
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).await.ok()?;
        if bytes.len() as u64 > MAX_CAPTURE {
            return None;
        }
        Some((child.wait().await.ok()?.code()?, bytes))
    })
    .await
    .ok()
    .flatten();
    drop(stdout);
    child.terminate();
    if !matches!(
        tokio::time::timeout(REAP_BUDGET, child.wait()).await,
        Ok(Ok(_))
    ) {
        let _ = tokio::time::timeout(REAP_BUDGET, child.child_mut().kill()).await;
    }
    result
}

/// The configuration an observation reads: the remote a repository is named by, and nothing a link
/// in it could point at. Global and system configuration stay off in [`metadata`].
const CONFIGURATION: [&str; 5] = [
    "config",
    "--no-includes",
    "--null",
    "--get-regexp",
    r"^(remote\..*\.url|include\..*|includeif\..*|url\..*\.(insteadof|pushinsteadof))$",
];

/// The command that names a folder's work tree root and the Git directory it read that from.
const DISCOVERY: [&str; 3] = ["rev-parse", "--show-toplevel", "--absolute-git-dir"];

/// One answer to [`DISCOVERY`]: the work tree root Git named, and the Git directory it named
/// beside it. A folder Git names no work tree for is not one of these.
struct Answer {
    root: PathBuf,
    git_dir: Option<PathBuf>,
}

impl Answer {
    fn read(output: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(output).ok()?;
        let mut lines = text.lines();
        // `lines` already drops Git's line terminator, and every byte it leaves belongs to the
        // path: Git names a folder whose name ends in a space, and trimming it names another one.
        let top = lines.next()?;
        if top.len() > MAX_PATH_BYTES {
            return None;
        }
        let root = canonicalize(Path::new(top)).ok()?;
        // Git names its directory after the root; it read the answer from there.
        let git_dir = lines
            .next()
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from);
        Some(Self { root, git_dir })
    }

    /// Whether `self` names the same repository as `other`: the same work tree root, and the same
    /// Git directory the answer was read from. A watch is built from the paths the first answer
    /// named, so a second answer naming another repository is one it does not describe.
    fn names(&self, other: &Self) -> bool {
        self.root == other.root
            && match (self.git_dir.as_deref(), other.git_dir.as_deref()) {
                (None, None) => true,
                (Some(mine), Some(theirs)) => matches!(
                    (canonicalize(mine), canonicalize(theirs)),
                    (Ok(mine), Ok(theirs)) if mine == theirs
                ),
                _ => false,
            }
    }
}

/// Observes one folder's Git identity: the two commands that read it, and what their
/// answer rests on. `None` leaves the checkout unobserved, as a failed or partial read
/// always did, and nothing is kept for it.
async fn observe(path: &Path, real: &Path, is_git: bool, deadline: Instant) -> Option<GitFacts> {
    let output = match metadata(path, &DISCOVERY, deadline).await {
        Some((0, output)) => output,
        Some((128, _)) if !is_git && !path.join(".git").exists() => {
            // Git also exits 128 when the configuration above the folder cannot be read, and a
            // folder inside a repository Orbyn cannot read is not a folder without one: it is
            // answered as complete only when the configuration read says there is none.
            return matches!(
                metadata(path, &CONFIGURATION, deadline).await,
                Some((0 | 1, _))
            )
            .then(|| GitFacts::no_work_tree(real));
        }
        _ => return None,
    };
    let first = Answer::read(&output)?;
    // What the answer will rest on is watched before the configuration is read, so no byte the
    // answer comes from is newer than the watch that vouches for it.
    #[cfg(test)]
    discovery_window::run(real);
    let watch = first
        .git_dir
        .as_deref()
        .and_then(|git_dir| Watch::work_tree(real, &first.root, git_dir));
    // The watch is taken after the answer was read, so a repository that changed in between -- one
    // that turned bare, one whose `.git` names another directory, one that became its own
    // repository or lost the one above it -- is one the watch does not describe, however unchanged
    // the files it does cover. Ask Git again, now that the watch vouches for the state that answers,
    // and keep the observation only when both answers name the same repository.
    let Some((0, output)) = metadata(path, &DISCOVERY, deadline).await else {
        return None;
    };
    if !Answer::read(&output).is_some_and(|again| again.names(&first)) {
        return None;
    }
    // Inspect configuration without includes: the identity comes from the files the answer rests
    // on, never from what a link in them points at. Global/system configuration and
    // caller-provided config are disabled in metadata.
    let repository = match metadata(path, &CONFIGURATION, deadline).await {
        Some((0, bytes)) => repository_from_config(&bytes).ok()?,
        Some((1, _)) => None,
        _ => return None,
    };
    // A file that changed while the configuration was read vouches for nothing: the answer is
    // returned once and not kept, as any observation that cannot be watched is.
    let watch = watch.filter(Watch::holds);
    Some(GitFacts::work_tree(real, first.root, watch, repository))
}

async fn checkout(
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
fn trim_project_title(name: &str) -> &str {
    crate::project::project_icon_override::js_trim(name)
}

/// Every input of one catalog observation: the grouping recipe and the selection.
/// Reads with the same key observe the same workspace, so they share one observation.
fn catalog_read_key(query: &ProjectScopesQuery) -> String {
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
async fn observe_catalog(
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
    /// share one observation. A completed observation is not kept: every read still
    /// observes the workspace as it is when the read starts.
    pub async fn project_scope_catalog(
        &self,
        query: &ProjectScopesQuery,
    ) -> Result<ProjectScopeCatalog> {
        let key = catalog_read_key(query);
        let (store, workspace, query) = (self.store.clone(), self.workspace.clone(), query.clone());
        let scope_git = self.scope_git.clone();
        #[cfg(test)]
        let observation_key = key.clone();
        self.project_scope_reads
            .get(&key, "project-scopes", false, move || async move {
                #[cfg(test)]
                observation_hooks::observe(&observation_key).await;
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
