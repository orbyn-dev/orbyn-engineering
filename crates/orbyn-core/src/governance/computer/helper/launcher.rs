//! Bundled helper discovery, content-hash staging, auth token provisioning, and LaunchServices launch.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use orbyn_util::util::hex;
use sha2::{Digest, Sha256};

#[cfg(unix)]
use super::client::HelperClient;
#[cfg(unix)]
use orbyn_computer::ComputerError;

pub const HELPER_APP_NAME: &str = "Orbyn Computer Use.app";
pub const HELPER_BINARY_REL_PATH: &str = "Contents/MacOS/orbyn-computer-use";
pub const HELPER_INFO_PLIST_REL_PATH: &str = "Contents/Info.plist";
pub const HELPER_CODE_RESOURCES_REL_PATH: &str = "Contents/_CodeSignature/CodeResources";
pub const HELPER_SHA256_STAMP: &str = ".orbyn-helper.sha256";
pub const HELPER_APP_ENV: &str = "ORBYN_COMPUTER_HELPER_APP";
pub const HELPER_STAGE_DIR_ENV: &str = "ORBYN_COMPUTER_HELPER_STAGE_DIR";

#[cfg(unix)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const ORPHAN_PS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(1);
#[cfg(unix)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const ORPHAN_SIGTERM_GRACE: std::time::Duration = std::time::Duration::from_millis(400);
#[cfg(target_os = "macos")]
const OPEN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
#[cfg(target_os = "macos")]
const LAUNCH_CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(6);
#[cfg(target_os = "macos")]
const LAUNCH_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(40);

/// Alias preserved for callers referring to the launcher by its role name.
pub type HelperLauncher = HelperConnectionTarget;

#[derive(Clone, PartialEq, Eq)]
pub enum HelperConnectionTarget {
    ManagedApp {
        source_app: PathBuf,
        stage_dir: PathBuf,
    },
    ExistingSocket {
        socket_path: PathBuf,
        token: String,
    },
}

impl fmt::Debug for HelperConnectionTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ManagedApp {
                source_app,
                stage_dir,
            } => f
                .debug_struct("ManagedApp")
                .field("source_app", source_app)
                .field("stage_dir", stage_dir)
                .finish(),
            Self::ExistingSocket { socket_path, .. } => f
                .debug_struct("ExistingSocket")
                .field("socket_path", socket_path)
                .field("token", &"<redacted>")
                .finish(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StageResult {
    pub staged_app: PathBuf,
    pub sha256: String,
    pub copied: bool,
}

#[cfg(unix)]
pub struct RuntimeSessionGuard {
    pub runtime_dir: PathBuf,
    pub socket_path: PathBuf,
    pub token_path: PathBuf,
    pub token: String,
}

#[cfg(unix)]
impl fmt::Debug for RuntimeSessionGuard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RuntimeSessionGuard")
            .field("runtime_dir", &self.runtime_dir)
            .field("socket_path", &self.socket_path)
            .field("token_path", &self.token_path)
            .field("token", &"<redacted>")
            .finish()
    }
}

#[cfg(unix)]
impl Drop for RuntimeSessionGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.runtime_dir);
    }
}

#[cfg(unix)]
pub struct LaunchedHelper {
    pub client: HelperClient,
    pub staged_app: Option<PathBuf>,
    pub runtime_guard: Option<RuntimeSessionGuard>,
}

impl HelperConnectionTarget {
    pub fn discover() -> Option<Self> {
        let source_app = discover_bundled_helper_app()?;
        let env_stage = env_path(HELPER_STAGE_DIR_ENV);
        let stage_dir = resolve_stage_dir_from(env_stage.as_deref(), env_path("HOME").as_deref())?;
        Some(Self::ManagedApp {
            source_app,
            stage_dir,
        })
    }

    pub fn existing_socket(socket_path: PathBuf, token: impl Into<String>) -> Self {
        Self::ExistingSocket {
            socket_path,
            token: token.into(),
        }
    }

    pub fn is_managed_app(&self) -> bool {
        matches!(self, Self::ManagedApp { .. })
    }

    pub fn installed(&self) -> bool {
        match self {
            Self::ManagedApp { source_app, .. } => bundle_intact(source_app),
            Self::ExistingSocket { .. } => true,
        }
    }

    pub fn staged_app_path(&self) -> Option<PathBuf> {
        match self {
            Self::ManagedApp { stage_dir, .. } => Some(stage_dir.join(HELPER_APP_NAME)),
            Self::ExistingSocket { .. } => None,
        }
    }

    pub fn is_staged(&self) -> bool {
        self.staged_app_path().is_some_and(|a| bundle_intact(&a))
    }

