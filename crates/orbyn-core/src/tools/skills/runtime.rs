//! Non-executing helper runtime readiness probe for skill scripts.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs;
use std::io::Read;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OptionalHelper {
    pub relative_path: String,
    pub runtime: String,
    pub available: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillRuntimeReadiness {
    pub ready: bool,
    pub missing_runtimes: Vec<String>,
    pub optional_helpers: Vec<OptionalHelper>,
}

/// Probe helper script readiness across regular scripts inside `skill_dir`.
pub fn probe_skill_runtime_readiness(
    skill_dir: &Path,
    path_env: Option<&OsStr>,
) -> SkillRuntimeReadiness {
    let (mut files, mut stack, mut n) = (Vec::new(), vec![skill_dir.to_path_buf()], 0usize);
    while let Some(dir) = stack.pop() {
        let entries = fs::read_dir(&dir).into_iter().flatten().flatten();
        for entry in entries.take(10_000 - n) {
            n += 1;
            let p = entry.path();
            if let Ok(m) = fs::symlink_metadata(&p) {
                if m.file_type().is_dir() {
                    stack.push(p);
                } else if m.file_type().is_file()
                    && let Some(s) = p.strip_prefix(skill_dir).ok().and_then(Path::to_str)
                {
                    files.push(s.replace('\\', "/"));
                }
            }
        }
    }
    files.sort();
    probe_referenced_runtime_readiness(skill_dir, &files, path_env)
}

/// Probe helper script readiness for specific skill-relative file paths.
pub fn probe_referenced_runtime_readiness(
    skill_dir: &Path,
    referenced_files: &[String],
    path_env: Option<&OsStr>,
) -> SkillRuntimeReadiness {
    let env = path_env.map(OsStr::to_os_string);
    let env = env.or_else(|| std::env::var_os("PATH"));
    let mut dirs = Vec::new();
    if let Some(v) = env.as_deref().filter(|v| !v.is_empty()) {
        dirs.extend(std::env::split_paths(v).filter(|d| !d.as_os_str().is_empty()));
    }
    let (mut cache, mut miss, mut helpers) = (BTreeMap::new(), BTreeSet::new(), Vec::new());
    for rel in referenced_files {
        let Some(rt) = regular_no_symlinks(skill_dir, rel)
            .as_deref()
            .and_then(detect_script_runtime)
        else {
            continue;
        };
        let ok = *cache
            .entry(rt.clone())
            .or_insert_with(|| dirs.iter().any(|d| is_exec(d, &rt)));
        if !ok {
            miss.insert(rt.clone());
        }
        helpers.push(OptionalHelper {
            relative_path: rel.clone(),
            runtime: rt,
            available: ok,
        });
    }
    helpers.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    SkillRuntimeReadiness {
        ready: miss.is_empty(),
        missing_runtimes: miss.into_iter().collect(),
        optional_helpers: helpers,
    }
}

fn regular_no_symlinks(root: &Path, rel: &str) -> Option<PathBuf> {
    if rel.is_empty() || rel.contains('\\') {
        return None;
    }
    let (mut cur, mut parts) = (root.to_path_buf(), rel.split('/').peekable());
    while let Some(seg) = parts.next() {
        if matches!(seg, "" | "." | "..") || seg.as_bytes().get(1) == Some(&b':') {
            return None;
        }
        cur.push(seg);
        let ft = fs::symlink_metadata(&cur).ok()?.file_type();
        if ![ft.is_file(), ft.is_dir()][usize::from(parts.peek().is_some())] {
            return None;
        }
    }
    Some(cur)
}

fn detect_script_runtime(path: &Path) -> Option<String> {
    let ext = path.extension().and_then(OsStr::to_str);
    let ext = ext.map(str::to_ascii_lowercase);
    let fallback = match ext.as_deref() {
        Some("py") => Some("python3"),
        Some("mjs" | "js") => Some("node"),
        Some("sh") => Some("sh"),
        None => None,
        Some(_) => return None,
    };
    let mut buf = [0u8; 256];
    let shebang = (|| {
        let n = fs::File::open(path).ok()?.read(&mut buf).ok()?;
        let first = buf[..n].split(|&b| b == b'\n').next()?;
        let line = std::str::from_utf8(first.strip_suffix(b"\r").unwrap_or(first)).ok()?;
        let mut parts = line.strip_prefix("#!")?.split_whitespace();
        let base = Path::new(parts.next()?).file_name()?.to_str()?;
        let tok = match base {
            "env" => parts.find(|p| !p.starts_with('-'))?,
            b => b,
        };
        let arg = Path::new(tok).file_name()?.to_str()?;
        let ok = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.');
        (!arg.is_empty() && arg.bytes().all(ok)).then(|| arg.to_owned())
    })();
    shebang.or_else(|| fallback.map(str::to_owned))
}

#[cfg(unix)]
fn is_exec(dir: &Path, program: &str) -> bool {
    fs::metadata(dir.join(program))
        .is_ok_and(|m| m.is_file() && (m.permissions().mode() & 0o111 != 0))
}

#[cfg(windows)]
fn is_exec(dir: &Path, program: &str) -> bool {
    let direct = dir.join(program);
    if direct.extension().is_some() && fs::metadata(&direct).is_ok_and(|m| m.is_file()) {
        return true;
    }
    let exts = std::env::var_os("PATHEXT").unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".into());
    exts.to_string_lossy().split(';').any(|ext| {
        let e = ext.trim();
        !e.is_empty() && fs::metadata(dir.join(format!("{program}{e}"))).is_ok_and(|m| m.is_file())
    })
}

#[cfg(not(any(unix, windows)))]
fn is_exec(dir: &Path, program: &str) -> bool {
    fs::metadata(dir.join(program)).is_ok_and(|m| m.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    fn write_exec(bin: &Path, name: &str) {
        let ext = if cfg!(windows) { ".cmd" } else { "" };
        let file = bin.join(format!("{name}{ext}"));
        fs::write(&file, "exit 99\n").unwrap();
        #[cfg(unix)]
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn probe_reports_missing_on_empty_path_and_ready_on_temp_path() {
        let dir = TempDir::new();
        let (skill, bin) = (dir.path().join("skills/demo"), dir.path().join("bin"));
        fs::create_dir_all(skill.join("scripts")).unwrap();
        fs::create_dir_all(&bin).unwrap();
        let sentinel = dir.path().join("must-not-exist");
        let py = format!("open({sentinel:?},'w')\n");
        let sh = [b"#!/usr/bin/env bash\n".as_slice(), &[b'#'; 240], &[0xff]].concat();
        fs::write(skill.join("scripts/check.py"), py).unwrap();
        fs::write(skill.join("scripts/render.mjs"), "process.exit(99);\n").unwrap();
        fs::write(skill.join("scripts/run.sh"), sh).unwrap();
        let e = probe_skill_runtime_readiness(&skill, Some(OsStr::new("")));
        assert!(!e.ready && e.missing_runtimes == ["bash", "node", "python3"]);
        assert!(e.optional_helpers.len() == 3 && e.optional_helpers.iter().all(|h| !h.available));
        fs::write(bin.join("python3"), "not executable\n").unwrap();
        write_exec(&bin, "node");
        write_exec(&bin, "bash");
        #[cfg(unix)]
        {
            let p = probe_skill_runtime_readiness(&skill, Some(bin.as_os_str()));
            assert!(!p.ready && p.missing_runtimes == ["python3"]);
            fs::write(dir.path().join("leak.py"), "print(1)\n").unwrap();
            std::os::unix::fs::symlink(dir.path(), skill.join("link")).unwrap();
            let s = probe_referenced_runtime_readiness(&skill, &["link/leak.py".into()], None);
            assert!(s.ready && s.optional_helpers.is_empty());
        }
        write_exec(&bin, "python3");
        let r = probe_skill_runtime_readiness(&skill, Some(bin.as_os_str()));
        assert!(r.ready && r.missing_runtimes.is_empty() && !sentinel.exists());
        assert!(r.optional_helpers.len() == 3 && r.optional_helpers.iter().all(|h| h.available));
    }
}
