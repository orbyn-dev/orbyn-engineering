//! Finds which installer provably owns an engine binary. Ownership comes from
//! the resolved path together with the installer's own answer about where it
//! installs. Anything less stays `Unknown`, which means manual instructions.

use std::path::{Path, PathBuf};
use std::time::Duration;

use orbyn_contracts::InstallerKind;

use super::probe::{capture, real_path};
use crate::agents::driver::{EngineProbe, UpdatePlan};
use crate::host::process::resolve;

pub mod ownership;
#[cfg(test)]
mod provider_tests;
pub mod providers;
pub mod providers_extra;

pub use ownership::{LatestVersionSource, ResolvedMaintenance};
pub use providers::resolve_provider;

const ROOT_TIMEOUT: Duration = Duration::from_secs(5);

/// How one engine is packaged.
pub struct PackageSpec {
    pub npm_package: &'static str,
    pub brew_names: &'static [&'static str],
    pub winget_ids: &'static [&'static str],
    /// True when the given normalized path belongs to the engine's own updater.
    pub native_owner: fn(&str) -> bool,
}

pub const CLAUDE: PackageSpec = PackageSpec {
    npm_package: "@anthropic-ai/claude-code",
    brew_names: &["claude-code"],
    winget_ids: &["Anthropic.ClaudeCode"],
    native_owner: |path| {
        path.ends_with("/.local/bin/claude.exe")
            || path.contains("/.local/share/claude/")
            || path.contains("/claude/versions/")
    },
};

pub const CODEX: PackageSpec = PackageSpec {
    npm_package: "@openai/codex",
    brew_names: &["codex"],
    winget_ids: &["OpenAI.Codex"],
    native_owner: |path| path.contains("/packages/standalone/"),
};

/// Install locations reported by the tools themselves. `None` means the tool is
/// absent or did not answer, so it cannot be proven the owner.
#[derive(Debug, Default)]
pub struct InstallRoots {
    pub npm: Option<String>,
    pub pnpm: Option<String>,
    pub bun: Option<String>,
    pub brew: Option<String>,
    pub local_app_data: Option<String>,
    /// Volta's home, set only when its package image for this engine exists, since
    /// its bin links name the shim and not the package.
    pub volta: Option<String>,
}

fn normalize(path: &str) -> String {
    let unified = path.replace('\\', "/");
    if cfg!(windows) {
        unified.to_lowercase()
    } else {
        unified
    }
}

fn under(path: &str, root: Option<&str>) -> bool {
    root.is_some_and(|root| {
        let root = normalize(root);
        path.starts_with(&format!("{}/", root.trim_end_matches('/')))
    })
}

/// The Nix store is read-only, so no updater can replace a CLI that lives there.
pub fn is_nix_store_path(path: &str) -> bool {
    normalize(path).starts_with("/nix/store/")
}

/// Decides ownership from the binary's real path. Pure, so every installer is
/// testable on every OS.
pub fn plan_from_paths(
    real: &Path,
    command: &Path,
    spec: &PackageSpec,
    roots: &InstallRoots,
) -> (InstallerKind, Option<UpdatePlan>) {
    let path = normalize(&real.to_string_lossy());
    let command_norm = normalize(&command.to_string_lossy());
    if is_nix_store_path(&path) || is_nix_store_path(&command_norm) {
        return (InstallerKind::Unknown, None);
    }
    let package = format!("/{}/", spec.npm_package);

    if let Some(name) = brew_package(&path, spec)
        && under(&path, roots.brew.as_deref())
    {
        let mut args = vec!["upgrade".to_owned()];
        if path.to_lowercase().contains("/caskroom/") {
            args.push("--cask".to_owned());
        }
        args.push(name);
        return (
            InstallerKind::Homebrew,
            Some(UpdatePlan {
                installer: InstallerKind::Homebrew,
                program: "brew".into(),
                args,
                lock_key: "homebrew".into(),
            }),
        );
    }
    if is_vite_plus_shim(&path) || is_vite_plus_shim(&normalize(&command.to_string_lossy())) {
        return package_plan(
            InstallerKind::VitePlus,
            "vp",
            &["i", "-g", spec.npm_package],
        );
    }
    if roots.volta.is_some() {
        let latest = format!("{}@latest", spec.npm_package);
        return package_plan(InstallerKind::Volta, "volta", &["install", &latest]);
    }
    if is_yarn_global(&path) && path.contains(&package) {
        let latest = format!("{}@latest", spec.npm_package);
        return package_plan(InstallerKind::Yarn, "yarn", &["global", "add", &latest]);
    }
    if path.contains(&package) {
        let latest = format!("{}@latest", spec.npm_package);
        if under(&path, roots.bun.as_deref()) {
            return package_plan(InstallerKind::Bun, "bun", &["add", "-g", &latest]);
        }
        if under(&path, roots.pnpm.as_deref()) {
            return package_plan(InstallerKind::Pnpm, "pnpm", &["add", "-g", &latest]);
        }
        if under(&path, roots.npm.as_deref()) {
            return package_plan(InstallerKind::Npm, "npm", &["install", "-g", &latest]);
        }
    }
    if let Some(root) = roots.local_app_data.as_deref() {
        let packages = format!(
            "{}/microsoft/winget/packages/",
            normalize(root).trim_end_matches('/').to_lowercase()
        );
        if path.to_lowercase().starts_with(&packages)
            && let Some(id) = spec
                .winget_ids
                .iter()
                .find(|id| path.to_lowercase()[packages.len()..].starts_with(&id.to_lowercase()))
        {
            return package_plan(
                InstallerKind::Winget,
                "winget",
                &["upgrade", "--id", id, "--exact"],
            );
        }
    }
    if (spec.native_owner)(&path) || (spec.native_owner)(&normalize(&command.to_string_lossy())) {
        return (
            InstallerKind::SelfManaged,
            Some(UpdatePlan {
                installer: InstallerKind::SelfManaged,
                program: command.to_string_lossy().into_owned(),
                args: vec!["update".into()],
                lock_key: format!("native:{}", command.display()),
            }),
        );
    }
    (InstallerKind::Unknown, None)
}

