//! The bundled DeepSeek Harness runtime: the only runtime Orbyn starts for the
//! built-in DeepSeek provider.
//!
//! Orbyn ships this runtime inside its own package resources. It is resolved from
//! the staged folder the package carries, verified file by file against the pin's
//! sha256 manifest before every use, and launched as the bundled Node executable
//! running the built entry with --profile acp and Orbyn's privacy overlay passed
//! with --patch. It never searches PATH, inspects another installation, reads a
//! settings override or falls back to a global CLI; a missing, altered or
//! incompatible runtime is reported so Orbyn can offer repair.
//! Existing external DeepSeek installations and their data are never touched.
//!
//! Orbyn's privacy overlay is Orbyn-owned and rewritten before every launch and
//! profile preflight: it disables upstream's default-on session-log upload and its
//! OpenTelemetry feedback export, leaving the shipped ACP profile otherwise intact.
//! It lives under <data-dir>/deepseek beside dsh-home, outside the profile files an
//! upgrade snapshots, so rollback never restores or removes it.
//!
//! The user data the runtime writes lives under Orbyn's data folder:
//! <data-dir>/deepseek/dsh-home (passed as DSH_HOME) and
//! <data-dir>/deepseek/dsh-home/agents (passed as DSH_AGENTS_HOME), so the
//! person's own ~/.dsh and ~/.agents are not read or written by Orbyn's runs.

mod upgrade;

use std::path::{Component, Path, PathBuf};

use orbyn_contracts::{CustomEngine, EngineTier};
use serde::Deserialize;
use sha2::{Digest, Sha256};

pub use upgrade::ensure as ensure_profile;

/// Runtime directory name inside the package's resources.
pub const RUNTIME_DIR_NAME: &str = "deepseek";
/// The runtime manifest written by scripts/deepseek/build-runtime.mjs.
pub const MANIFEST_FILE: &str = "runtime.json";
/// The per-file integrity manifest written by the build script.
pub const FILES_MANIFEST: &str = "runtime.files.sha256";
/// The one profile Orbyn boots.
pub const PROFILE: &str = "acp";
/// Max size of a manifest file read from the stage.
/// The per-file manifest of a full runtime tree is about 2.4 MB.
const MAX_MANIFEST_BYTES: u64 = 16 * 1024 * 1024;
/// Files every staged runtime must carry.
pub const REQUIRED_NOTICES: &[&str] = &[
    "LICENSE",
    "THIRD_PARTY_NOTICES.md",
    "NOTICE.md",
    "SOURCE_MANIFEST.json",
    "node/LICENSE",
];
/// OS metadata that may appear beside a stage without being part of it.
const IGNORED_NAMES: &[&str] = &[".DS_Store", "Thumbs.db", "desktop.ini"];
/// Entry point relative path inside the staged app/ folder.
const ENTRY_RELATIVE: &str = "app/node_modules/@deepseek-ai/dsh/lib/bin.js";

/// The upstream revision this Orbyn build is pinned to; scripts/deepseek-pin.json
/// owns the same facts and a test keeps the two in agreement.
pub const UPSTREAM_TAG: &str = "dsh-v0.3.0-rc.2";
pub const UPSTREAM_COMMIT: &str = "3c8592f5417a5cb74e52832ac656260f3a3b58ee";
pub const UPSTREAM_VERSION: &str = "0.3.0-rc.2";
/// Node engines range declared by the pinned upstream package.
pub const NODE_ENGINES: &str = "^24.22.3 || >=26.13.1";
/// SHA-256 of the pinned source archive (git archive --format=tar.gz --prefix=...).
pub const SOURCE_SHA256: &str = "3cc706002266ab6921a97a782bf275862ad4d9892a6ac0fcb39be8b9f48f8c7f";
/// SHA-256 of the pinned pnpm-lock.yaml.
pub const LOCKFILE_SHA256: &str =
    "cdd22db56ec40d5f140c48276e0d5a5f5cc9cf9253bd8b6b79c08c4dea4a94cd";
/// SHA-256 of the canonical JSON of the pinned local patch list (none).
pub const PATCHES_DIGEST: &str = "4f53cda18c2baa0c0354bb5f9a3ecbe5ed12ab4d8e11ba873c2f11161202b945";

/// The first failing step a person sees for a missing bundled runtime.
pub const MISSING_MESSAGE: &str =
    "Orbyn's bundled DeepSeek runtime is missing. Repair Orbyn to restore it.";
