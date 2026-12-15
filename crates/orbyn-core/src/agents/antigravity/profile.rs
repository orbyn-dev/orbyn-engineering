//! Isolated per-instance Antigravity profile directory, settings, and clean spawn environment.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::credentials::SpawnSecret;
use crate::error::{CoreError, Result};

pub const DEFAULT_INSTANCE_ID: &str = "antigravity";
pub const ACP_APP_DATA_DIR: &str = "antigravity-acp";
pub const DEFAULT_SSH_CONNECTION: &str = "127.0.0.1 0 127.0.0.1 0";

/// All 18 ambient environment variables stripped before spawning Antigravity so host/user
/// Google/Gemini/Vertex/Electron state never leaks into an isolated profile.
pub const REMOVED_ENV_KEYS: &[&str; 18] = &[
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "GOOGLE_APPLICATION_CREDENTIALS",
    "GOOGLE_CLOUD_PROJECT",
    "GOOGLE_CLOUD_LOCATION",
    "GOOGLE_CLOUD_QUOTA_PROJECT",
    "GOOGLE_GENAI_USE_VERTEXAI",
    "GCLOUD_PROJECT",
    "CLOUDSDK_CORE_PROJECT",
    "AGY_ACP_CCPA_PROJECT",
    "AGY_ACP_ENABLE_OAUTH",
    "GEMINI_HOME",
    "AGY_ACP_FORCE_FILE_STORAGE",
    "AGY_CLI_DISABLE_AUTO_UPDATE",
    "BROWSER",
    "PYTHONUNBUFFERED",
    "ELECTRON_RUN_AS_NODE",
    "CHROME_CRASHPAD_PIPE_NAME",
];

const LINUX_CA_CANDIDATES: &[&str] = &[
    "/etc/ssl/certs/ca-bundle.crt",
    "/etc/ssl/certs/ca-certificates.crt",
    "/etc/pki/tls/certs/ca-bundle.crt",
    "/etc/ssl/cert.pem",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AntigravityAuthMethod {
    #[default]
    OauthPersonal,
    OauthBusiness,
    GeminiApiKey,
    AgentPlatform,
}

impl AntigravityAuthMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OauthPersonal => "oauth-personal",
            Self::OauthBusiness => "oauth-business",
            Self::GeminiApiKey => "gemini-api-key",
            Self::AgentPlatform => "agent-platform",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "oauth-personal" => Some(Self::OauthPersonal),
            "oauth-business" => Some(Self::OauthBusiness),
            "gemini-api-key" => Some(Self::GeminiApiKey),
            "agent-platform" => Some(Self::AgentPlatform),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::OauthPersonal => "Google account",
            Self::OauthBusiness => "Gemini Enterprise",
            Self::GeminiApiKey => "Gemini API key",
            Self::AgentPlatform => "Agent Platform",
        }
    }

    pub fn uses_browser(self) -> bool {
        matches!(self, Self::OauthPersonal | Self::OauthBusiness)
    }

    /// Keychain entry id in `crate::credentials::ENGINES`, if this method uses one.
    pub fn credential_engine(self) -> Option<&'static str> {
        match self {
            Self::GeminiApiKey => Some("antigravity-gemini"),
            Self::AgentPlatform => Some("antigravity-vertex"),
            Self::OauthPersonal | Self::OauthBusiness => None,
        }
    }
}

/// Non-secret authentication configuration for an Antigravity instance.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AntigravityAuthConfig {
    pub auth_method: AntigravityAuthMethod,
    #[serde(default)]
    pub gcp_project: String,
    #[serde(default)]
    pub gcp_location: String,
}

impl AntigravityAuthConfig {
    pub fn personal() -> Self {
        Self::default()
    }

