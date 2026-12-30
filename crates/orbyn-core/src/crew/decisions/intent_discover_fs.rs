//! Read-only bounded manifest and hardened Git readers for intent auto-discovery.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path};

use orbyn_contracts::{
    AlwaysOnObservation, AlwaysOnObservationKind as ObsKind, CrewDecisionVersion,
    DecisionScopeKind as ScopeKind,
};
use orbyn_crew::intent_debugger::{ConstraintValue::Condition, DecisionPremise, SourceCitation};

use super::{DiscoveredIntentContext, clean, norm_file};
use crate::crew::decisions::normalize_path;
use crate::error::{CoreError, Result};
use crate::source_control::git::git_hardened_output_capped;

const MAX_BYTES: usize = 256 * 1024;
const MAX_GIT: usize = 64 * 1024;

pub(super) type DepEntry = (&'static str, String, String, String, String);

pub(super) fn run_git_sync<F: std::future::Future<Output = Result<T>> + Send, T: Send>(
    fut: F,
) -> Result<T> {
    let exec = || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        rt.map_err(|e| CoreError::Internal(e.to_string()))?
            .block_on(fut)
    };
    if tokio::runtime::Handle::try_current().is_ok() {
        let res = std::thread::scope(|s| s.spawn(exec).join());
        res.map_err(|_| CoreError::Internal("git thread panicked".into()))?
    } else {
        exec()
    }
}

pub(super) async fn discover_git(
    root: &Path,
) -> Result<(Option<String>, Vec<String>, Vec<String>)> {
    let (mut head, mut changed, mut srcs) = (None, Vec::new(), Vec::new());
    if let Ok((st, bytes)) = git_hardened_output_capped(root, &["rev-parse", "HEAD"], 4096).await
        && st.success()
    {
        let rev = clean(&String::from_utf8_lossy(&bytes), "");
        if !rev.is_empty() {
            srcs.push(format!("git:head:{rev}"));
            head = Some(rev);
        }
    }
    let cmds: &[(&[&str], bool, &str)] = &[
        (
            &["diff", "--name-only", "HEAD~1..HEAD"],
            false,
            "git:diff:HEAD~1..HEAD",
        ),
        (&["status", "--porcelain"], true, "git:status"),
    ];
    for &(args, por, lbl) in cmds {
        let Ok((st, bytes)) = git_hardened_output_capped(root, args, MAX_GIT).await else {
            continue;
        };
        if !st.success() {
            continue;
        }
        srcs.push(lbl.into());
        for raw in String::from_utf8_lossy(&bytes).lines() {
            let t = if por {
                raw.get(3..).unwrap_or("").trim()
            } else {
                raw.trim()
            };
            let line = if por {
                t.rsplit_once(" -> ").map_or(t, |(_, d)| d.trim())
            } else {
                t
            };
            let norm = normalize_path(line);
            if !norm.is_empty() && changed.len() < 16 && !changed.contains(&norm) {
                changed.push(norm);
            }
        }
    }
    Ok((head, changed, srcs))
}