    #[cfg(unix)]
    pub async fn connect_or_launch(&self) -> Result<LaunchedHelper, ComputerError> {
        match self {
            Self::ExistingSocket { socket_path, token } => Ok(LaunchedHelper {
                client: HelperClient::connect(socket_path, token.clone()).await?,
                staged_app: None,
                runtime_guard: None,
            }),
            Self::ManagedApp {
                source_app,
                stage_dir,
            } => launch_managed_app(source_app, stage_dir).await,
        }
    }
}

pub fn discover_bundled_helper_app() -> Option<PathBuf> {
    let exe = std::env::current_exe()
        .ok()?
        .parent()
        .map(Path::to_path_buf);
    discover_bundled_helper_app_from(env_path(HELPER_APP_ENV).as_deref(), exe.as_deref())
}

pub fn discover_bundled_helper_app_from(
    env_app: Option<&Path>,
    exe_dir: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(p) = env_app
        && bundle_intact(p)
    {
        return Some(p.to_path_buf());
    }
    let parent = exe_dir?.parent()?;
    [parent.join("Helpers"), parent.join("Resources/helpers")]
        .into_iter()
        .map(|d| d.join(HELPER_APP_NAME))
        .find(|p| bundle_intact(p))
}

pub fn resolve_stage_dir_from(env_stage: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    env_stage
        .map(Path::to_path_buf)
        .or_else(|| Some(home?.join("Library/Application Support/Orbyn Engineering/Computer Use")))
}

/// Computes SHA-256 over the helper binary, `Info.plist`, and `_CodeSignature/CodeResources`
/// (with an explicit presence tag so re-signing always invalidates the staged bundle).
pub fn compute_helper_bundle_sha256(app_dir: &Path) -> io::Result<String> {
    let bin = fs::read(app_dir.join(HELPER_BINARY_REL_PATH))?;
    let plist = fs::read(app_dir.join(HELPER_INFO_PLIST_REL_PATH))?;
    let code_resources = match fs::read(app_dir.join(HELPER_CODE_RESOURCES_REL_PATH)) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let mut h = Sha256::new();
    for bytes in [bin.as_slice(), plist.as_slice()] {
        h.update((bytes.len() as u64).to_le_bytes());
        h.update(bytes);
    }
    match code_resources {
        Some(bytes) => {
            h.update([1u8]);
            h.update((bytes.len() as u64).to_le_bytes());
            h.update(&bytes);
        }
        None => h.update([0u8]),
    }
    Ok(hex(&h.finalize()))
}

#[cfg(unix)]
struct StageLockGuard {
    _file: fs::File,
}

#[cfg(unix)]
impl StageLockGuard {
    fn acquire(stage_dir: &Path) -> io::Result<Self> {
        use std::os::fd::AsRawFd;

        let lock_path = stage_dir.join(".stage.lock");
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_path)?;
        loop {
            // SAFETY: `file.as_raw_fd()` is an open file descriptor owned by `file`.
            let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
            if rc == 0 {
                return Ok(Self { _file: file });
            }
            let err = io::Error::last_os_error();
            if err.kind() != io::ErrorKind::Interrupted {
                return Err(err);
            }
        }
    }
}

/// Stages `source_app` into `<stage_dir>/Orbyn Computer Use.app` only when its content hash changed.
pub fn stage_helper_app(source_app: &Path, stage_dir: &Path) -> io::Result<StageResult> {
    create_dir_rwx(stage_dir)?;
    #[cfg(unix)]
    let _lock = StageLockGuard::acquire(stage_dir)?;

    let sha256 = compute_helper_bundle_sha256(source_app)?;
    let staged_app = stage_dir.join(HELPER_APP_NAME);
    let stamp = stage_dir.join(HELPER_SHA256_STAMP);
    if bundle_intact(&staged_app) && fs::read_to_string(&stamp).is_ok_and(|s| s.trim() == sha256) {
        return Ok(StageResult {
            staged_app,
            sha256,
            copied: false,
        });
    }
    if matches!(
        (fs::canonicalize(source_app), fs::canonicalize(&staged_app)),
        (Ok(a), Ok(b)) if a == b
    ) {
        write_stamp(&stamp, &sha256)?;
        return Ok(StageResult {
            staged_app,
            sha256,
            copied: false,
        });
    }
    let nonce = random_hex(8)?;
    let temp = stage_dir.join(format!(".{HELPER_APP_NAME}.staging.{nonce}"));
    let _ = fs::remove_dir_all(&temp);
    if let Err(err) = copy_dir_recursive(source_app, &temp) {
        let _ = fs::remove_dir_all(&temp);
        return Err(err);
    }
    if staged_app.exists() {
        let old = stage_dir.join(format!(".{HELPER_APP_NAME}.old.{nonce}"));
        fs::rename(&staged_app, &old)?;
        if let Err(err) = fs::rename(&temp, &staged_app) {
            let _ = fs::rename(&old, &staged_app);
            let _ = fs::remove_dir_all(&temp);
            return Err(err);
        }
        let _ = fs::remove_dir_all(&old);
    } else if let Err(err) = fs::rename(&temp, &staged_app) {
        let _ = fs::remove_dir_all(&temp);
        return Err(err);
    }
    write_stamp(&stamp, &sha256)?;
    Ok(StageResult {
        staged_app,
        sha256,
        copied: true,
    })
}