/// The first failing step for a runtime whose files or pin do not match.
pub const DAMAGED_MESSAGE: &str =
    "Orbyn's bundled DeepSeek runtime is damaged. Repair Orbyn to restore it.";
/// Orbyn's privacy policy overlay, passed to the runtime with `--patch`.
pub const PRIVACY_PATCH_FILE: &str = "privacy.patch.yml";
/// The policy applied after the shipped ACP profile layer. Upstream's base bundle
/// enables incremental session-log upload (`session-log-deepseek`) and can export
/// OpenTelemetry feedback; Orbyn disables both on the person's behalf and never
/// sends the session log or OTel feedback itself.
pub const PRIVACY_PATCH: &str = r#"# Orbyn-owned DeepSeek privacy policy overlay for the bundled runtime.
# Applied with --patch after the ACP profile layer; rewritten by Orbyn before each launch.
# Disables upstream defaults Orbyn does not enable on the person's behalf:
# - session-log-deepseek: incremental session-event upload to the official DeepSeek API
# - session-telemetry-otel: OpenTelemetry feedback export
- id: session-log-deepseek
  config:
    enabled: false
- id: session-telemetry-otel
  disabled: true
"#;
/// First failing step when Orbyn cannot write its privacy overlay. Orbyn never
/// launches the runtime without it.
pub const PRIVACY_PROBLEM: &str = "Orbyn could not apply its DeepSeek privacy policy overlay. Check the data folder permissions and repair Orbyn.";

/// The expected upstream facts for a staged runtime. Production uses PIN;
/// tests use synthetic pins to exercise upgrades and rollbacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pin {
    pub tag: &'static str,
    pub commit: &'static str,
    pub version: &'static str,
    pub source_sha256: &'static str,
    pub lockfile_sha256: &'static str,
    pub patches_digest: &'static str,
}

