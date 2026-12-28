//! Resolve the signed helper offered in the macOS permissions panel.

use super::super::commands::helper_bundle_candidates;
use super::{HELPER_APP_NAME, platform};
use std::fmt;
use std::path::{Path, PathBuf};

pub(super) const HELPER_INFO_PLIST_REL_PATH: &str = "Contents/Info.plist";
pub(super) const HELPER_BINARY_REL_PATH: &str = "Contents/MacOS/orbyn-computer-use";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum HelperBundleError {
    UntrustedExplicitPath,
    NotInstalled { expected: PathBuf },
    StaleOrMismatched { installed: PathBuf },
    MissingEmbeddedHelper,
    ConfiguredPathNotReady { expected: PathBuf },
    NotFound,
}

impl HelperBundleError {
    pub(super) fn probe_target(&self) -> Option<String> {
        match self {
            Self::NotInstalled { expected } | Self::ConfiguredPathNotReady { expected }
                if is_safe_helper_target(expected) =>
            {
                Some(expected.to_string_lossy().into_owned())
            }
            Self::StaleOrMismatched { installed } if is_safe_helper_target(installed) => {
                Some(installed.to_string_lossy().into_owned())
            }
            Self::UntrustedExplicitPath
            | Self::NotInstalled { .. }
            | Self::StaleOrMismatched { .. }
            | Self::MissingEmbeddedHelper
            | Self::ConfiguredPathNotReady { .. }
            | Self::NotFound => None,
        }
    }
}

impl fmt::Display for HelperBundleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UntrustedExplicitPath => write!(f, "Untrusted helper bundle path"),
            Self::NotInstalled { expected } => write!(
                f,
                "{HELPER_APP_NAME} is not installed at {}. Stage or install the Computer Use helper before granting permissions.",
                expected.display()
            ),
            Self::StaleOrMismatched { installed } => write!(
                f,
                "{HELPER_APP_NAME} at {} does not match this version of Orbyn Engineering (stale or modified). Re-stage or reinstall the helper before granting permissions.",
                installed.display()
            ),
            Self::MissingEmbeddedHelper => write!(
                f,
                "This Orbyn Engineering build does not contain an intact embedded {HELPER_APP_NAME}. Reinstall Orbyn Engineering before granting permissions."
            ),
            Self::ConfiguredPathNotReady { expected } => write!(
                f,
                "Configured Computer Use helper at {} is missing or incomplete. Stage or install {HELPER_APP_NAME} before granting permissions.",
                expected.display()
            ),
            Self::NotFound => write!(
                f,
                "Could not find an intact {HELPER_APP_NAME} bundle. Stage or install the Computer Use helper before granting permissions."
            ),
        }
    }
}

enum ApplicationsState {
    NotApplicable,
    Matched,
    MissingEmbedded,
    Stale(PathBuf),
    NotInstalled(PathBuf),
}

fn is_regular_file(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| !m.file_type().is_symlink() && m.is_file())
}

