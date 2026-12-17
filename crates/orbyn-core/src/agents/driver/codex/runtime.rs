//! Codex shadow homes and managed Codex runtime fallback.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use flate2::read::GzDecoder;
use orbyn_contracts::CodexManagedRuntimeStatus;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tar::{Archive, EntryType};

use crate::agents::driver::pipes::resolve_engine;
use crate::error::{CoreError, Result};
use crate::host::process::ResolvedCommand;
use crate::util::{hex, new_id, write_private_atomic};

const MAX_ARCHIVE_BYTES: usize = 1024 * 1024 * 1024;
const MAX_ARCHIVE_ENTRIES: usize = 10_000;
const BUNDLED: &str = "openai-bundled";
const CODEX_VER: &str = "0.166.0";
const SHARED_DIRS: &str = "sessions archived_sessions sqlite shell_snapshots worktrees skills plugins cache logs mcp-oauth-locks thread-writer-locks";
const SHADOW_LOCAL: &[&str] = &["log", "memories", "tmp", ".DS_Store", ".tmp", "config.toml"];
const REPLACEABLE: &[&str] = &[
    "mcp-oauth-locks",
    "thread-writer-locks",
    ".sqlite-maintenance.lock",
];

#[derive(Clone, Debug)]
pub struct CodexReleaseAsset {
    pub platform_arch: &'static str,
    pub version: &'static str,
    pub target: &'static str,
    pub url: String,
    pub sha256: &'static str,
    pub archive_bytes: usize,
}

#[rustfmt::skip]
pub const RELEASES: &[(&str, &str, &str, usize)] = &[
    ("darwin-arm64", "aarch64-apple-darwin", "55a440cb579f970abe7c79ab181e54b0ea4c419be99f333bbd868eebac9c21f0", 165_951_869),
    ("darwin-x64", "x86_64-apple-darwin", "1cb65690230be5982c654ba2655e3a3b594dce9c55b780e78bfdfeff829d7ad9", 180_076_524),
    ("linux-arm64", "aarch64-unknown-linux-musl", "7821b77dda2e6283fb1f63f3165177a271da8833e857cf673c6ca1c9db3bfcc6", 187_370_368),
    ("linux-x64", "x86_64-unknown-linux-musl", "1d44b28bc4ac9937d7d3532264baa68a507ce364956a0d4ebb856f331cdee254", 199_694_962),
    ("win32-arm64", "aarch64-pc-windows-msvc", "9383152a72f97bb5dd148493c8214e4fed38d805aa2c3297cb3739f7f130becf", 187_024_318),
    ("win32-x64", "x86_64-pc-windows-msvc", "d559bb88e74d471265857b93b7f19bc250dae527673b9191b33534478093f6bc", 202_589_789),
];

fn exe_name() -> &'static str {
    if cfg!(windows) { "codex.exe" } else { "codex" }
}
fn req(ok: bool, msg: &str) -> Result<()> {
    ok.then_some(())
        .ok_or_else(|| CoreError::Invalid(msg.into()))
}
fn unavail(ok: bool, msg: &str) -> Result<()> {
    ok.then_some(())
        .ok_or_else(|| CoreError::EngineUnavailable(msg.into()))
}

pub fn current_release() -> Option<CodexReleaseAsset> {
    let key = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "darwin-arm64",
        ("macos", "x86_64") => "darwin-x64",
        ("linux", "aarch64") => "linux-arm64",
        ("linux", "x86_64") => "linux-x64",
        ("windows", "aarch64") => "win32-arm64",
        ("windows", "x86_64") => "win32-x64",
        _ => return None,
    };
    let &(platform_arch, target, sha256, archive_bytes) = RELEASES.iter().find(|r| r.0 == key)?;
    let url = format!(
        "https://github.com/openai/codex/releases/download/rust-v{CODEX_VER}/codex-package-{target}.tar.gz"
    );
    Some(CodexReleaseAsset {
        platform_arch,
        version: CODEX_VER,
        target,
        url,
        sha256,
        archive_bytes,
    })
}