/// The production pin compiled into this Orbyn build.
pub const PIN: Pin = Pin {
    tag: UPSTREAM_TAG,
    commit: UPSTREAM_COMMIT,
    version: UPSTREAM_VERSION,
    source_sha256: SOURCE_SHA256,
    lockfile_sha256: LOCKFILE_SHA256,
    patches_digest: PATCHES_DIGEST,
};

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeManifest {
    pub schema_version: u32,
    pub product: String,
    pub profile: String,
    pub platform: String,
    pub arch: String,
    pub upstream: UpstreamManifest,
    pub entry: String,
    pub node_executable: String,
    pub node: NodeManifest,
    pub files_manifest: String,
    #[serde(default)]
    pub file_count: usize,
    #[serde(default)]
    pub files_digest: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpstreamManifest {
    pub tag: String,
    pub commit: String,
    pub version: String,
    pub source_sha256: String,
    pub lockfile_sha256: String,
    pub patches_digest: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct NodeManifest {
    pub version: String,
    pub executable: String,
    pub engines: String,
}

/// A runtime that passed its pin, platform and integrity checks.
#[derive(Clone, Debug)]
pub struct Verified {
    pub runtime_dir: PathBuf,
    pub manifest: RuntimeManifest,
    pub entry: PathBuf,
    pub node: PathBuf,
    pub files: usize,
}

/// The launch Orbyn gives the bundled runtime.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub runtime_dir: PathBuf,
    pub node: PathBuf,
    pub entry: PathBuf,
    pub version: String,
    pub profile: String,
    pub dsh_home: PathBuf,
    pub profile_dir: PathBuf,
    /// Orbyn's privacy overlay, passed after `--profile acp` with `--patch`.
    pub overlay: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// What this build can launch for DeepSeek, when it ships a runtime at all.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Bundled {
    /// Boxed so an unavailable runtime (a short problem message) does not carry
    /// the full launch description by value in every `Bundled` value.
    Ready(Box<Launch>),
    /// The package expects a runtime here, but it cannot be used; the message is
    /// the first failing step a person sees, and repair is the next action.
    Unavailable { problem: String },
}

impl Bundled {
    pub fn problem(&self) -> Option<&str> {
        match self {
            Self::Ready(_) => None,
            Self::Unavailable { problem } => Some(problem),
        }
    }
}

/// Resolves the bundled runtime for a launch. None means this build ships no
/// runtime at all; Some(Unavailable) means it should have one at runtime_dir
/// and that folder or its launch state is not usable.
pub fn resolve(runtime_dir: Option<&Path>, data_dir: Option<&Path>) -> Option<Bundled> {
    let dir = runtime_dir?;
    let Some(data_dir) = data_dir else {
        return Some(Bundled::Unavailable {
            problem: "Orbyn's bundled DeepSeek runtime has no data folder to run in. Repair Orbyn."
                .to_owned(),
        });
    };
    let verified = match verify(dir) {
        Ok(verified) => verified,
        Err(problem) => return Some(Bundled::Unavailable { problem }),
    };
    if let Err(problem) = upgrade::ensure(data_dir, &verified) {
        return Some(Bundled::Unavailable { problem });
    }
    match launch(&verified, data_dir) {
        Ok(launch) => Some(Bundled::Ready(Box::new(launch))),
        Err(problem) => Some(Bundled::Unavailable { problem }),
    }
}

/// Verifies a staged runtime directory against the compiled pin, platform and
/// per-file sha256 manifest. Returns the first failing step as a repair message.
pub fn verify(runtime_dir: &Path) -> Result<Verified, String> {
    verify_against(runtime_dir, &PIN)
}

/// verify against an explicit pin, so tests can stage another revision.
pub(crate) fn verify_against(runtime_dir: &Path, pin: &Pin) -> Result<Verified, String> {
    let damaged = |detail: &str| {
        format!(
            "Orbyn's bundled DeepSeek runtime is damaged ({detail}). Repair Orbyn to restore it."
        )
    };
    let meta = std::fs::symlink_metadata(runtime_dir).map_err(|_| MISSING_MESSAGE.to_owned())?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(damaged("the runtime folder is not a regular folder"));
    }
    let manifest_path = runtime_dir.join(MANIFEST_FILE);
    if !manifest_path.is_file() {
        return Err(MISSING_MESSAGE.to_owned());
    }
    let manifest_bytes = read_bounded(&manifest_path).map_err(|_| damaged(MANIFEST_FILE))?;
    let manifest: RuntimeManifest =
        serde_json::from_slice(&manifest_bytes).map_err(|_| damaged(MANIFEST_FILE))?;
    if manifest.schema_version != 1
        || manifest.product != "deepseek-harness"
        || manifest.profile != PROFILE
    {
        return Err(damaged(
            "the runtime manifest is not a DeepSeek Harness ACP runtime",
        ));
    }
    let (platform, arch) = host_platform();
    if manifest.platform != platform || manifest.arch != arch {
        return Err(damaged(&format!(
            "built for {}-{}, not {platform}-{arch}",
            manifest.platform, manifest.arch
        )));
    }
    let upstream = &manifest.upstream;
    if upstream.tag != pin.tag
        || upstream.commit != pin.commit
        || upstream.version != pin.version
        || upstream.source_sha256 != pin.source_sha256
        || upstream.lockfile_sha256 != pin.lockfile_sha256
        || upstream.patches_digest != pin.patches_digest
    {
        return Err(damaged("it is not built from the pinned upstream revision"));
    }
    if !supports_node(&manifest.node.version) || manifest.node.engines != NODE_ENGINES {
        return Err(damaged(
            "the bundled Node version is not supported by the upstream package",
        ));
    }
    let expected_node = format!("node/bin/{}", node_executable_name());
    if manifest.node_executable != expected_node || manifest.node.executable != expected_node {
        return Err(damaged("the Node executable path is not the staged one"));
    }
    if manifest.entry != ENTRY_RELATIVE || !safe_relative(&manifest.entry) {
        return Err(damaged("the entry path is not the staged one"));
    }
    if manifest.files_manifest != FILES_MANIFEST {
        return Err(damaged("the files manifest path is not the staged one"));
    }
    let files_text = read_bounded(&runtime_dir.join(FILES_MANIFEST))
        .map_err(|_| damaged("the files manifest is missing"))?;
    let files_text =
        String::from_utf8(files_text).map_err(|_| damaged("the files manifest is not UTF-8"))?;
    if sha256_hex(files_text.as_bytes()) != manifest.files_digest {
        return Err(damaged(
            "the files manifest does not match its recorded digest",
        ));
    }
    let listed = parse_files_manifest(&files_text).map_err(|detail| damaged(&detail))?;
    if listed.len() != manifest.file_count {
        return Err(damaged("the file count does not match the files manifest"));
    }
    for notice in REQUIRED_NOTICES {
        if !listed.iter().any(|(path, _)| path == notice) {
            return Err(damaged(&format!("the required notice {notice} is missing")));
        }
    }
    if !listed.iter().any(|(path, _)| path == &manifest.entry) {
        return Err(damaged("the entry point is missing"));
    }
    if !listed
        .iter()
        .any(|(path, _)| path == &manifest.node_executable)
    {
        return Err(damaged("the Node executable is missing"));
    }
    for (path, digest) in &listed {
        if !safe_relative(path) || path == MANIFEST_FILE || path == FILES_MANIFEST {
            return Err(damaged(&format!(
                "the manifest lists an unsafe path {path}"
            )));
        }
        let full = runtime_dir.join(path);
        let meta =
            std::fs::symlink_metadata(&full).map_err(|_| damaged(&format!("{path} is missing")))?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(damaged(&format!("{path} is not a regular file")));
        }
        let actual =
            sha256_file(&full).map_err(|_| damaged(&format!("{path} could not be read")))?;
        if &actual != digest {
            return Err(damaged(&format!("{path} was altered")));
        }
    }
    let mut actual = Vec::new();
    walk_stage(runtime_dir, "", &mut actual).map_err(|detail| damaged(&detail))?;
    actual.sort();
    let mut expected: Vec<String> = listed.iter().map(|(path, _)| path.clone()).collect();
    expected.extend([MANIFEST_FILE.to_owned(), FILES_MANIFEST.to_owned()]);
    expected.sort();
    if actual != expected {
        let extra = actual.iter().find(|path| !expected.contains(path));
        let missing = expected.iter().find(|path| !actual.contains(path));
        let detail = match (extra, missing) {
            (Some(path), _) => format!("unlisted file {path}"),
            (_, Some(path)) => format!("{path} is missing"),
            _ => "the staged file list differs from the manifest".to_owned(),
        };
        return Err(damaged(&detail));
    }
    Ok(Verified {
        runtime_dir: runtime_dir.to_path_buf(),
        entry: runtime_dir.join(ENTRY_RELATIVE),
        node: runtime_dir.join(&manifest.node_executable),
        files: listed.len(),
        manifest,
    })
}

