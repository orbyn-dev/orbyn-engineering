use std::collections::HashMap;
use std::hash::Hash;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use orbyn_util::error::Result;
use orbyn_util::util::{account_home, canonicalize};

use super::exec::{EMPTY_TREE, uncached_converter_overrides, uncached_no_attributes};

const MAX_ENTRIES: usize = 256;
const MAX_CFG: u64 = 64 * 1024;
type BytesOpt = Option<Vec<u8>>;
type OverrideMap = HashMap<(PathBuf, PathBuf), (Vec<BytesOpt>, Vec<String>)>;

const HIT: u8 = 0;
const MISS: u8 = 1;
const BYPASS: u8 = 2;

#[derive(Default)]
struct Cache {
    attr_oids: Mutex<HashMap<PathBuf, (BytesOpt, String)>>,
    overrides: Mutex<OverrideMap>,
    globals: bool,
}

static GLOBAL: LazyLock<Cache> = LazyLock::new(|| Cache {
    globals: true,
    ..Default::default()
});

fn get_if<K: Eq + Hash, B: PartialEq, V: Clone>(
    m: &Mutex<HashMap<K, (B, V)>>,
    k: &K,
    b: &B,
) -> Option<V> {
    m.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(k)
        .filter(|(c, _)| c == b)
        .map(|(_, v)| v.clone())
}

fn put<K: Eq + Hash, V>(m: &Mutex<HashMap<K, V>>, k: K, v: V) {
    let mut g = m.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if g.len() >= MAX_ENTRIES && !g.contains_key(&k) {
        g.clear();
    }
    g.insert(k, v);
}

fn has_blocking_env() -> bool {
    std::env::vars_os().any(|(k, _)| blocks_cache(&k))
}

fn blocks_cache(key: &std::ffi::OsStr) -> bool {
    let u = key.to_string_lossy().to_ascii_uppercase();
    u == "GIT_CONFIG" || u.starts_with("GIT_CONFIG_") || u == "GIT_CEILING_DIRECTORIES"
}

fn read_bounded(path: &Path, max: u64) -> Option<BytesOpt> {
    match std::fs::metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(None),
        Ok(m) if m.is_file() && m.len() <= max => {}
        _ => return None,
    }
    let file = std::fs::File::open(path).ok()?;
    let fm = file.metadata().ok()?;
    let mut buf =
        (fm.is_file() && fm.len() <= max).then(|| Vec::with_capacity(fm.len() as usize))?;
    file.take(max + 1).read_to_end(&mut buf).ok()?;
    (buf.len() as u64 <= max).then_some(Some(buf))
}

fn rel(base: &Path, raw: &str) -> Option<PathBuf> {
    let p = Path::new(raw.trim());
    (!p.as_os_str().is_empty())
        .then(|| canonicalize(&base.join(p)).ok())
        .flatten()
}

pub(super) fn resolve_git_dirs(cwd: &Path) -> Option<(PathBuf, PathBuf)> {
    for anc in canonicalize(cwd).ok()?.ancestors() {
        if anc.join("HEAD").is_file()
            && (anc.join("objects").is_dir() || anc.join("commondir").is_file())
        {
            return None;
        }
        let dot_git = anc.join(".git");
        let meta = match std::fs::metadata(&dot_git) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Ok(m) => m,
            Err(_) => return None,
        };
        let gd = if meta.is_dir() {
            canonicalize(&dot_git).ok()?
        } else if meta.is_file() {
            let b = read_bounded(&dot_git, 4096)??;
            let raw = std::str::from_utf8(&b).ok()?.lines().next()?.trim();
            rel(anc, raw.strip_prefix("gitdir:")?)?
        } else {
            return None;
        };
        let cd = match read_bounded(&gd.join("commondir"), 4096)? {
            Some(b) => rel(&gd, std::str::from_utf8(&b).ok()?)?,
            None => gd.clone(),
        };
        let head_ok = read_bounded(&gd.join("HEAD"), 256)
            .flatten()
            .is_some_and(|b| {
                let s = b.trim_ascii_end();
                s.strip_prefix(b"ref:")
                    .is_some_and(|r| r.trim_ascii_start().starts_with(b"refs/"))
                    || (matches!(s.len(), 40 | 64) && s.iter().all(u8::is_ascii_hexdigit))
            });
        return (head_ok && cd.join("objects").is_dir() && cd.join("refs").is_dir())
            .then_some((gd, cd));
    }
    None
}