pub fn resolve_shared_codex_home() -> PathBuf {
    if let Some(h) = std::env::var_os("CODEX_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(h);
    }
    crate::util::account_home()
        .or_else(crate::util::home_dir)
        .map_or_else(|| PathBuf::from("~/.codex"), |h| h.join(".codex"))
}

pub fn shadow_home_dir(data_dir: &Path, instance_id: &str) -> PathBuf {
    data_dir.join("codex-homes").join(instance_id)
}

pub fn codex_home_launch_args(shadow: &Path) -> Vec<OsString> {
    let src = shadow.join(".tmp/bundled-marketplaces").join(BUNDLED);
    let quoted = serde_json::to_string(&src.to_string_lossy().into_owned())
        .unwrap_or_else(|_| format!("\"{}\"", src.display()));
    vec![
        "-c".into(),
        format!("marketplaces.{BUNDLED}.source={quoted}").into(),
    ]
}

fn is_private(name: &str) -> bool {
    matches!(name, "auth.json" | "auth.lock" | "models_cache.json")
        || name
            .strip_prefix("models_cache.")
            .and_then(|r| r.strip_suffix(".json"))
            .is_some_and(|m| !m.is_empty() && !m.contains('.'))
}

pub fn materialize_shadow_home(shared: &Path, shadow: &Path) -> Result<()> {
    let same = matches!((std::fs::canonicalize(shared), std::fs::canonicalize(shadow)), (Ok(a), Ok(b)) if a == b);
    req(
        shared != shadow && !same,
        "Codex shadow home must differ from shared home.",
    )?;
    std::fs::create_dir_all(shared)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(shadow)?;
        std::fs::set_permissions(shadow, std::fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    std::fs::create_dir_all(shadow)?;
    let mut entries: BTreeSet<String> = SHARED_DIRS
        .split(' ')
        .map(|d| {
            let _ = std::fs::create_dir_all(shared.join(d));
            d.into()
        })
        .collect();
    for e in std::fs::read_dir(shared)?.flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if !is_private(&n) && !SHADOW_LOCAL.contains(&n.as_str()) {
            entries.insert(n);
        }
    }
    for e in std::fs::read_dir(shadow)?.flatten() {
        if is_private(&e.file_name().to_string_lossy())
            && std::fs::symlink_metadata(e.path()).is_ok_and(|m| m.file_type().is_symlink())
        {
            remove_link(&e.path())?;
        }
    }
    // An instance's config.toml is its own, never a link to the shared profile: seed it once
    // from the shared file (or migrate an older symlink into a private copy), then leave it
    // alone. Changing the shared config later must not change this instance.
    let shared_config = shared.join("config.toml");
    let shadow_config = shadow.join("config.toml");
    match std::fs::symlink_metadata(&shadow_config) {
        Ok(meta) if meta.file_type().is_symlink() => {
            let bytes = std::fs::read(&shadow_config)
                .or_else(|_| std::fs::read(&shared_config))
                .unwrap_or_default();
            remove_link(&shadow_config)?;
            if !bytes.is_empty() || shared_config.exists() {
                crate::util::write_private_atomic(&shadow_config, &bytes)?;
            }
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if shared_config.exists() {
                let bytes = std::fs::read(&shared_config)?;
                crate::util::write_private_atomic(&shadow_config, &bytes)?;
            }
        }
        Err(error) => return Err(error.into()),
    }
    for n in entries {
        ensure_symlink(&shared.join(&n), &shadow.join(&n), &n)?;
    }
    let bundled = shared.join(".tmp/bundled-marketplaces").join(BUNDLED);
    if bundled.exists() {
        std::fs::create_dir_all(shadow.join(".tmp"))?;
        let sp = shadow.join(".tmp/bundled-marketplaces");
        let is_dir =
            std::fs::symlink_metadata(&sp).is_ok_and(|m| !m.file_type().is_symlink() && m.is_dir());
        let (tgt, lnk, nm) = if is_dir {
            (bundled, sp.join(BUNDLED), BUNDLED)
        } else {
            (
                shared.join(".tmp/bundled-marketplaces"),
                sp,
                "bundled-marketplaces",
            )
        };
        ensure_symlink(&tgt, &lnk, nm)?;
    }
    Ok(())
}