fn read_bounded(path: &Path) -> std::io::Result<Vec<u8>> {
    let meta = std::fs::metadata(path)?;
    if !meta.is_file() || meta.len() > MAX_MANIFEST_BYTES {
        return Err(std::io::Error::other("file is missing or too large"));
    }
    std::fs::read(path)
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    crate::util::hex(&Sha256::digest(bytes))
}

fn sha256_file(path: &Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 128 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(crate::util::hex(&hasher.finalize()))
}

/// A relative stage path: forward slashes only, no absolute root, no parent
/// components, no empty part, no backslash and no NUL.
pub(crate) fn safe_relative(path: &str) -> bool {
    if path.is_empty()
        || path.len() > 1024
        || path.starts_with('/')
        || path.bytes().any(|byte| byte == b'\\' || byte == 0)
    {
        return false;
    }
    Path::new(path)
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
}

fn parse_files_manifest(text: &str) -> Result<Vec<(String, String)>, String> {
    let mut listed: Vec<(String, String)> = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.is_empty() {
            continue;
        }
        let Some((digest, path)) = line.split_once("  ") else {
            return Err(format!(
                "the files manifest line {} is malformed",
                index + 1
            ));
        };
        if digest.len() != 64
            || !digest.bytes().all(|byte| byte.is_ascii_hexdigit())
            || path.is_empty()
        {
            return Err(format!(
                "the files manifest line {} is malformed",
                index + 1
            ));
        }
        if listed.iter().any(|(known, _)| known == path) {
            return Err(format!("the files manifest lists {path} twice"));
        }
        listed.push((path.to_owned(), digest.to_ascii_lowercase()));
    }
    Ok(listed)
}

fn walk_stage(dir: &Path, prefix: &str, files: &mut Vec<String>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|_| format!("{prefix} cannot be read"))?;
    for entry in entries {
        let entry = entry.map_err(|_| format!("{prefix} cannot be read"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if IGNORED_NAMES.contains(&name.as_str()) {
            continue;
        }
        let relative = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        let meta = std::fs::symlink_metadata(entry.path())
            .map_err(|_| format!("{relative} cannot be read"))?;
        if meta.file_type().is_symlink() {
            return Err(format!("symbolic link at {relative}"));
        }
        if meta.is_dir() {
            walk_stage(&entry.path(), &relative, files)?;
        } else if meta.is_file() {
            files.push(relative);
        } else {
            return Err(format!("special file at {relative}"));
        }
    }
    Ok(())
}

fn host_platform() -> (&'static str, &'static str) {
    let platform = match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => other,
    };
    (platform, arch)
}

fn node_executable_name() -> &'static str {
    if cfg!(windows) { "node.exe" } else { "node" }
}