#[cfg(unix)]
pub fn create_runtime_session() -> io::Result<RuntimeSessionGuard> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};

    let token = random_hex(32)?;
    let name = format!("orbyn-cu-{}-{}", std::process::id(), random_hex(6)?);
    let mut base = std::env::temp_dir();
    if base.join(&name).join("h.sock").as_os_str().len() > 96 {
        base = PathBuf::from("/tmp");
    }
    let runtime_dir = base.join(name);
    fs::DirBuilder::new()
        .recursive(false)
        .mode(0o700)
        .create(&runtime_dir)?;
    let init_token = || -> io::Result<PathBuf> {
        fs::set_permissions(&runtime_dir, fs::Permissions::from_mode(0o700))?;
        let token_path = runtime_dir.join("token");
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&token_path)?;
        f.set_permissions(fs::Permissions::from_mode(0o600))?;
        f.write_all(token.as_bytes())?;
        f.flush()?;
        Ok(token_path)
    };
    let token_path = match init_token() {
        Ok(path) => path,
        Err(err) => {
            let _ = fs::remove_dir_all(&runtime_dir);
            return Err(err);
        }
    };
    let socket_path = runtime_dir.join("h.sock");
    Ok(RuntimeSessionGuard {
        runtime_dir,
        socket_path,
        token_path,
        token,
    })
}

#[cfg(target_os = "macos")]
async fn launch_managed_app(src: &Path, stage_dir: &Path) -> Result<LaunchedHelper, ComputerError> {
    let err = ComputerError::PlatformError;
    let (src_owned, stage_owned) = (src.to_path_buf(), stage_dir.to_path_buf());
    let (staged, rt) = tokio::task::spawn_blocking(move || -> io::Result<_> {
        let staged = stage_helper_app(&src_owned, &stage_owned)?;
        let rt = create_runtime_session()?;
        Ok((staged, rt))
    })
    .await
    .map_err(|e| err(format!("helper staging task panic: {e}")))?
    .map_err(|e| err(format!("stage helper: {e}")))?;

    if let Err(e) = launch_via_open(
        &staged.staged_app,
        &rt.socket_path,
        &rt.token_path,
        std::process::id(),
    )
    .await
    {
        terminate_orphaned_helper(&rt.socket_path).await;
        return Err(err(format!("launch helper: {e}")));
    }

    let deadline = tokio::time::Instant::now() + LAUNCH_CONNECT_TIMEOUT;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            terminate_orphaned_helper(&rt.socket_path).await;
            return Err(err(format!(
                "timed out waiting for {HELPER_APP_NAME} to listen"
            )));
        }
        match HelperClient::connect_with_timeout(&rt.socket_path, &rt.token, remaining).await {
            Ok(client) => {
                return Ok(LaunchedHelper {
                    client,
                    staged_app: Some(staged.staged_app),
                    runtime_guard: Some(rt),
                });
            }
            Err(e) if tokio::time::Instant::now() >= deadline => {
                terminate_orphaned_helper(&rt.socket_path).await;
                return Err(e);
            }
            Err(_) => {
                let wait = LAUNCH_POLL_INTERVAL
                    .min(deadline.saturating_duration_since(tokio::time::Instant::now()));
                if !wait.is_zero() {
                    tokio::time::sleep(wait).await;
                }
            }
        }
    }
}

#[cfg(unix)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn contains_arg_boundary(args: &str, needle: &str) -> bool {
    args.match_indices(needle).any(|(idx, _)| {
        let before = idx == 0 || args[..idx].ends_with(char::is_whitespace);
        let after = &args[idx + needle.len()..];
        before && (after.is_empty() || after.starts_with(char::is_whitespace))
    })
}