fn is_safe_helper_target(p: &Path) -> bool {
    p.is_absolute()
        && !p
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        && is_helper_bundle_str(&p.to_string_lossy())
        && !std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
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

pub(super) fn resolve_helper_bundle_with_diagnostics_from(
    applications: Option<&Path>,
    explicit: Option<&str>,
    env_app: Option<&str>,
    env_stage: Option<&str>,
    home: Option<&Path>,
    exe: Option<&Path>,
) -> Result<String, HelperBundleError> {
    let env_app_path = env_app
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let env_stage_app = env_stage
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map(|stage| stage.join(HELPER_APP_NAME));

    let mut trusted: Vec<(PathBuf, bool)> =
        env_app_path.iter().cloned().map(|p| (p, true)).collect();
    if let Some(staged) = env_stage_app.clone() {
        trusted.push((staged, true));
    }

    let bundled = helper_bundle_candidates(None, exe);
    let app_state = if let Some(root) = applications {
        let installed = root.join(HELPER_APP_NAME);
        let has_embedded = bundled
            .iter()
            .any(|(app, helper)| *helper && is_intact_app_bundle(app, true));
        if bundled
            .iter()
            .any(|(app, helper)| *helper && matches_embedded_helper(&installed, app))
        {
            trusted.push((installed, true));
            ApplicationsState::Matched
        } else if !has_embedded {
            ApplicationsState::MissingEmbedded
        } else if std::fs::symlink_metadata(&installed).is_ok() {
            ApplicationsState::Stale(installed)
        } else {
            ApplicationsState::NotInstalled(installed)
        }
    } else {
        ApplicationsState::NotApplicable
    };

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
        if trusted.iter().any(|(c, h)| {
            (*h || !any_helper) && intact(c, *h) && intact(&p, *h) && same_bundle_path(&p, c)
        }) {
            return Ok(p.to_string_lossy().into_owned());
        }
        if is_safe_helper_target(&p) {
            if let Some(expected) = env_app_path.as_ref().filter(|c| same_bundle_path(&p, c)) {
                return Err(HelperBundleError::ConfiguredPathNotReady {
                    expected: expected.clone(),
                });
            }
            if let Some(expected) = env_stage_app.as_ref().filter(|c| same_bundle_path(&p, c)) {
                return Err(HelperBundleError::ConfiguredPathNotReady {
                    expected: expected.clone(),
                });
            }
            if let Some(root) = applications
                && same_bundle_path(&p, &root.join(HELPER_APP_NAME))
            {
                return Err(match app_state {
                    ApplicationsState::Stale(installed) => {
                        HelperBundleError::StaleOrMismatched { installed }
                    }
                    ApplicationsState::NotInstalled(expected) => {
                        HelperBundleError::NotInstalled { expected }
                    }
                    ApplicationsState::MissingEmbedded => HelperBundleError::MissingEmbeddedHelper,
                    ApplicationsState::NotApplicable | ApplicationsState::Matched => {
                        HelperBundleError::UntrustedExplicitPath
                    }
                });
            }
        }
        return Err(HelperBundleError::UntrustedExplicitPath);
    }

    if let Some((p, _)) = trusted.into_iter().find(|(p, h)| intact(p, *h)) {
        return Ok(p.to_string_lossy().into_owned());
    }
    if let Some(expected) = env_app_path {
        return Err(HelperBundleError::ConfiguredPathNotReady { expected });
    }
    if let Some(expected) = env_stage_app {
        return Err(HelperBundleError::ConfiguredPathNotReady { expected });
    }
    Err(match app_state {
        ApplicationsState::Stale(installed) => HelperBundleError::StaleOrMismatched { installed },
        ApplicationsState::NotInstalled(expected) => HelperBundleError::NotInstalled { expected },
        ApplicationsState::MissingEmbedded => HelperBundleError::MissingEmbeddedHelper,
        ApplicationsState::NotApplicable | ApplicationsState::Matched => {
            HelperBundleError::NotFound
        }
    })
}

#[cfg(test)]
pub(super) fn resolve_helper_bundle_path_from(
    applications: Option<&Path>,
    explicit: Option<&str>,
    env_app: Option<&str>,
    env_stage: Option<&str>,
    home: Option<&Path>,
    exe: Option<&Path>,
) -> Option<String> {
    resolve_helper_bundle_with_diagnostics_from(
        applications,
        explicit,
        env_app,
        env_stage,
        home,
        exe,
    )
    .ok()
}

pub(super) fn packaged_mac() -> bool {
    cfg!(target_os = "macos")
        && std::env::current_exe().is_ok_and(|exe| {
            exe.ancestors()
                .any(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("app")))
        })
}

pub(super) fn resolve_helper_bundle_result(
    explicit: Option<&str>,
) -> Result<String, HelperBundleError> {
    let env_app = std::env::var("ORBYN_COMPUTER_HELPER_APP").ok();
    let env_stage = std::env::var("ORBYN_COMPUTER_HELPER_STAGE_DIR").ok();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let exe = std::env::current_exe().ok();
    let res = resolve_helper_bundle_with_diagnostics_from(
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
        res.or_else(|err| platform::default_bundle_path().ok_or(err))
    }
}

pub fn resolve_helper_bundle_path(explicit: Option<&str>) -> Option<String> {
    resolve_helper_bundle_result(explicit).ok()
}