/// Vite+ keeps its command shims in `<home>/bin`: `~/.vite-plus`, the XDG data
/// directory, or the local app-data folder on Windows.
fn is_vite_plus_shim(path: &str) -> bool {
    let path = path.to_lowercase();
    [
        "/.vite-plus/bin/",
        "/.local/share/vite-plus/bin/",
        "/appdata/local/vite-plus/bin/",
    ]
    .iter()
    .any(|marker| path.contains(marker))
}

/// Yarn classic installs globals under its `global` folder, beside or inside `data`.
fn is_yarn_global(path: &str) -> bool {
    let path = path.to_lowercase();
    path.contains("/yarn/global/node_modules/") || path.contains("/yarn/data/global/node_modules/")
}

/// Compares in lowercase, as `normalize` leaves a path on Windows.
fn brew_package(path: &str, spec: &PackageSpec) -> Option<String> {
    let path = path.to_lowercase();
    let rest = path
        .split_once("/cellar/")
        .or_else(|| path.split_once("/caskroom/"))?
        .1;
    let name = rest.split('/').next()?;
    spec.brew_names
        .iter()
        .find(|known| **known == name)
        .map(|known| (*known).to_owned())
}

fn package_plan(
    installer: InstallerKind,
    program: &str,
    args: &[&str],
) -> (InstallerKind, Option<UpdatePlan>) {
    (
        installer,
        Some(UpdatePlan {
            installer,
            program: program.to_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            lock_key: program.to_owned(),
        }),
    )
}

/// The same plan, asking for one exact version, when the owning installer can
/// install one. Homebrew and an engine's own updater only move to the newest
/// release, so they give `None` and the caller falls back to manual instructions.
pub fn pinned(plan: &UpdatePlan, version: &str) -> Option<UpdatePlan> {
    let plain = version.chars().next()?.is_ascii_digit()
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'));
    if !plain {
        return None;
    }
    match plan.installer {
        InstallerKind::Npm
        | InstallerKind::Pnpm
        | InstallerKind::Bun
        | InstallerKind::Yarn
        | InstallerKind::Volta
        | InstallerKind::VitePlus => {
            let package = plan.args.last()?.strip_suffix("@latest")?;
            let mut args = plan.args.clone();
            *args.last_mut()? = format!("{package}@{version}");
            Some(UpdatePlan {
                args,
                ..plan.clone()
            })
        }
        InstallerKind::Winget => {
            let at = plan.args.iter().position(|arg| arg == "--exact")?;
            let mut args = plan.args.clone();
            args.splice(at..at, ["--version".to_owned(), version.to_owned()]);
            Some(UpdatePlan {
                args,
                ..plan.clone()
            })
        }
        _ => None,
    }
}

async fn tool_answer(program: &str, args: &[&str]) -> Option<String> {
    let command = resolve(program)?;
    let output = capture(&command, args, ROOT_TIMEOUT).await?;
    let answer = output.stdout.trim();
    (output.status == 0 && !answer.is_empty()).then(|| answer.to_owned())
}

/// Asks only the tools the path hints at, so a probe does not spawn every
/// package manager on the machine.
async fn install_roots(path: &str) -> InstallRoots {
    let mut roots = InstallRoots {
        local_app_data: std::env::var("LOCALAPPDATA").ok(),
        ..InstallRoots::default()
    };
    if path.contains("/node_modules/") {
        roots.npm = tool_answer("npm", &["root", "-g"]).await;
        if path.contains("/pnpm/") {
            roots.pnpm = tool_answer("pnpm", &["root", "-g"]).await;
        }
        if path.contains("/.bun/") {
            roots.bun = home_dir().map(|home| {
                home.join(".bun/install/global/node_modules")
                    .to_string_lossy()
                    .into_owned()
            });
        }
    }
    if path.contains("/Cellar/") || path.contains("/Caskroom/") {
        roots.brew = tool_answer("brew", &["--prefix"]).await;
    }
    roots
}

/// Volta's home when the command is its shim and its package image holds the engine.
fn volta_home(real: &Path, command: &Path, spec: &PackageSpec) -> Option<String> {
    let name = real.file_stem()?.to_string_lossy().to_lowercase();
    if name != "volta-shim" {
        return None;
    }
    let home = command.parent()?.parent()?;
    let image = spec.npm_package.split('/').fold(
        home.join("tools").join("image").join("packages"),
        |dir, part| dir.join(part),
    );
    image.is_dir().then(|| home.to_string_lossy().into_owned())
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

pub async fn plan_update(probe: &EngineProbe, spec: &PackageSpec) -> Option<UpdatePlan> {
    detect(probe, spec).await.1
}

pub async fn detect(
    probe: &EngineProbe,
    spec: &PackageSpec,
) -> (InstallerKind, Option<UpdatePlan>) {
    let Some(command) = &probe.path else {
        return (InstallerKind::Unknown, None);
    };
    let real = real_path(command);
    let mut roots = install_roots(&normalize(&real.to_string_lossy())).await;
    roots.volta = volta_home(&real, command, spec);
    plan_from_paths(&real, command, spec, &roots)
}

#[cfg(test)]
mod tests;