pub(super) fn discover_manifests(
    canon_root: &Path,
    ver: &CrewDecisionVersion,
    dec_cit: Option<&SourceCitation>,
    open_obs: &[&AlwaysOnObservation],
    ctx: &mut DiscoveredIntentContext,
) {
    let mut paths = vec!["Cargo.toml".to_owned(), "package.json".to_owned()];
    for s in &ver.scopes {
        if s.scope_kind == ScopeKind::RepoPath && paths.len() < 8 {
            let t = s.scope_value.trim();
            let n = normalize_path(t);
            if matches!(norm_file(&n), "cargo.toml" | "package.json")
                && !paths.iter().any(|p| p == t)
            {
                paths.push(t.into());
            }
        }
    }
    let mut deps = BTreeMap::new();
    for rel in paths {
        if let Some(body) = read_bounded(canon_root, &rel) {
            ctx.src(&format!("manifest:{rel}"));
            parse_manifest(&rel, &body, &mut deps);
        }
    }
    let dep_obs: Vec<&AlwaysOnObservation> = open_obs
        .iter()
        .copied()
        .filter(|o| o.kind == ObsKind::DependencyCompat)
        .collect();
    let mut targets: Vec<(String, Option<String>)> = ver
        .scopes
        .iter()
        .filter(|s| s.scope_kind == ScopeKind::Dependency)
        .map(|s| split_dep(&s.scope_value))
        .filter(|(n, _)| !n.is_empty())
        .collect();
    for obs in &dep_obs {
        let k = obs.source_key.trim();
        if !k.is_empty() && !targets.iter().any(|(n, _)| n.eq_ignore_ascii_case(k)) {
            targets.push((k.into(), None));
        }
    }
    let mut seen = Vec::new();
    for (name, inline) in targets {
        let key = name.to_ascii_lowercase();
        if seen.contains(&key) {
            continue;
        }
        seen.push(key.clone());
        let Some((eco, file, dname, live_ver, sum)) = deps.get(&key) else {
            continue;
        };
        ctx.src(&format!("manifest:{file}:{eco}:{dname}@{sum}"));
        let exp = inline.or_else(|| find_ver_in_decision(ver, &key));
        let compat = dep_obs
            .iter()
            .copied()
            .find(|o| o.source_key.trim().eq_ignore_ascii_case(&key));
        let live = live_ver.trim_start_matches(['=', '^', '~', 'v']);
        let norm_exp = exp
            .as_deref()
            .map(|e| e.trim_start_matches(['=', '^', '~', 'v']));
        let cond = |s: String| Condition(clean(&s, "dep"));
        let (orig, obs) = match (norm_exp, compat) {
            (Some(e), None) if live == e => {
                let c = cond(format!("{dname}={e}"));
                (c.clone(), Some(c))
            }
            (Some(e), _) => (
                cond(format!("{dname}={e}")),
                Some(cond(format!("{dname}={sum}"))),
            ),
            (None, Some(o)) => {
                let r = clean(&ver.origin_revision, "origin");
                (
                    cond(format!("{dname} compatible at {r}")),
                    Some(cond(format!("{dname}={sum} ({})", o.summary))),
                )
            }
            (None, None) => (cond(format!("{dname} declared in {file}")), None),
        };
        ctx.premises.push(DecisionPremise {
            id: clean(&format!("dep-{dname}"), "dep-constraint"),
            description: clean(
                &format!("Declared {eco} dependency {dname} in {file}"),
                "dep",
            ),
            original_constraint: orig,
            observed_constraint: obs,
            citation: dec_cit.cloned(),
        });
    }
}

fn split_dep(raw: &str) -> (String, Option<String>) {
    let t = raw.trim();
    for sep in ["==", ">=", "<=", "=", ":", " "] {
        if let Some((l, r)) = t.split_once(sep) {
            let v = r.trim().trim_start_matches(['=', 'v']).trim();
            if !l.trim().is_empty() && !v.is_empty() {
                return (l.trim().into(), Some(v.into()));
            }
        }
    }
    if let Some((l, r)) = t.rsplit_once('@') {
        let v = r.trim().trim_start_matches(['=', 'v']).trim();
        if !l.trim().is_empty() && !v.is_empty() {
            return (l.trim().into(), Some(v.into()));
        }
    }
    (t.into(), None)
}

fn find_ver_in_decision(ver: &CrewDecisionVersion, key: &str) -> Option<String> {
    let lines = ver
        .assumptions
        .iter()
        .chain(&ver.invalidation_conditions)
        .chain([&ver.rule_summary, &ver.rationale]);
    for line in lines {
        let Some(pos) = line.to_ascii_lowercase().find(key) else {
            continue;
        };
        let rest = line[pos + key.len()..]
            .trim_start_matches([' ', '=', '@', ':', '^', '~', '<', '>', '"', '\'']);
        let tok: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'))
            .collect();
        if tok.chars().any(|c| c.is_ascii_digit()) && tok.contains('.') {
            return Some(tok);
        }
    }
    None
}

