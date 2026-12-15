//! Live quota probing for Antigravity via `agy usage --json`.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::Duration;

use orbyn_contracts::{EngineLimits, LimitWindow};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::watch;
use tokio::time::Instant;

use crate::error::{CoreError, Result};
use crate::util::{new_id, now, sha256_hex};

pub(super) const THROTTLE_DURATION: Duration = Duration::from_millis(300_000);
const PROBE_TIMEOUT: Duration = Duration::from_secs(30);
const VERSION_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_STDOUT_BYTES: u64 = 256 * 1024;
const MAX_STDERR_BYTES: u64 = 16 * 1024;

const MIN_USAGE_VERSION: (u64, u64, u64) = (1, 5, 22);
const LEGACY_TOKEN: &str = "antigravity-oauth-token";
const UNIFIED_TOKEN: &str = "antigravity-oauth-token-unified";
const UNIFIED_MARKER: &str = "antigravity-oauth-token-unified-session";

const UPDATE_MESSAGE: &str = "Update Antigravity to 1.5.22 or newer to see limits.";
const SIGN_IN_MESSAGE: &str = "Sign in with Google to see Antigravity limits.";
const FAILED_MESSAGE: &str = "Could not read Antigravity limits. Refresh provider status to retry.";
const FENCE_MESSAGE: &str =
    "The engine's limits changed while they were being read. Read them again.";

