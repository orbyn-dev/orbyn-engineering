//! Resolve the signed helper offered in the macOS permissions panel.

use super::super::commands::helper_bundle_candidates;
use super::{HELPER_APP_NAME, platform};
use std::path::{Path, PathBuf};

pub(super) const HELPER_INFO_PLIST_REL_PATH: &str = "Contents/Info.plist";
pub(super) const HELPER_BINARY_REL_PATH: &str = "Contents/MacOS/orbyn-computer-use";

fn is_regular_file(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| !m.file_type().is_symlink() && m.is_file())
}

pub(super) fn is_intact_app_bundle(p: &Path, require_helper_bin: bool) -> bool {
    p.is_absolute()
        && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("app"))
        && !p
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        && std::fs::symlink_metadata(p).is_ok_and(|m| !m.file_type().is_symlink() && m.is_dir())
        && is_regular_file(&p.join(HELPER_INFO_PLIST_REL_PATH))
        && (!require_helper_bin || is_regular_file(&p.join(HELPER_BINARY_REL_PATH)))
}

pub fn is_helper_bundle_str(raw: &str) -> bool {
    Path::new(raw.trim())
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case(HELPER_APP_NAME))
}

fn same_bundle_path(a: &Path, b: &Path) -> bool {
    a == b
        || matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(x), Ok(y)) if x == y)
}

// The Applications folder is shared. Only offer the copy signed and bundled
// with this build, never an unrelated app with the same display name.
fn matches_embedded_helper(candidate: &Path, embedded: &Path) -> bool {
    is_intact_app_bundle(candidate, true)
        && is_intact_app_bundle(embedded, true)
        && ["Contents", "Contents/MacOS", "Contents/_CodeSignature"]
            .iter()
            .all(|dir| std::fs::symlink_metadata(candidate.join(dir)).is_ok_and(|m| m.is_dir()))
        && [
            HELPER_BINARY_REL_PATH,
            HELPER_INFO_PLIST_REL_PATH,
            "Contents/_CodeSignature/CodeResources",
        ]
        .iter()
        .all(|rel| {
            let file = candidate.join(rel);
            is_regular_file(&file)
                && matches!(
                    (std::fs::metadata(&file), std::fs::metadata(embedded.join(rel))),
                    (Ok(a), Ok(b)) if a.len() == b.len()
                )
                && matches!(
                    (std::fs::read(file), std::fs::read(embedded.join(rel))),
                    (Ok(a), Ok(b)) if !a.is_empty() && a == b
                )
        })
}

pub(super) fn resolve_helper_bundle_path_from(
    applications: Option<&Path>,
    explicit: Option<&str>,
    env_app: Option<&str>,
    env_stage: Option<&str>,
    home: Option<&Path>,
    exe: Option<&Path>,
) -> Option<String> {
    let mut trusted: Vec<(PathBuf, bool)> = env_app
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| (PathBuf::from(s), true))
        .into_iter()
        .collect();
    if let Some(stage) = env_stage
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        trusted.push((stage.join(HELPER_APP_NAME), true));
    }
    let bundled = helper_bundle_candidates(None, exe);
    if let Some(root) = applications {
        let installed = root.join(HELPER_APP_NAME);
        if bundled
            .iter()
            .any(|(app, helper)| *helper && matches_embedded_helper(&installed, app))
        {
            trusted.push((installed, true));
        }
    }
    if applications.is_none() {
        trusted.extend(helper_bundle_candidates(home, None));
        trusted.extend(bundled);
    }
    let intact = |p: &Path, h: bool| {
        (!h || is_helper_bundle_str(&p.to_string_lossy())) && is_intact_app_bundle(p, h)
    };
    if let Some(raw) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(raw);
        let any_helper = trusted.iter().any(|(c, h)| *h && intact(c, true));
        return trusted
            .iter()
            .any(|(c, h)| {
                (*h || !any_helper) && intact(c, *h) && intact(&p, *h) && same_bundle_path(&p, c)
            })
            .then(|| p.to_string_lossy().into_owned());
    }
    trusted
        .into_iter()
        .find(|(p, h)| intact(p, *h))
        .map(|(p, _)| p.to_string_lossy().into_owned())
}

pub(super) fn packaged_mac() -> bool {
    cfg!(target_os = "macos")
        && std::env::current_exe().is_ok_and(|exe| {
            exe.ancestors()
                .any(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("app")))
        })
}

pub fn resolve_helper_bundle_path(explicit: Option<&str>) -> Option<String> {
    let env_app = std::env::var("ORBYN_COMPUTER_HELPER_APP").ok();
    let env_stage = std::env::var("ORBYN_COMPUTER_HELPER_STAGE_DIR").ok();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let exe = std::env::current_exe().ok();
    let res = resolve_helper_bundle_path_from(
        packaged_mac().then(|| Path::new("/Applications")),
        explicit,
        env_app.as_deref(),
        env_stage.as_deref(),
        home.as_deref(),
        exe.as_deref(),
    );
    if packaged_mac() || explicit.is_some_and(|s| !s.trim().is_empty()) {
        res
    } else {
        res.or_else(platform::default_bundle_path)
    }
}

// The daemon probe can install or replace the helper. Validate the resulting
// bundle before presenting a drag target or reporting its grants.
pub(super) fn probe_then_resolve(
    probe: impl FnOnce(&str) -> Option<(bool, bool)>,
    resolve: impl FnOnce() -> Option<String>,
) -> (Option<String>, (bool, bool)) {
    let grants = probe("/Applications/Orbyn Computer Use.app");
    let path = resolve();
    let grants = grants.filter(|_| path.is_some()).unwrap_or_default();
    (path, grants)
}