// Resolve target path first so probing targets the actual configured or installed
// bundle (never a hardcoded `/Applications` path when overridden), then re-validate
// after the probe in case the daemon staged or replaced the helper.
pub(super) fn probe_then_resolve(
    probe: impl FnOnce(&str) -> Option<(bool, bool)>,
    resolve: impl Fn() -> Result<String, HelperBundleError>,
) -> (Result<String, HelperBundleError>, (bool, bool)) {
    let initial = resolve();
    let probe_target = match &initial {
        Ok(path) => Some(path.clone()),
        Err(err) => err.probe_target(),
    };
    let Some(target) = probe_target else {
        return (initial, (false, false));
    };
    let grants = probe(&target);
    match resolve() {
        Ok(path) if same_bundle_path(Path::new(&path), Path::new(&target)) => {
            (Ok(path), grants.unwrap_or_default())
        }
        Ok(path) => (Ok(path), (false, false)),
        Err(err) => (Err(err), (false, false)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write_bundle(app_dir: &Path, helper: bool) {
        let touch = |rel: &str| {
            let f = app_dir.join(rel);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(&f, b"ok").unwrap();
        };
        touch(HELPER_INFO_PLIST_REL_PATH);
        if helper {
            touch(HELPER_BINARY_REL_PATH);
        }
    }

    #[test]
    fn probe_then_resolve_targets_override_and_distinguishes_stale_packaged_helper() {
        let uniq = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = TempDir(std::env::temp_dir().join(format!("orbyn-oc17-18-{uniq}")));
        let p = |rel: &str| root.0.join(rel);
        let s = |path: &Path| path.to_string_lossy().into_owned();

        let applications = p("Applications");
        let installed = applications.join(HELPER_APP_NAME);
        let outer = p("App.app");
        let exe = outer.join("Contents/MacOS/app");
        let bundled = outer
            .join("Contents/Resources/helpers")
            .join(HELPER_APP_NAME);
        let env_app = p("override-env").join(HELPER_APP_NAME);
        let stage_dir = p("override-stage");
        let stage_app = stage_dir.join(HELPER_APP_NAME);

        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, b"").unwrap();
        write_bundle(&bundled, true);
        let bundled_seal = bundled.join("Contents/_CodeSignature/CodeResources");
        std::fs::create_dir_all(bundled_seal.parent().unwrap()).unwrap();
        std::fs::write(&bundled_seal, b"seal-v2").unwrap();

        // OC-17: ORBYN_COMPUTER_HELPER_APP override is probed directly instead of hardcoded /Applications.
        write_bundle(&env_app, true);
        let mut probed = Vec::new();
        let (res, grants) = probe_then_resolve(
            |target| {
                probed.push(target.to_owned());
                Some((true, false))
            },
            || {
                resolve_helper_bundle_with_diagnostics_from(
                    Some(&applications),
                    None,
                    Some(&s(&env_app)),
                    None,
                    None,
                    Some(&exe),
                )
            },
        );
        assert_eq!(res, Ok(s(&env_app)));
        assert_eq!(grants, (true, false));
        assert_eq!(probed, vec![s(&env_app)]);

        // OC-17: Unstaged ORBYN_COMPUTER_HELPER_STAGE_DIR probes the configured stage path and succeeds once staged.
        let mut stage_probed = Vec::new();
        let (stage_res, stage_grants) = probe_then_resolve(
            |target| {
                stage_probed.push(target.to_owned());
                write_bundle(&stage_app, true);
                Some((false, true))
            },
            || {
                resolve_helper_bundle_with_diagnostics_from(
                    Some(&applications),
                    None,
                    None,
                    Some(&s(&stage_dir)),
                    None,
                    Some(&exe),
                )
            },
        );
        assert_eq!(stage_res, Ok(s(&stage_app)));
        assert_eq!(stage_grants, (false, true));
        assert_eq!(stage_probed, vec![s(&stage_app)]);

        // OC-18: Stale /Applications copy failing matches_embedded_helper reports StaleOrMismatched
        // with an actionable message and never grants or launches the stale copy.
        write_bundle(&installed, true);
        let installed_seal = installed.join("Contents/_CodeSignature/CodeResources");
        std::fs::create_dir_all(installed_seal.parent().unwrap()).unwrap();
        std::fs::write(&installed_seal, b"seal-v1-stale").unwrap();
        let (stale_res, stale_grants) = probe_then_resolve(
            |target| {
                assert_eq!(target, s(&installed));
                Some((true, true))
            },
            || {
                resolve_helper_bundle_with_diagnostics_from(
                    Some(&applications),
                    None,
                    None,
                    None,
                    None,
                    Some(&exe),
                )
            },
        );
        assert_eq!(
            stale_res,
            Err(HelperBundleError::StaleOrMismatched {
                installed: installed.clone()
            })
        );
        assert_eq!(stale_grants, (false, false));
        let stale_msg = stale_res.unwrap_err().to_string();
        assert!(stale_msg.contains("does not match"));
        assert!(stale_msg.contains("Re-stage or reinstall"));

        // OC-18: Untrusted explicit path fails closed without invoking the daemon probe.
        let untrusted = p("evil").join(HELPER_APP_NAME);
        write_bundle(&untrusted, true);
        let (bad_res, bad_grants) = probe_then_resolve(
            |_| panic!("probe must not run for an untrusted explicit path"),
            || {
                resolve_helper_bundle_with_diagnostics_from(
                    Some(&applications),
                    Some(&s(&untrusted)),
                    None,
                    None,
                    None,
                    Some(&exe),
                )
            },
        );
        assert_eq!(bad_res, Err(HelperBundleError::UntrustedExplicitPath));
        assert_eq!(bad_grants, (false, false));

        // OC-18: Missing embedded helper in packaged app surfaces MissingEmbeddedHelper.
        std::fs::remove_dir_all(&bundled).unwrap();
        let missing_embedded = resolve_helper_bundle_with_diagnostics_from(
            Some(&applications),
            None,
            None,
            None,
            None,
            Some(&exe),
        );
        assert_eq!(
            missing_embedded,
            Err(HelperBundleError::MissingEmbeddedHelper)
        );
        assert!(
            missing_embedded
                .unwrap_err()
                .to_string()
                .contains("embedded")
        );
    }
}