const REMOVED_ENV_KEYS: &[&str] = &[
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

#[derive(Clone)]
struct CachedLimits {
    at: Instant,
    generation: u64,
    epoch: u64,
    limits: EngineLimits,
}

#[derive(Clone)]
enum CoalescedResult {
    Ok(EngineLimits),
    Unsupported(String),
    Unavailable(String),
}

impl CoalescedResult {
    fn into_result(self) -> Result<EngineLimits> {
        match self {
            Self::Ok(limits) => Ok(limits),
            Self::Unsupported(msg) => Err(CoreError::Unsupported(msg)),
            Self::Unavailable(msg) => Err(CoreError::EngineUnavailable(msg)),
        }
    }
}

struct InflightProbe {
    generation: u64,
    epoch: u64,
    rx: watch::Receiver<Option<CoalescedResult>>,
}

#[derive(Default)]
pub(super) struct AntigravityLimitsCache {
    inner: Mutex<CacheState>,
}

#[derive(Default)]
struct CacheState {
    cached: HashMap<String, CachedLimits>,
    inflight: HashMap<String, InflightProbe>,
}

impl AntigravityLimitsCache {
    pub(super) fn forget(&self) {
        let mut state = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.cached.clear();
        state.inflight.clear();
    }

    #[cfg(test)]
    pub(super) fn rewind_for_test(&self, id: &str, by: Duration) {
        let mut state = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(entry) = state.cached.get_mut(id) {
            entry.at = entry.at.checked_sub(by).unwrap_or_else(Instant::now);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn read(
        &self,
        id: &str,
        driver_path: Option<PathBuf>,
        data_dir: &Path,
        generation: u64,
        epoch: u64,
        force: bool,
        current_generation: impl Fn() -> u64,
        current_epoch: impl Fn() -> u64,
    ) -> Result<EngineLimits> {
        enum NextStep {
            Cached(EngineLimits),
            Wait(watch::Receiver<Option<CoalescedResult>>),
            Probe(watch::Sender<Option<CoalescedResult>>),
        }

        let step = {
            let mut state = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !force
                && let Some(entry) = state.cached.get(id)
                && entry.generation == generation
                && entry.epoch == epoch
                && Instant::now().saturating_duration_since(entry.at) < THROTTLE_DURATION
            {
                NextStep::Cached(entry.limits.clone())
            } else if let Some(flight) = state.inflight.get(id)
                && flight.generation == generation
                && flight.epoch == epoch
            {
                NextStep::Wait(flight.rx.clone())
            } else {
                let (tx, rx) = watch::channel(None);
                state.inflight.insert(
                    id.to_owned(),
                    InflightProbe {
                        generation,
                        epoch,
                        rx,
                    },
                );
                NextStep::Probe(tx)
            }
        };

        let mut rx = match step {
            NextStep::Cached(limits) => return Ok(limits),
            NextStep::Wait(rx) => rx,
            NextStep::Probe(tx) => {
                let probe_result = probe_antigravity_limits(id, driver_path, data_dir).await;
                let coalesced = match &probe_result {
                    Ok(limits) => CoalescedResult::Ok(limits.clone()),
                    Err(CoreError::Unsupported(msg)) => CoalescedResult::Unsupported(msg.clone()),
                    Err(error) => CoalescedResult::Unavailable(error.public_message()),
                };
                {
                    let mut state = self
                        .inner
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if state
                        .inflight
                        .get(id)
                        .is_some_and(|f| f.generation == generation && f.epoch == epoch)
                    {
                        state.inflight.remove(id);
                    }
                    if let Ok(limits) = &probe_result
                        && generation == current_generation()
                        && epoch == current_epoch()
                    {
                        state.cached.insert(
                            id.to_owned(),
                            CachedLimits {
                                at: Instant::now(),
                                generation,
                                epoch,
                                limits: limits.clone(),
                            },
                        );
                    }
                }
                let _ = tx.send(Some(coalesced));
                if generation != current_generation() || epoch != current_epoch() {
                    return Err(CoreError::EngineUnavailable(FENCE_MESSAGE.into()));
                }
                return probe_result;
            }
        };

        let answer = rx
            .wait_for(Option::is_some)
            .await
            .map_err(|_| CoreError::EngineUnavailable(FAILED_MESSAGE.into()))?
            .clone()
            .ok_or_else(|| CoreError::EngineUnavailable(FAILED_MESSAGE.into()))?;
        if generation != current_generation() || epoch != current_epoch() {
            return Err(CoreError::EngineUnavailable(FENCE_MESSAGE.into()));
        }
        answer.into_result()
    }
}

pub(super) fn has_managed_runtime(data_dir: &Path) -> bool {
    managed_agy_path(data_dir).is_some()
}

pub(super) fn managed_agy_path(data_dir: &Path) -> Option<PathBuf> {
    if let Ok(Some(exe)) = crate::agents::antigravity::runtime::resolve_managed(data_dir) {
        return Some(exe.executable_path);
    }
    let base = data_dir.join("tools").join("antigravity-acp");
    if !base.is_dir() {
        return None;
    }
    let names: &[&str] = if cfg!(windows) {
        &["agy.exe", "agy.cmd", "agy"]
    } else {
        &["agy"]
    };
    names
        .iter()
        .flat_map(|name| [base.join(name), base.join("bin").join(name)])
        .find(|path| path.is_file())
}

fn is_agy_cli(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    let stem = lower
        .strip_suffix(".exe")
        .or_else(|| lower.strip_suffix(".cmd"))
        .unwrap_or(&lower);
    stem == "agy"
}

fn resolve_agy_executable(driver_path: Option<PathBuf>, data_dir: &Path) -> Result<PathBuf> {
    if let Some(path) = driver_path {
        if is_agy_cli(&path) {
            return Ok(path);
        }
        return crate::host::process::resolve("agy")
            .map(|r| r.path)
            .or_else(|| managed_agy_path(data_dir))
            .ok_or_else(|| CoreError::Unsupported(UPDATE_MESSAGE.into()));
    }
    crate::host::process::resolve("agy")
        .map(|r| r.path)
        .or_else(|| managed_agy_path(data_dir))
        .ok_or_else(|| CoreError::Unsupported("Antigravity is not installed.".into()))
}

fn parse_semver_triplet(raw: &str) -> Option<(u64, u64, u64)> {
    let version = crate::agents::engines::probe::parse_version(raw)?;
    let mut parts = version.split(['-', '+']).next()?.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts
        .next()
        .and_then(|p| p.parse::<u64>().ok())
        .unwrap_or(0);
    Some((major, minor, patch))
}

struct UsageHomeGuard(PathBuf);

impl UsageHomeGuard {
    fn create() -> Result<Self> {
        let base = std::env::temp_dir().join(format!(
            "orbyn-agy-usage-{}-{}",
            std::process::id(),
            new_id()
        ));
        std::fs::create_dir_all(&base)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o700));
        }
        Ok(Self(base))
    }
}