    /// Validates configuration completeness without ever holding or inspecting raw secret text.
    pub fn validate(&self, has_saved_key: bool) -> Result<()> {
        let has_gcp = !self.gcp_project.trim().is_empty() && !self.gcp_location.trim().is_empty();
        match self.auth_method {
            AntigravityAuthMethod::OauthPersonal => Ok(()),
            AntigravityAuthMethod::OauthBusiness => {
                if has_gcp {
                    Ok(())
                } else {
                    Err(CoreError::Invalid(
                        "Gemini Enterprise needs a GCP project and location in the Antigravity provider settings.".into(),
                    ))
                }
            }
            AntigravityAuthMethod::GeminiApiKey => {
                if has_saved_key {
                    Ok(())
                } else {
                    Err(CoreError::Invalid(
                        "Save a Gemini API key in the Antigravity provider settings.".into(),
                    ))
                }
            }
            AntigravityAuthMethod::AgentPlatform => {
                if has_saved_key || has_gcp {
                    Ok(())
                } else {
                    Err(CoreError::Invalid(
                        "Agent Platform needs an API key, or a GCP project and location, in the Antigravity provider settings.".into(),
                    ))
                }
            }
        }
    }

    /// Serializes `<profile>/antigravity-acp/settings.json`. Never contains any credential.
    pub fn settings_json(&self) -> Result<String> {
        #[derive(Serialize)]
        struct AuthSection<'a> {
            #[serde(rename = "type")]
            kind: &'a str,
        }
        #[derive(Serialize)]
        struct GcpSection<'a> {
            #[serde(skip_serializing_if = "Option::is_none")]
            project: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            location: Option<&'a str>,
        }
        #[derive(Serialize)]
        struct SettingsFile<'a> {
            auth: AuthSection<'a>,
            #[serde(skip_serializing_if = "Option::is_none")]
            gcp: Option<GcpSection<'a>>,
        }

        let project = non_empty_trimmed(&self.gcp_project);
        let location = non_empty_trimmed(&self.gcp_location);
        let gcp = if project.is_some() || location.is_some() {
            Some(GcpSection { project, location })
        } else {
            None
        };
        let payload = SettingsFile {
            auth: AuthSection {
                kind: self.auth_method.as_str(),
            },
            gcp,
        };
        let mut json = serde_json::to_string_pretty(&payload)
            .map_err(|err| CoreError::Internal(format!("serialize antigravity settings: {err}")))?;
        json.push('\n');
        Ok(json)
    }
}

fn non_empty_trimmed(value: &str) -> Option<&str> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then_some(trimmed)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AntigravityInstanceDirs {
    pub profile: PathBuf,
    pub acp_dir: PathBuf,
    pub settings_path: PathBuf,
    pub token_path: PathBuf,
    pub runtime_temp: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AntigravityProfile {
    pub gemini_home: PathBuf,
    pub acp_dir: PathBuf,
    pub settings_path: PathBuf,
    pub token_path: PathBuf,
    pub ca_bundle_path: Option<PathBuf>,
}

/// Hashes `instance_id` with SHA-256 so case-only differences stay separate on case-insensitive filesystems.
pub fn resolve_instance_dirs(data_dir: &Path, instance_id: &str) -> AntigravityInstanceDirs {
    let effective = if instance_id.trim().is_empty() {
        DEFAULT_INSTANCE_ID
    } else {
        instance_id
    };
    let digest = Sha256::digest(effective.as_bytes());
    let key = crate::util::hex(&digest);
    let profile = data_dir.join("providers").join("antigravity").join(&key);
    let acp_dir = profile.join(ACP_APP_DATA_DIR);
    let settings_path = acp_dir.join("settings.json");
    let token_path = acp_dir.join("acp_token.json");
    let runtime_temp = data_dir.join("antigravity-tmp").join(&key[..12]);
    AntigravityInstanceDirs {
        profile,
        acp_dir,
        settings_path,
        token_path,
        runtime_temp,
    }
}

/// Creates the `0o700` isolated profile directory and writes non-secret `settings.json`.
pub fn prepare_profile(
    data_dir: &Path,
    instance_id: &str,
    config: &AntigravityAuthConfig,
) -> Result<AntigravityProfile> {
    let dirs = resolve_instance_dirs(data_dir, instance_id);
    prepare_profile_at(&dirs, config, resolve_ca_bundle())
}

pub(crate) fn prepare_profile_at(
    dirs: &AntigravityInstanceDirs,
    config: &AntigravityAuthConfig,
    ca_bundle_path: Option<PathBuf>,
) -> Result<AntigravityProfile> {
    for dir in [&dirs.profile, &dirs.acp_dir] {
        std::fs::create_dir_all(dir)?;
        set_dir_owner_only(dir)?;
    }
    let settings = config.settings_json()?;
    crate::util::write_private_atomic(&dirs.settings_path, settings.as_bytes())?;
    link_user_gemini_config(&dirs.profile);
    Ok(AntigravityProfile {
        gemini_home: dirs.profile.clone(),
        acp_dir: dirs.acp_dir.clone(),
        settings_path: dirs.settings_path.clone(),
        token_path: dirs.token_path.clone(),
        ca_bundle_path,
    })
}

pub fn set_dir_owner_only(dir: &Path) -> Result<()> {
    set_unix_mode(dir, 0o700)
}

pub(crate) fn set_unix_mode(path: &Path, mode: u32) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
    Ok(())
}