/// Parses `ps -ww -u <uid> -o pid=,args=` output to find any orphaned helper PID launched for
/// the exact unique `socket_path` (excluding `self_pid`).
#[cfg(unix)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) fn find_pids_matching_socket(
    ps_output: &str,
    socket_path: &Path,
    self_pid: u32,
) -> Vec<u32> {
    let Some(sock_str) = socket_path.to_str() else {
        return Vec::new();
    };
    let needle = format!("--socket {sock_str}");
    ps_output
        .lines()
        .filter_map(|line| {
            let (pid_str, args) = line.trim_start().split_once(char::is_whitespace)?;
            let pid = pid_str.parse::<u32>().ok()?;
            (pid > 0
                && pid != self_pid
                && args.contains("orbyn-computer-use")
                && contains_arg_boundary(args, &needle))
            .then_some(pid)
        })
        .collect()
}

/// Terminates any helper process launched for `socket_path` before `RuntimeSessionGuard` drops.
#[cfg(unix)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) async fn terminate_orphaned_helper(socket_path: &Path) {
    // SAFETY: `geteuid` takes no arguments and cannot fail.
    let uid = unsafe { libc::geteuid() }.to_string();
    let mut std_cmd = std::process::Command::new("/bin/ps");
    orbyn_host::child_env::for_tool(&mut std_cmd);
    let mut cmd = tokio::process::Command::from(std_cmd);
    cmd.args(["-ww", "-u", &uid, "-o", "pid=,args="])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let Ok(child) = cmd.spawn() else {
        return;
    };
    let Ok(Ok(out)) = tokio::time::timeout(ORPHAN_PS_TIMEOUT, child.wait_with_output()).await
    else {
        return;
    };
    let pids = find_pids_matching_socket(
        &String::from_utf8_lossy(&out.stdout),
        socket_path,
        std::process::id(),
    );
    super::driver::terminate_pids_gracefully(&pids, ORPHAN_SIGTERM_GRACE).await;
}

#[cfg(all(unix, not(target_os = "macos")))]
async fn launch_managed_app(_: &Path, _: &Path) -> Result<LaunchedHelper, ComputerError> {
    Err(ComputerError::UnsupportedPlatform(
        "LaunchServices is macOS-only".into(),
    ))
}

#[cfg(target_os = "macos")]
async fn launch_via_open(app: &Path, sock: &Path, tok: &Path, pid: u32) -> io::Result<()> {
    let mut std_cmd = std::process::Command::new("/usr/bin/open");
    orbyn_host::child_env::for_tool(&mut std_cmd);
    let pid_str = pid.to_string();
    let mut cmd = tokio::process::Command::from(std_cmd);
    cmd.args(["-n", "-g", "-j", "-a"])
        .arg(app)
        .args(["--args", "--socket"])
        .arg(sock)
        .arg("--token-file")
        .arg(tok)
        .args(["--parent-pid", &pid_str])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let child = cmd.spawn()?;
    let out = tokio::time::timeout(OPEN_TIMEOUT, child.wait_with_output())
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "/usr/bin/open timed out"))??;
    if !out.status.success() {
        return Err(io::Error::other(format!(
            "open failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(())
}

fn bundle_intact(app: &Path) -> bool {
    app.join(HELPER_BINARY_REL_PATH).is_file() && app.join(HELPER_INFO_PLIST_REL_PATH).is_file()
}
fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}
fn random_hex(n: usize) -> io::Result<String> {
    let mut buf = vec![0u8; n];
    getrandom::fill(&mut buf).map_err(|e| io::Error::other(format!("getrandom: {e}")))?;
    Ok(hex(&buf))
}
fn write_stamp(stamp: &Path, sha256: &str) -> io::Result<()> {
    let tmp = stamp.with_extension(format!("sha256.{}.tmp", random_hex(6)?));
    if let Err(err) = fs::write(&tmp, format!("{sha256}\n")).and_then(|()| fs::rename(&tmp, stamp))
    {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

pub(super) fn create_dir_rwx(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut cur = PathBuf::new();
        for comp in dir.components() {
            cur.push(comp);
            match fs::create_dir(&cur) {
                Ok(()) => fs::set_permissions(&cur, fs::Permissions::from_mode(0o755))?,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(dir)
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(src)?;
    create_dir_rwx(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let (from, to, ft) = (
            entry.path(),
            dst.join(entry.file_name()),
            entry.file_type()?,
        );
        if ft.is_symlink() {
            #[cfg(unix)]
            std::os::unix::fs::symlink(fs::read_link(&from)?, &to)?;
            #[cfg(not(unix))]
            fs::copy(&from, &to)?;
        } else if ft.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else {
            fs::copy(&from, &to)?;
            if let Ok(m) = fs::metadata(&from) {
                let _ = fs::set_permissions(&to, m.permissions());
            }
        }
    }
    let _ = fs::set_permissions(dst, meta.permissions());
    Ok(())
}