impl Drop for UsageHomeGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn profile_acp_dir(data_dir: &Path, engine_id: &str) -> PathBuf {
    let key = sha256_hex(engine_id.as_bytes());
    data_dir
        .join("providers")
        .join("antigravity")
        .join(key)
        .join("antigravity-acp")
}

fn active_token_name(profile: &Path) -> Option<&'static str> {
    let val = std::env::var("AGY_UNIFIED_LOGIN").unwrap_or_default();
    let allow_unified = matches!(
        val.trim().to_ascii_lowercase().as_str(),
        "" | "1" | "true" | "on"
    );
    if allow_unified && profile.join(UNIFIED_MARKER).is_file() {
        return Some(UNIFIED_TOKEN);
    }
    profile.join(LEGACY_TOKEN).is_file().then_some(LEGACY_TOKEN)
}

fn file_fingerprint(path: &Path) -> Option<[u8; 32]> {
    let bytes = std::fs::read(path).ok()?;
    Some(Sha256::digest(&bytes).into())
}

#[cfg(target_os = "linux")]
fn linux_ca_bundle() -> Option<PathBuf> {
    if std::env::var_os("SSL_CERT_FILE").is_some() || std::env::var_os("SSL_CERT_DIR").is_some() {
        return None;
    }
    std::env::var_os("NIX_SSL_CERT_FILE")
        .map(PathBuf::from)
        .into_iter()
        .filter(|p| p.is_absolute())
        .chain([
            PathBuf::from("/etc/ssl/certs/ca-bundle.crt"),
            PathBuf::from("/etc/ssl/certs/ca-certificates.crt"),
            PathBuf::from("/etc/pki/tls/certs/ca-bundle.crt"),
            PathBuf::from("/etc/ssl/cert.pem"),
        ])
        .find(|p| p.is_file())
}

#[cfg(not(target_os = "linux"))]
fn linux_ca_bundle() -> Option<PathBuf> {
    None
}

async fn run_agy_command(
    executable: &Path,
    args: &[OsString],
    cwd: &Path,
    usage_home: Option<&Path>,
    timeout: Duration,
) -> std::result::Result<(i32, String, String), String> {
    let mut cmd = Command::new(executable);
    crate::host::child_env::for_tool(cmd.as_std_mut());
    for (key, _) in std::env::vars_os() {
        if REMOVED_ENV_KEYS.contains(&key.to_string_lossy().to_ascii_uppercase().as_str()) {
            cmd.env_remove(&key);
        }
    }
    for key in REMOVED_ENV_KEYS {
        cmd.env_remove(key);
    }
    if let Some(bundle) = linux_ca_bundle() {
        cmd.env("SSL_CERT_FILE", bundle);
    }
    if let Some(home) = usage_home {
        cmd.env("HOME", home)
            .env("USERPROFILE", home)
            .env("AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "1");
    }
    let ssh_conn = std::env::var_os("SSH_CONNECTION")
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| OsString::from("127.0.0.1 0 127.0.0.1 0"));
    cmd.env("SSH_CONNECTION", ssh_conn)
        .env("AGY_ACP_FORCE_FILE_STORAGE", "1")
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let stdout = child.stdout.take().ok_or("missing stdout")?;
    let stderr = child.stderr.take().ok_or("missing stderr")?;
    let read_fut = async {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let (mut lo, mut le) = (stdout.take(MAX_STDOUT_BYTES), stderr.take(MAX_STDERR_BYTES));
        let (r1, r2) = tokio::join!(lo.read_to_end(&mut out), le.read_to_end(&mut err));
        r1.map_err(|e| e.to_string())?;
        r2.map_err(|e| e.to_string())?;
        let status = child.wait().await.map_err(|e| e.to_string())?;
        Ok::<_, String>((
            status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out).into_owned(),
            String::from_utf8_lossy(&err).into_owned(),
        ))
    };
    tokio::time::timeout(timeout, read_fut)
        .await
        .map_err(|_| "Antigravity usage probe timed out.".to_owned())?
}