fn read_bounded(canon_root: &Path, rel: &str) -> Option<String> {
    let t = rel.trim();
    let p = Path::new(t);
    if t.is_empty()
        || t.chars().any(char::is_control)
        || p.is_absolute()
        || !p.components().all(|c| matches!(c, Component::Normal(_)))
    {
        return None;
    }
    let cand = canon_root.join(t);
    let meta = std::fs::symlink_metadata(&cand).ok()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() || meta.len() > MAX_BYTES as u64
    {
        return None;
    }
    let file = crate::util::canonicalize(&cand).ok()?;
    if !file.starts_with(canon_root) || !file.is_file() {
        return None;
    }
    let mut buf = Vec::new();
    std::fs::File::open(&file)
        .ok()?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut buf)
        .ok()?;
    (buf.len() <= MAX_BYTES)
        .then(|| String::from_utf8(buf).ok())
        .flatten()
}

fn parse_manifest(path: &str, text: &str, out: &mut BTreeMap<String, DepEntry>) {
    if normalize_path(path).ends_with("cargo.toml") {
        let Ok(doc) = text.parse::<toml_edit::DocumentMut>() else {
            return;
        };
        let mut tbls: Vec<&dyn toml_edit::TableLike> =
            ["dependencies", "dev-dependencies", "build-dependencies"]
                .into_iter()
                .filter_map(|k| doc.get(k)?.as_table_like())
                .collect();
        if let Some(ws) = doc
            .get("workspace")
            .and_then(|v| v.get("dependencies"))
            .and_then(|v| v.as_table_like())
        {
            tbls.push(ws);
        }
        if let Some(tgts) = doc.get("target").and_then(|v| v.as_table_like()) {
            for (_, item) in tgts.iter() {
                if let Some(t) = item.get("dependencies").and_then(|v| v.as_table_like()) {
                    tbls.push(t);
                }
            }
        }
        for tbl in tbls {
            for (name, item) in tbl.iter() {
                let (ver, sum) = cargo_spec(item);
                out.entry(name.to_ascii_lowercase()).or_insert((
                    "cargo",
                    path.into(),
                    name.into(),
                    ver,
                    sum,
                ));
            }
        }
    } else if let Ok(val) = serde_json::from_str::<serde_json::Value>(text) {
        for sec in ["dependencies", "devDependencies", "peerDependencies"] {
            let Some(obj) = val.get(sec).and_then(|v| v.as_object()) else {
                continue;
            };
            for (name, spec) in obj {
                if let Some(v) = spec.as_str() {
                    out.entry(name.to_ascii_lowercase()).or_insert((
                        "npm",
                        path.into(),
                        name.clone(),
                        v.into(),
                        v.into(),
                    ));
                }
            }
        }
    }
}

fn cargo_spec(item: &toml_edit::Item) -> (String, String) {
    if let Some(v) = item.as_str() {
        return (v.to_owned(), v.to_owned());
    }
    let Some(s) = item.as_table_like() else {
        return ("unspecified".into(), "unspecified".into());
    };
    let v = s
        .get("version")
        .and_then(|x| x.as_str())
        .map(str::to_owned)
        .or_else(|| {
            s.get("workspace")
                .and_then(|x| x.as_bool())
                .filter(|b| *b)
                .map(|_| "workspace".into())
        })
        .unwrap_or_else(|| "unspecified".into());
    let f: Vec<&str> = s
        .get("features")
        .and_then(|x| x.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str()).collect())
        .unwrap_or_default();
    let sum = if f.is_empty() {
        v.clone()
    } else {
        format!("{v}[{}]", f.join(","))
    };
    (v, sum)
}