fn ensure_symlink(target: &Path, link: &Path, name: &str) -> Result<()> {
    match std::fs::symlink_metadata(link) {
        Ok(m) if m.file_type().is_symlink() => {
            let cur = std::fs::read_link(link)?;
            let res = if cur.is_absolute() {
                cur
            } else {
                link.parent().unwrap_or_else(|| Path::new("")).join(cur)
            };
            if res != target {
                remove_link(link)?;
                link_path(target, link)?;
            }
        }
        Ok(_) => {
            if !REPLACEABLE.contains(&name) {
                return Err(CoreError::Invalid(format!(
                    "Shadow entry '{name}' exists and is not a symlink."
                )));
            }
            let busy = name == "thread-writer-locks"
                && std::fs::read_dir(link).is_ok_and(|es| {
                    es.flatten().any(|e| {
                        let n = e.file_name();
                        let s = n.to_string_lossy();
                        s.ends_with(".lock") && s != ".coordination.lock"
                    })
                });
            if busy {
                tracing::warn!(path = %link.display(), "Keeping active shadow thread-writer-locks");
                return Ok(());
            }
            if link.is_dir() {
                std::fs::remove_dir_all(link)
            } else {
                std::fs::remove_file(link)
            }?;
            link_path(target, link)?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => link_path(target, link)?,
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

fn link_path(target: &Path, link: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link)
    }
    #[cfg(windows)]
    if std::fs::metadata(target).is_ok_and(|m| m.is_dir()) {
        std::os::windows::fs::symlink_dir(target, link)
    } else {
        std::os::windows::fs::symlink_file(target, link)
    }
}

fn remove_link(path: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    if std::fs::metadata(path).is_ok_and(|m| m.is_dir()) {
        return std::fs::remove_dir(path);
    }
    std::fs::remove_file(path)
}

fn verify_package_dir(dir: &Path, target: Option<&str>, version: &str) -> Result<PathBuf> {
    let m_path = dir.join("codex-package.json");
    let m_len = std::fs::metadata(&m_path)
        .map_err(|_| err_u("Missing codex-package.json."))?
        .len();
    unavail(m_len <= 64 * 1024, "codex-package.json is too large.")?;
    let m: Value = serde_json::from_slice(&std::fs::read(&m_path)?)
        .map_err(|_| err_u("Invalid codex-package.json."))?;
    let ok = m["layoutVersion"].as_u64() == Some(1)
        && m["version"].as_str() == Some(version)
        && m["entrypoint"].as_str() == Some(format!("bin/{}", exe_name()).as_str())
        && target.is_none_or(|t| m["target"].as_str() == Some(t));
    unavail(ok, "Package manifest mismatch.")?;
    let exe = dir.join("bin").join(exe_name());
    let meta = std::fs::metadata(&exe).map_err(|_| err_u("Missing codex binary."))?;
    unavail(
        meta.is_file() && meta.len() > 0,
        "Managed Codex binary is empty.",
    )?;
    Ok(exe)
}

fn resolve_managed_executable(data_dir: &Path) -> Option<(String, PathBuf)> {
    let root = data_dir.join("tools/codex");
    let v: Value = serde_json::from_slice(&std::fs::read(root.join("active.json")).ok()?).ok()?;
    let ver = v["version"]
        .as_str()
        .filter(|s| is_safe_version(s))?
        .to_string();
    let exe = verify_package_dir(&root.join("versions").join(&ver), None, &ver).ok()?;
    #[cfg(unix)]
    if std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&exe).ok()?.permissions()) & 0o111
        == 0
    {
        return None;
    }
    Some((ver, exe))
}

fn is_safe_version(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 64
        && !v.contains("..")
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'))
}
fn bad(m: impl std::fmt::Display) -> CoreError {
    CoreError::Invalid(m.to_string())
}
fn err_u(m: impl std::fmt::Display) -> CoreError {
    CoreError::EngineUnavailable(m.to_string())
}