fn valid_abs(v: std::ffi::OsString) -> Option<PathBuf> {
    let p = PathBuf::from(&v);
    (!v.is_empty() && p.is_absolute()).then_some(p)
}

fn resolve_home() -> Option<PathBuf> {
    if let Some(h) = std::env::var_os("HOME") {
        return valid_abs(h);
    }
    #[cfg(windows)]
    {
        if let (Some(d), Some(p)) = (std::env::var_os("HOMEDRIVE"), std::env::var_os("HOMEPATH")) {
            let j = PathBuf::from(format!("{}{}", d.to_string_lossy(), p.to_string_lossy()));
            return (!d.is_empty() && !p.is_empty() && j.is_absolute()).then_some(j);
        }
        if let Some(u) = std::env::var_os("USERPROFILE") {
            return valid_abs(u);
        }
    }
    account_home().filter(|p| p.is_absolute())
}

fn git_prefix() -> Option<PathBuf> {
    let name = if cfg!(windows) { "git.exe" } else { "git" };
    let exe = std::env::split_paths(&std::env::var_os("PATH")?)
        .find_map(|d| canonicalize(&d.join(name)).ok().filter(|p| p.is_file()))?;
    Some(exe.parent()?.parent()?.to_path_buf())
}

fn config_paths(gd: &Path, cd: &Path, globals: bool) -> Option<Vec<PathBuf>> {
    let mut out = vec![cd.join("config"), gd.join("config.worktree")];
    if !globals {
        return Some(out);
    }
    let home = resolve_home()?;
    out.push(home.join(".gitconfig"));
    let xdg = match std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        Some(v) => valid_abs(v)?.join("git/config"),
        None => home.join(".config/git/config"),
    };
    out.push(xdg);
    #[cfg(unix)]
    {
        out.push("/etc/gitconfig".into());
        out.push("/opt/homebrew/etc/gitconfig".into());
        out.push("/usr/local/etc/gitconfig".into());
        out.extend(git_prefix().map(|p| p.join("etc/gitconfig")));
    }
    #[cfg(windows)]
    {
        let pd = valid_abs(std::env::var_os("ProgramData")?)?;
        let pfx = git_prefix()?;
        out.extend([
            pd.join(r"Git\config"),
            pfx.join(r"etc\gitconfig"),
            pfx.join(r"mingw64\etc\gitconfig"),
        ]);
        out.extend(pfx.parent().map(|p| p.join(r"etc\gitconfig")));
    }
    Some(out)
}

fn has_ci(h: &[u8], n: &[u8]) -> bool {
    h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
}

fn snap(paths: &[PathBuf]) -> Option<Vec<BytesOpt>> {
    paths.iter().map(|p| read_bounded(p, MAX_CFG)).collect()
}

impl Cache {
    async fn attr(&self, cwd: &Path, dirs: Option<&(PathBuf, PathBuf)>) -> Result<(String, u8)> {
        let prep = dirs
            .filter(|_| !has_blocking_env())
            .and_then(|(_, cd)| read_bounded(&cd.join("config"), MAX_CFG).map(|c| (cd, c)));
        let Some((cd, cfg)) = prep else {
            return Ok((uncached_no_attributes(cwd).await?, BYPASS));
        };
        if let Some(oid) = get_if(&self.attr_oids, cd, &cfg) {
            return Ok((oid, HIT));
        }
        let inc = cfg.as_deref().is_some_and(|b| has_ci(b, b"[include"));
        let oid = match cfg.as_deref() {
            Some(b) if !inc && !has_ci(b, b"objectformat") => EMPTY_TREE.into(),
            _ => uncached_no_attributes(cwd).await?,
        };
        if !inc && read_bounded(&cd.join("config"), MAX_CFG).as_ref() == Some(&cfg) {
            put(&self.attr_oids, cd.clone(), (cfg, oid.clone()));
        }
        Ok((oid, if inc { BYPASS } else { MISS }))
    }