async fn probe_antigravity_limits(
    engine_id: &str,
    driver_path: Option<PathBuf>,
    data_dir: &Path,
) -> Result<EngineLimits> {
    let executable = resolve_agy_executable(driver_path, data_dir)?;
    if let Ok((0, out, _)) = run_agy_command(
        &executable,
        &[OsString::from("--version")],
        &std::env::temp_dir(),
        None,
        VERSION_TIMEOUT,
    )
    .await
        && let Some(version) = parse_semver_triplet(&out)
        && version < MIN_USAGE_VERSION
    {
        return Err(CoreError::Unsupported(UPDATE_MESSAGE.into()));
    }

    let profile = profile_acp_dir(data_dir, engine_id);
    for attempt in 0..2 {
        let token_name = active_token_name(&profile);
        if token_name == Some(UNIFIED_TOKEN) && !profile.join(UNIFIED_TOKEN).is_file() {
            return Err(CoreError::Unsupported(SIGN_IN_MESSAGE.into()));
        }
        let guard = UsageHomeGuard::create()?;
        let mut copied_fp = None;
        if let Some(name) = token_name {
            let cli_dir = guard.0.join(".gemini").join("antigravity-cli");
            std::fs::create_dir_all(&cli_dir)?;
            let dst = cli_dir.join(name);
            std::fs::copy(profile.join(name), &dst)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&cli_dir, std::fs::Permissions::from_mode(0o700));
                std::fs::set_permissions(&dst, std::fs::Permissions::from_mode(0o600))?;
            }
            if name == UNIFIED_TOKEN {
                std::fs::write(cli_dir.join(UNIFIED_MARKER), b"")?;
            }
            copied_fp = file_fingerprint(&dst);
        }
        let args = [
            OsString::from("--log-file"),
            guard.0.join("usage.log").into_os_string(),
            OsString::from("usage"),
            OsString::from("--json"),
        ];
        let (code, stdout, stderr) = run_agy_command(
            &executable,
            &args,
            &guard.0,
            token_name.map(|_| guard.0.as_path()),
            PROBE_TIMEOUT,
        )
        .await
        .map_err(|_| CoreError::EngineUnavailable(FAILED_MESSAGE.into()))?;

        let changed = active_token_name(&profile) != token_name
            || token_name.is_some_and(|n| file_fingerprint(&profile.join(n)) != copied_fp);
        if changed {
            if attempt == 0 {
                continue;
            }
            return Err(CoreError::EngineUnavailable(FAILED_MESSAGE.into()));
        }
        if code == 0 {
            return parse_usage_output(engine_id, &stdout);
        }
        if stderr.to_ascii_lowercase().contains("please sign in") {
            return Err(CoreError::Unsupported(SIGN_IN_MESSAGE.into()));
        }
        if stderr.contains("unexpected argument \"usage\"") {
            return Err(CoreError::Unsupported(UPDATE_MESSAGE.into()));
        }
        return Err(CoreError::EngineUnavailable(FAILED_MESSAGE.into()));
    }
    Err(CoreError::EngineUnavailable(FAILED_MESSAGE.into()))
}