pub fn resolve_codex_executable(program: &str, data_dir: Option<&Path>) -> Result<ResolvedCommand> {
    resolve_engine(program).or_else(|err| {
        if program == "codex"
            && let Some((_v, exe)) = data_dir.and_then(resolve_managed_executable)
        {
            return Ok(ResolvedCommand {
                program: exe.clone(),
                prefix: Vec::new(),
                path: exe,
            });
        }
        Err(err)
    })
}

fn status_row(
    source: &str,
    ver: Option<String>,
    path: Option<PathBuf>,
    phase: &str,
    message: Option<String>,
) -> CodexManagedRuntimeStatus {
    CodexManagedRuntimeStatus {
        source: source.into(),
        installed_version: ver,
        available_version: current_release().map(|r| r.version.into()),
        executable_path: path.map(|p| p.to_string_lossy().into_owned()),
        phase: phase.into(),
        message,
    }
}

pub fn managed_runtime_status(program: &str, data_dir: Option<&Path>) -> CodexManagedRuntimeStatus {
    if let Ok(local) = resolve_engine(program) {
        return status_row("local", None, Some(local.path), "succeeded", None);
    }
    if program == "codex"
        && let Some((v, exe)) = data_dir.and_then(resolve_managed_executable)
    {
        return status_row("managed", Some(v), Some(exe), "succeeded", None);
    }
    let msg = current_release().is_none().then(|| {
        format!(
            "No managed Codex release for {}-{}.",
            std::env::consts::OS,
            std::env::consts::ARCH
        )
    });
    status_row("none", None, None, "idle", msg)
}

pub fn install_managed_archive_bytes(
    data_dir: &Path,
    target: &str,
    version: &str,
    expected_sha256: &str,
    tgz_bytes: &[u8],
) -> Result<CodexManagedRuntimeStatus> {
    req(
        is_safe_version(version)
            && !target.trim().is_empty()
            && tgz_bytes.len() <= MAX_ARCHIVE_BYTES,
        "Invalid archive params or size.",
    )?;
    unavail(
        hex(&Sha256::digest(tgz_bytes)) == expected_sha256.to_ascii_lowercase(),
        "Managed Codex archive failed SHA-256.",
    )?;
    let root = data_dir.join("tools/codex");
    let staging = root.join(format!(".staging-{}", new_id()));
    let runtime_dir = staging.join("runtime");
    std::fs::create_dir_all(&runtime_dir)?;
    let res = (|| -> Result<CodexManagedRuntimeStatus> {
        extract_safe_tgz(tgz_bytes, &runtime_dir)?;
        verify_package_dir(&runtime_dir, Some(target), version)?;
        let dest = root.join("versions").join(version);
        std::fs::create_dir_all(root.join("versions"))?;
        if dest.exists() {
            std::fs::remove_dir_all(&dest)?;
        }
        std::fs::rename(&runtime_dir, &dest)?;
        write_private_atomic(
            &root.join("active.json"),
            &serde_json::to_vec(&json!({ "version": version }))?,
        )?;
        Ok(status_row(
            "managed",
            Some(version.into()),
            Some(dest.join("bin").join(exe_name())),
            "succeeded",
            None,
        ))
    })();
    let _ = std::fs::remove_dir_all(&staging);
    res
}

pub async fn install_managed_codex(
    http: &reqwest::Client,
    data_dir: &Path,
) -> Result<CodexManagedRuntimeStatus> {
    let r = current_release()
        .ok_or_else(|| CoreError::Unsupported("No managed Codex for this platform.".into()))?;
    let res = http
        .get(&r.url)
        .send()
        .await
        .map_err(err_u)?
        .error_for_status()
        .map_err(err_u)?;
    req(
        res.content_length()
            .is_none_or(|len| len <= MAX_ARCHIVE_BYTES as u64),
        "Managed Codex archive exceeds 1 GiB limit.",
    )?;
    let bytes = res.bytes().await.map_err(err_u)?;
    let dir = data_dir.to_path_buf();
    tokio::task::spawn_blocking(move || {
        install_managed_archive_bytes(&dir, r.target, r.version, r.sha256, &bytes)
    })
    .await
    .map_err(|e| CoreError::Internal(e.to_string()))?
}