/// The upstream Node engines range ^24.22.3 || >=26.13.1.
pub(crate) fn supports_node(version: &str) -> bool {
    let parse = |part: &str| -> Option<(u64, u64, u64)> {
        let mut pieces = part.trim().trim_start_matches('v').split('.');
        let major = pieces.next()?.parse().ok()?;
        let minor = pieces.next()?.parse().ok()?;
        let patch = pieces.next()?.parse().ok()?;
        pieces.next().is_none().then_some((major, minor, patch))
    };
    let Some((major, minor, patch)) = parse(version) else {
        return false;
    };
    let at_least = |wanted: (u64, u64, u64)| (major, minor, patch) >= wanted;
    // ^24.22.3: at least 24.22.3 and below 25.0.0.
    (major == 24 && at_least((24, 22, 3))) || at_least((26, 13, 1))
}

/// Builds the launch for a verified runtime in an Orbyn-owned data folder.
pub fn launch(verified: &Verified, data_dir: &Path) -> Result<Launch, String> {
    if !data_dir.is_absolute() {
        return Err(MISSING_MESSAGE.to_owned());
    }
    let deepseek_dir = data_dir.join(RUNTIME_DIR_NAME);
    let overlay = ensure_policy_overlay(&deepseek_dir)?;
    let dsh_home = deepseek_dir.join("dsh-home");
    let profile_dir = dsh_home.join("profiles").join(PROFILE);
    let node = verified.node.to_string_lossy().into_owned();
    let entry = verified.entry.to_string_lossy().into_owned();
    let dsh_home_text = dsh_home.to_string_lossy().into_owned();
    let agents_home = dsh_home.join("agents").to_string_lossy().into_owned();
    let overlay_text = overlay.to_string_lossy().into_owned();
    if node.is_empty() || entry.is_empty() || dsh_home_text.is_empty() || overlay_text.is_empty() {
        return Err(MISSING_MESSAGE.to_owned());
    }
    Ok(Launch {
        runtime_dir: verified.runtime_dir.clone(),
        node: verified.node.clone(),
        entry: verified.entry.clone(),
        version: verified.manifest.upstream.version.clone(),
        profile: PROFILE.to_owned(),
        dsh_home,
        profile_dir,
        overlay,
        args: vec![
            entry,
            "--profile".to_owned(),
            PROFILE.to_owned(),
            "--patch".to_owned(),
            overlay_text,
        ],
        env: vec![
            ("DSH_HOME".to_owned(), dsh_home_text),
            ("DSH_AGENTS_HOME".to_owned(), agents_home),
        ],
    })
}

/// The path of Orbyn's privacy overlay under the DeepSeek data folder.
pub(crate) fn policy_patch_path(deepseek_dir: &Path) -> PathBuf {
    deepseek_dir.join(PRIVACY_PATCH_FILE)
}

/// Writes Orbyn's privacy overlay and returns its path. Called on every resolve and
/// launch, so a missing, emptied or altered overlay is repaired before the runtime
/// starts. The write is atomic (a temporary file beside it, then rename) and read
/// back; Orbyn never launches DeepSeek when the overlay cannot be written.
pub(crate) fn ensure_policy_overlay(deepseek_dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(deepseek_dir).map_err(|_| PRIVACY_PROBLEM.to_owned())?;
    let path = policy_patch_path(deepseek_dir);
    let pending = deepseek_dir.join(format!("{PRIVACY_PATCH_FILE}.tmp"));
    let _ = std::fs::remove_file(&pending);
    std::fs::write(&pending, PRIVACY_PATCH).map_err(|_| PRIVACY_PROBLEM.to_owned())?;
    if std::fs::rename(&pending, &path).is_err() {
        let _ = std::fs::remove_file(&pending);
        return Err(PRIVACY_PROBLEM.to_owned());
    }
    let written = std::fs::read_to_string(&path).map_err(|_| PRIVACY_PROBLEM.to_owned())?;
    if written != PRIVACY_PATCH {
        return Err(PRIVACY_PROBLEM.to_owned());
    }
    Ok(path)
}

/// The engine Orbyn's manager launches for the bundled runtime. The target is the
/// bundled Node executable, so nothing is resolved through PATH; the entry follows
/// as its first argument.
pub fn engine(launch: &Launch) -> CustomEngine {
    CustomEngine {
        id: "deepseek".to_owned(),
        name: "DeepSeek".to_owned(),
        tier: EngineTier::Acp,
        target: launch.node.to_string_lossy().into_owned(),
        args: launch.args.clone(),
    }
}

#[cfg(test)]
mod tests;