#[derive(Deserialize)]
struct UsageOutput {
    status: String,
    command: UsageCommand,
}
#[derive(Deserialize)]
struct UsageCommand {
    name: String,
    data: UsageData,
}
#[derive(Deserialize)]
struct UsageData {
    groups: Vec<UsageGroup>,
}
#[derive(Deserialize)]
struct UsageGroup {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    buckets: Vec<UsageBucket>,
}
#[derive(Deserialize)]
struct UsageBucket {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    window: Option<String>,
    #[serde(default)]
    remaining_fraction: Option<f64>,
    #[serde(default)]
    reset_time: Option<String>,
}

pub(crate) fn parse_usage_output(engine_id: &str, stdout: &str) -> Result<EngineLimits> {
    let raw_json: Value = serde_json::from_str(stdout.trim())
        .map_err(|_| CoreError::EngineUnavailable(FAILED_MESSAGE.into()))?;
    let parsed: UsageOutput = serde_json::from_value(raw_json.clone())
        .map_err(|_| CoreError::EngineUnavailable(FAILED_MESSAGE.into()))?;
    if parsed.status != "SUCCESS" || parsed.command.name != "usage" {
        return Err(CoreError::EngineUnavailable(FAILED_MESSAGE.into()));
    }

    let mut windows = Vec::new();
    for group in parsed.command.data.groups {
        let group_name = group.name.as_deref().map(normalize_group_name);
        for bucket in group.buckets {
            let Some(fraction) = bucket.remaining_fraction.filter(|f| f.is_finite()) else {
                continue;
            };
            let family = group_name
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    if bucket.id.starts_with("gemini-") {
                        "Gemini"
                    } else if bucket.id.starts_with("3p-") {
                        "Claude and GPT"
                    } else {
                        "Antigravity"
                    }
                });
            let (kind, default_label, window_minutes) = match bucket.window.as_deref() {
                Some("5h") => (Some("session"), Some("Session"), Some(300)),
                Some("weekly") => (Some("weekly"), Some("Weekly"), Some(10_080)),
                _ => (None, None, None),
            };
            let label = match (kind, default_label) {
                (Some(_), Some(lbl)) if family.eq_ignore_ascii_case("gemini") => lbl.to_owned(),
                (Some(kw), _) => format!("{family} {kw}"),
                (None, _) => format!(
                    "{family} {}",
                    bucket
                        .name
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("quota")
                ),
            };
            windows.push(LimitWindow {
                id: bucket.id,
                label,
                used_percent: ((1.0 - fraction) * 100.0).clamp(0.0, 100.0),
                window_minutes,
                resets_at: bucket.reset_time.as_deref().and_then(parse_positive_reset),
            });
        }
    }
    if windows.is_empty() {
        return Err(CoreError::EngineUnavailable(
            "Antigravity did not return usable quota information.".into(),
        ));
    }
    windows.sort_by(|a, b| {
        let fam = |w: &LimitWindow| {
            if w.id.starts_with("gemini-") {
                0u8
            } else if w.id.starts_with("3p-") {
                1
            } else {
                2
            }
        };
        (fam(a), a.window_minutes.unwrap_or(u64::MAX))
            .cmp(&(fam(b), b.window_minutes.unwrap_or(u64::MAX)))
            .then_with(|| a.id.cmp(&b.id))
    });

    Ok(EngineLimits {
        engine: engine_id.to_owned(),
        checked_at: now(),
        limits: raw_json,
        windows,
        plan: None,
    })
}

fn normalize_group_name(raw: &str) -> String {
    let trimmed = raw.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "gemini models" => "Gemini".to_owned(),
        "claude and gpt models" => "Claude and GPT".to_owned(),
        _ => trimmed.to_owned(),
    }
}

fn parse_positive_reset(raw: &str) -> Option<String> {
    let dt =
        time::OffsetDateTime::parse(raw.trim(), &time::format_description::well_known::Rfc3339)
            .ok()?;
    (dt.unix_timestamp_nanos() > 0)
        .then(|| {
            dt.format(&time::format_description::well_known::Rfc3339)
                .ok()
        })
        .flatten()
}
