use std::path::{Path, PathBuf};

/// What the search is built from, so both platforms' rules run under test anywhere.
#[derive(Debug, Default)]
pub struct Install {
    pub home: Option<PathBuf>,
    pub app_data: Option<PathBuf>,
    pub local_app_data: Option<PathBuf>,
    pub system_root: Option<PathBuf>,
    pub program_files: Option<PathBuf>,
    pub nvm_symlink: Option<PathBuf>,
    pub n_prefix: Option<PathBuf>,
    /// `prefix=` from the npm config, or `NPM_CONFIG_PREFIX`.
    pub npm_prefix: Option<PathBuf>,
    /// Installed node versions under nvm or `n`, each `.../bin`.
    pub node_versions: Vec<PathBuf>,
}

impl Install {
    pub(super) fn from_process() -> Self {
        let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
        let home = var("USERPROFILE")
            .filter(|_| cfg!(windows))
            .or_else(|| var("HOME"));
        let n_prefix = var("N_PREFIX");
        let mut node_versions = Vec::new();
        for root in [
            home.as_ref().map(|home| home.join(".nvm/versions/node")),
            Some(
                n_prefix
                    .clone()
                    .unwrap_or_else(|| "/usr/local".into())
                    .join("n/versions/node"),
            ),
        ]
        .into_iter()
        .flatten()
        {
            node_versions.extend(newest_version(&root).map(|dir| dir.join("bin")));
        }
        let npmrc = home
            .as_ref()
            .and_then(|home| std::fs::read_to_string(home.join(".npmrc")).ok());
        Self {
            npm_prefix: var("NPM_CONFIG_PREFIX")
                .or_else(|| npmrc.as_deref().and_then(npm_prefix).map(PathBuf::from)),
            app_data: var("APPDATA"),
            local_app_data: var("LOCALAPPDATA"),
            system_root: var("SystemRoot"),
            program_files: var("ProgramFiles"),
            nvm_symlink: var("NVM_SYMLINK"),
            n_prefix,
            node_versions,
            home,
        }
    }
}

/// The highest `vN.N.N` folder, by number rather than by name.
pub(super) fn newest_version(root: &Path) -> Option<PathBuf> {
    let parse = |name: &str| -> Option<Vec<u64>> {
        name.trim_start_matches('v')
            .split('.')
            .map(|part| part.parse().ok())
            .collect()
    };
    std::fs::read_dir(root)
        .ok()?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            Some((parse(&entry.file_name().to_string_lossy())?, entry.path()))
        })
        .max_by(|left, right| left.0.cmp(&right.0))
        .map(|(_, path)| path)
}

/// The `prefix` line of an `.npmrc`. A value with a variable in it is left alone,
/// because expanding it is npm's business.
pub fn npm_prefix(text: &str) -> Option<&str> {
    text.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        let value = value.trim().trim_matches('"');
        (key.trim() == "prefix" && !value.is_empty() && !value.contains('$')).then_some(value)
    })
}

/// Folders where tools are usually installed, most likely first.
pub fn tool_dirs(install: &Install, windows: bool) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let in_home = |paths: &[&str], dirs: &mut Vec<PathBuf>| {
        if let Some(home) = &install.home {
            dirs.extend(paths.iter().map(|path| home.join(path)));
        }
    };
    if windows {
        dirs.extend(install.app_data.iter().map(|dir| dir.join("npm")));
        if let Some(local) = &install.local_app_data {
            dirs.push(local.join("pnpm"));
            dirs.push(local.join("Volta").join("bin"));
            dirs.push(local.join("fnm_multishells"));
            dirs.push(local.join("Programs").join("nodejs"));
            dirs.push(
                local
                    .join("Programs")
                    .join("OpenAI")
                    .join("Codex")
                    .join("bin"),
            );
            dirs.push(local.join("agy").join("bin"));
        }
        dirs.extend(install.nvm_symlink.iter().cloned());
        dirs.extend(install.program_files.iter().map(|dir| dir.join("nodejs")));
        dirs.extend(
            install
                .program_files
                .iter()
                .map(|dir| dir.join("Git").join("cmd")),
        );
        in_home(
            &[
                ".cargo/bin",
                ".bun/bin",
                ".local/bin",
                ".opencode/bin",
                ".kiro/bin",
                ".mise/shims",
                ".orbyn/runtimes/bin",
            ],
            &mut dirs,
        );
        dirs.extend(install.npm_prefix.iter().cloned());
        if let Some(root) = &install.system_root {
            dirs.push(root.join("System32").join("WindowsPowerShell").join("v1.0"));
        }
        return dirs;
    }
    dirs.extend(
        [
            "/opt/homebrew/bin",
            "/opt/homebrew/sbin",
            "/usr/local/bin",
            "/home/linuxbrew/.linuxbrew/bin",
        ]
        .map(PathBuf::from),
    );
    in_home(
        &[
            ".local/bin",
            ".cargo/bin",
            ".bun/bin",
            ".volta/bin",
            ".asdf/shims",
            ".local/share/mise/shims",
            ".mise/shims",
            ".npm-global/bin",
            "Library/pnpm",
            ".local/share/pnpm",
            ".fnm/aliases/default/bin",
            ".local/share/fnm/aliases/default/bin",
            "Library/Application Support/fnm/aliases/default/bin",
            ".opencode/bin",
            ".antigravity/antigravity/bin",
            ".agy/bin",
            ".kiro/bin",
            ".fx/bin",
            ".grok/bin",
            ".orbyn/runtimes/bin",
        ],
        &mut dirs,
    );
    dirs.extend(install.npm_prefix.iter().map(|prefix| prefix.join("bin")));
    dirs.extend(install.n_prefix.iter().map(|prefix| prefix.join("bin")));
    dirs.extend(install.node_versions.iter().cloned());
    dirs
}