pub(crate) fn is_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

pub(crate) fn unlock_tree(dir: &Path) {
    #[cfg(unix)]
    {
        if is_symlink(dir) || !dir.is_dir() {
            return;
        }
        let _ = set_unix_mode(dir, 0o700);
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() && !is_symlink(&path) {
                    unlock_tree(&path);
                } else if !is_symlink(&path) {
                    let _ = set_unix_mode(&path, 0o600);
                }
            }
        }
    }
    #[cfg(not(unix))]
    let _ = dir;
}

pub(crate) struct ScopedDir(pub(crate) PathBuf);

impl ScopedDir {
    pub(crate) fn create_in(parent: &Path, prefix: &str) -> Result<Self> {
        let path = parent.join(format!("{prefix}{}", crate::util::new_id()));
        std::fs::create_dir_all(&path)?;
        set_dir_owner_only(&path)?;
        Ok(Self(path))
    }
}

impl Drop for ScopedDir {
    fn drop(&mut self) {
        unlock_tree(&self.0);
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Returns `true` when `acp_token.json` exists in the isolated profile and is non-empty.
pub fn has_saved_token_file(profile: &AntigravityProfile) -> bool {
    std::fs::metadata(&profile.token_path).is_ok_and(|meta| meta.is_file() && meta.len() > 0)
}

/// Resolves the Linux CA bundle fallback when `SSL_CERT_FILE` / `SSL_CERT_DIR` are unset.
pub fn resolve_ca_bundle() -> Option<PathBuf> {
    let nix = std::env::var_os("NIX_SSL_CERT_FILE").map(PathBuf::from);
    resolve_ca_bundle_for(cfg!(target_os = "linux"), nix.as_deref(), |p| p.is_file())
}

pub(crate) fn resolve_ca_bundle_for(
    is_linux: bool,
    nix_ssl_cert_file: Option<&Path>,
    exists: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    if !is_linux {
        return None;
    }
    if let Some(nix) = nix_ssl_cert_file
        && nix.is_absolute()
        && exists(nix)
    {
        return Some(nix.to_path_buf());
    }
    for candidate in LINUX_CA_CANDIDATES {
        let path = Path::new(candidate);
        if path.is_absolute() && exists(path) {
            return Some(path.to_path_buf());
        }
    }
    None
}

/// Builds the clean Antigravity spawn environment, stripping all 18 ambient keys and optionally
/// injecting one keychain secret (`GEMINI_API_KEY` or `GOOGLE_API_KEY`).
pub fn build_spawn_env(
    profile: &AntigravityProfile,
    base_env: &[(String, String)],
    auth_method: AntigravityAuthMethod,
    spawn_secret: Option<&SpawnSecret>,
) -> Vec<(String, String)> {
    let mut env: BTreeMap<String, String> = BTreeMap::new();
    let mut has_ssl_cert_file = false;
    let mut has_ssl_cert_dir = false;
    let mut existing_ssh: Option<String> = None;

    for (key, value) in base_env {
        let upper = key.to_ascii_uppercase();
        if upper == "SSL_CERT_FILE" {
            has_ssl_cert_file = true;
        } else if upper == "SSL_CERT_DIR" {
            has_ssl_cert_dir = true;
        } else if upper == "SSH_CONNECTION" && !value.is_empty() {
            existing_ssh = Some(value.clone());
        }
        if !is_removed_env_key(&upper) {
            env.insert(key.clone(), value.clone());
        }
    }

    if let Some(secret) = spawn_secret {
        let allowed = matches!(
            (auth_method, secret.env),
            (AntigravityAuthMethod::GeminiApiKey, "GEMINI_API_KEY")
                | (AntigravityAuthMethod::AgentPlatform, "GOOGLE_API_KEY")
        );
        if allowed {
            env.insert(secret.env.to_owned(), secret.expose().to_owned());
        }
    }

    if !has_ssl_cert_file
        && !has_ssl_cert_dir
        && let Some(ca) = &profile.ca_bundle_path
    {
        env.insert("SSL_CERT_FILE".into(), ca.to_string_lossy().into_owned());
    }

    if auth_method == AntigravityAuthMethod::OauthPersonal {
        env.insert(
            "SSH_CONNECTION".into(),
            existing_ssh.unwrap_or_else(|| DEFAULT_SSH_CONNECTION.to_owned()),
        );
    }

    env.insert(
        "GEMINI_HOME".into(),
        profile.gemini_home.to_string_lossy().into_owned(),
    );
    env.insert("AGY_ACP_FORCE_FILE_STORAGE".into(), "1".into());
    env.insert("AGY_CLI_DISABLE_AUTO_UPDATE".into(), "true".into());
    env.insert("PYTHONUNBUFFERED".into(), "1".into());
    env.insert("ELECTRON_RUN_AS_NODE".into(), "1".into());

    env.into_iter().collect()
}

pub fn is_removed_env_key(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    REMOVED_ENV_KEYS.contains(&upper.as_str())
}

/// Builds the ACP spawn arguments for an Antigravity CLI binary.
pub fn build_acp_args(gemini_home: &Path, log_file: Option<&Path>) -> Vec<String> {
    let mut args = vec![
        "acp".to_owned(),
        "--gemini-dir".to_owned(),
        gemini_home.to_string_lossy().into_owned(),
        "--app-data-dir".to_owned(),
        ACP_APP_DATA_DIR.to_owned(),
    ];
    if let Some(log) = log_file {
        args.push("--log-file".to_owned());
        args.push(log.to_string_lossy().into_owned());
    }
    args
}

/// Best-effort links user skills/rules/MCP config from `~/.gemini` into the isolated profile.
fn link_user_gemini_config(profile_dir: &Path) {
    let Some(home) = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
    else {
        return;
    };
    let user_gemini = home.join(".gemini");
    if !user_gemini.is_dir() {
        return;
    }
    let dir_links = [
        ("skills", false),
        ("config/skills", false),
        ("config/rules", false),
    ];
    for (rel, _) in dir_links {
        link_entry(&profile_dir.join(rel), &user_gemini.join(rel), true);
    }
    #[cfg(unix)]
    for rel in [
        "AGENTS.md",
        "GEMINI.md",
        "config/skills.json",
        "config/mcp_config.json",
    ] {
        link_entry(&profile_dir.join(rel), &user_gemini.join(rel), false);
    }
}

fn link_entry(link: &Path, target: &Path, is_dir: bool) {
    let exists = if is_dir {
        target.is_dir()
    } else {
        target.is_file()
    };
    if !exists {
        if link
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_symlink())
        {
            let _ = std::fs::remove_file(link);
        }
        return;
    }
    if let Ok(existing) = std::fs::read_link(link)
        && existing == target
    {
        return;
    }
    if let Some(parent) = link.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    #[cfg(unix)]
    {
        if link.symlink_metadata().is_ok() {
            return;
        }
        let _ = std::os::unix::fs::symlink(target, link);
    }
    #[cfg(windows)]
    {
        if !is_dir && !link.exists() {
            let _ = std::fs::copy(target, link);
        }
    }
}