fn clean_archive_rel(rel: &Path) -> Result<PathBuf> {
    req(!rel.to_string_lossy().contains(['\\', ':']), "Unsafe path.")?;
    let mut clean = PathBuf::new();
    for c in rel.components() {
        match c {
            Component::CurDir => {}
            Component::Normal(p) => clean.push(p),
            _ => return Err(bad("Path traversal.")),
        }
    }
    req(!clean.as_os_str().is_empty(), "Empty archive path.")?;
    Ok(clean)
}

fn extract_safe_tgz(tgz_bytes: &[u8], dest: &Path) -> Result<()> {
    let mut archive = Archive::new(GzDecoder::new(tgz_bytes));
    for (count, entry) in archive.entries().map_err(err_u)?.enumerate() {
        req(
            count < MAX_ARCHIVE_ENTRIES,
            "Codex archive contains too many entries.",
        )?;
        let mut entry = entry.map_err(err_u)?;
        let kind = entry.header().entry_type();
        req(
            !kind.is_symlink()
                && !kind.is_hard_link()
                && matches!(kind, EntryType::Regular | EntryType::Directory),
            "Unsupported archive entry.",
        )?;
        let clean = clean_archive_rel(&entry.path().map_err(bad)?)?;
        let out_path = dest.join(&clean);
        if kind.is_dir() {
            std::fs::create_dir_all(&out_path)?;
            continue;
        }
        if let Some(p) = out_path.parent() {
            std::fs::create_dir_all(p)?;
        }
        std::io::copy(&mut entry, &mut std::fs::File::create(&out_path)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let bin = clean.starts_with("bin")
                || clean.starts_with("codex-path")
                || (entry.header().mode().unwrap_or(0o644) & 0o111 != 0);
            std::fs::set_permissions(
                &out_path,
                std::fs::Permissions::from_mode(if bin { 0o755 } else { 0o644 }),
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[rustfmt::skip]
mod tests {
    use super::*;
    use flate2::{Compression, write::GzEncoder};
    use tar::{Builder, Header};

    fn tgz(entries: &[(&str, &[u8], Option<&str>)]) -> Vec<u8> {
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        {
            let mut tar = Builder::new(&mut gz);
            for (path, data, link) in entries {
                let mut h = Header::new_gnu();
                if let Some(t) = link { h.set_entry_type(EntryType::Symlink); h.set_size(0); h.set_cksum(); tar.append_link(&mut h, path, t).unwrap(); }
                else { h.set_size(data.len() as u64); h.set_mode(0o755); h.set_cksum(); tar.append_data(&mut h, path, *data).unwrap(); }
            }
            tar.finish().unwrap();
        }
        gz.finish().unwrap()
    }

    fn raw_path_tgz(path: &str, data: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut h = Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        h.set_entry_type(EntryType::Regular);
        let mut raw = *h.as_bytes();
        raw[..100].fill(0);
        let name = path.as_bytes();
        raw[..name.len()].copy_from_slice(name);
        raw[148..156].fill(b' ');
        let sum: u32 = raw.iter().map(|&b| b as u32).sum();
        let chk = format!("{sum:06o}\0 ");
        raw[148..156].copy_from_slice(chk.as_bytes());
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(&raw).unwrap();
        gz.write_all(data).unwrap();
        let rem = data.len() % 512;
        if rem != 0 { gz.write_all(&vec![0u8; 512 - rem]).unwrap(); }
        gz.write_all(&[0u8; 1024]).unwrap();
        gz.finish().unwrap()
    }

    #[test]
    fn shadow_home_and_managed_archive() {
        let dir = crate::testing::TempDir::new();
        let (shared, shadow) = (dir.path().join("shared"), shadow_home_dir(dir.path(), "work"));
        assert!(materialize_shadow_home(&shared, &shared).is_err());
        std::fs::create_dir_all(shared.join(".tmp/bundled-marketplaces/openai-bundled")).unwrap();
        std::fs::write(shared.join("config.toml"), "daybreak = true\n").unwrap();
        std::fs::write(shared.join("log"), "x").unwrap();
        std::fs::create_dir_all(&shadow).unwrap();
        std::fs::write(shadow.join("auth.json"), "{\"shadow\":true}").unwrap();
        #[cfg(unix)] std::os::unix::fs::symlink(shared.join("models_cache.json"), shadow.join("models_cache.json")).unwrap();
        materialize_shadow_home(&shared, &shadow).unwrap();
        assert!(!shadow.join("models_cache.json").exists() && !shadow.join("log").exists());
        assert!(std::fs::symlink_metadata(shadow.join("sessions")).unwrap().file_type().is_symlink());
        assert!(std::fs::symlink_metadata(shadow.join("config.toml")).unwrap().file_type().is_file());
        assert_eq!(std::fs::read_to_string(shadow.join("config.toml")).unwrap(), "daybreak = true\n");
        std::fs::write(shared.join("config.toml"), "daybreak = false\n").unwrap();
        materialize_shadow_home(&shared, &shadow).unwrap();
        assert_eq!(std::fs::read_to_string(shadow.join("config.toml")).unwrap(), "daybreak = true\n");
        assert!(shadow.join(".tmp/bundled-marketplaces/openai-bundled").exists());
        assert!(codex_home_launch_args(&shadow)[1].to_string_lossy().contains("marketplaces.openai-bundled.source="));
        let bin = format!("bin/{}", exe_name());
        let mf = serde_json::json!({"layoutVersion":1,"version":"0.166.0","target":"aarch64-apple-darwin","entrypoint":bin}).to_string();
        let good = tgz(&[("codex-package.json", mf.as_bytes(), None), (&bin, b"#!/bin/sh\n", None)]);
        let run = |sha: &str, b: &[u8]| install_managed_archive_bytes(dir.path(), "aarch64-apple-darwin", "0.166.0", sha, b);
        let (evil, lnk) = (raw_path_tgz("../escape", b"x"), tgz(&[("bin/codex", b"", Some("/etc/passwd"))]));
        assert!(run("00", &good).is_err() && run(&hex(&Sha256::digest(&evil)), &evil).is_err() && run(&hex(&Sha256::digest(&lnk)), &lnk).is_err());
        assert_eq!(run(&hex(&Sha256::digest(&good)), &good).unwrap().source, "managed");
        assert!(resolve_managed_executable(dir.path()).unwrap().1.ends_with(exe_name()));
    }

    #[cfg(unix)]
    #[test]
    fn shadow_home_migrates_an_old_config_symlink_into_a_private_copy() {
        let dir = crate::testing::TempDir::new();
        let (shared, shadow) = (dir.path().join("shared"), shadow_home_dir(dir.path(), "work"));
        std::fs::create_dir_all(&shared).unwrap();
        std::fs::write(shared.join("config.toml"), "model = \"shared-model\"\n").unwrap();
        std::fs::create_dir_all(&shadow).unwrap();
        std::os::unix::fs::symlink(shared.join("config.toml"), shadow.join("config.toml")).unwrap();
        materialize_shadow_home(&shared, &shadow).unwrap();
        assert!(std::fs::symlink_metadata(shadow.join("config.toml")).unwrap().file_type().is_file());
        assert_eq!(std::fs::read_to_string(shadow.join("config.toml")).unwrap(), "model = \"shared-model\"\n");
        std::fs::write(shared.join("config.toml"), "model = \"changed\"\n").unwrap();
        materialize_shadow_home(&shared, &shadow).unwrap();
        assert_eq!(
            std::fs::read_to_string(shadow.join("config.toml")).unwrap(),
            "model = \"shared-model\"\n",
            "the migrated copy stays isolated from later shared edits"
        );
    }
}