    async fn overrides(&self, cwd: &Path, dirs: Option<&(PathBuf, PathBuf)>) -> (Vec<String>, u8) {
        let prep = dirs.filter(|_| !has_blocking_env()).and_then(|(gd, cd)| {
            let paths = config_paths(gd, cd, self.globals)?;
            let before = snap(&paths)?;
            let inc = before.iter().flatten().any(|b| has_ci(b, b"[include"));
            (!inc).then_some(((gd.clone(), cd.clone()), paths, before))
        });
        let Some((key, paths, before)) = prep else {
            return (uncached_converter_overrides(cwd).await.0, BYPASS);
        };
        if let Some(ov) = get_if(&self.overrides, &key, &before) {
            return (ov, HIT);
        }
        let (ov, ok) = uncached_converter_overrides(cwd).await;
        if ok && snap(&paths).as_ref() == Some(&before) {
            put(&self.overrides, key, (before, ov.clone()));
        }
        (ov, MISS)
    }
}

pub(super) async fn no_attributes(cwd: &Path) -> Result<String> {
    Ok(GLOBAL.attr(cwd, resolve_git_dirs(cwd).as_ref()).await?.0)
}

pub(super) async fn preflight(cwd: &Path) -> Result<(Vec<String>, String)> {
    let dirs = resolve_git_dirs(cwd);
    let (ov, _) = GLOBAL.overrides(cwd, dirs.as_ref()).await;
    let (attr, _) = GLOBAL.attr(cwd, dirs.as_ref()).await?;
    Ok((ov, attr))
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_util::testing::{TempDir, run_git};

    #[tokio::test]
    async fn cache_security_invariants() {
        // CI can inject Git config that intentionally disables caching. Isolate the
        // cacheable case without changing the environment of concurrent tests.
        if has_blocking_env() {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            for (key, _) in std::env::vars_os().filter(|(key, _)| blocks_cache(key)) {
                child.env_remove(key);
            }
            let output = child
                .args([
                    "--exact",
                    "git::hardening_cache::tests::cache_security_invariants",
                ])
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed"),
                "{stdout}"
            );
            return;
        }
        let check = |res: (Vec<String>, u8), st, k: &str| {
            assert!(res.1 == st && res.0.windows(2).any(|w| w == ["-c", k]));
        };
        let w = |p: &Path, s: &str| std::fs::write(p, s).unwrap();
        let (dir, c) = (TempDir::new(), Cache::default());
        let p = dir.path();
        run_git(p, &["init", "-q"]);
        run_git(p, &["config", "filter.aaaa.clean", "cat"]);
        let (d, cfg) = (resolve_git_dirs(p), p.join(".git/config"));
        let r = d.as_ref();
        assert_eq!(c.attr(p, r).await.unwrap(), (EMPTY_TREE.into(), MISS));
        assert_eq!(c.attr(p, r).await.unwrap(), (EMPTY_TREE.into(), HIT));
        let base = c.overrides(p, r).await;
        check(base.clone(), MISS, "filter.aaaa.clean=");
        assert_eq!(c.overrides(p, r).await, (base.0, HIT));
        let mt = std::fs::metadata(&cfg).unwrap().modified().unwrap();
        let sw = std::fs::read_to_string(&cfg).unwrap();
        w(&cfg, &sw.replace("aaaa", "evil"));
        let f = std::fs::File::options().write(true).open(&cfg).unwrap();
        f.set_modified(mt).unwrap();
        drop(f); // Git must be able to replace the config on Windows.
        check(c.overrides(p, r).await, MISS, "filter.evil.clean=");
        let (extra, sub) = (p.join(".git/extra.cfg"), p.join("sub"));
        run_git(p, &["config", "include.path", "extra.cfg"]);
        w(&extra, "");
        assert_eq!(c.overrides(p, r).await.1, BYPASS);
        w(&extra, "[filter \"inc\"]\n\tclean = cat\n");
        check(c.overrides(p, r).await, BYPASS, "filter.inc.clean=");
        std::fs::create_dir_all(sub.join(".git/objects")).unwrap();
        w(&sub.join(".git/HEAD"), "");
        assert!(resolve_git_dirs(&sub).is_none());
        std::fs::create_dir_all(sub.join(".git/refs")).unwrap();
        w(&sub.join(".git/HEAD"), " ref: refs/heads/main\n");
        assert!(resolve_git_dirs(&sub).is_none() && c.overrides(&sub, None).await.1 == BYPASS);
    }
}
