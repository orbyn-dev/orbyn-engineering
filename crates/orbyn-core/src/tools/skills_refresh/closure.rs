//! Mandatory vs optional skill asset closure validation for a library tree.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::Path;

use crate::error::Result;

use super::validate::{MAX_REFERENCED_BYTES, MAX_SKILL_BYTES, read_bounded_regular, refused};
use super::walk::KEPT_ROOT_FILES;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptionalAssetKind {
    ExternalUrl,
    Placeholder,
    OutsideBundle,
    VendoredUpstream,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClosureDiagnostic {
    pub source: String,
    pub target: String,
    pub kind: OptionalAssetKind,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LibraryClosureReport {
    pub mandatory_assets: BTreeSet<String>,
    pub optional_diagnostics: Vec<ClosureDiagnostic>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LibraryClosureInspection {
    pub missing_by_skill: BTreeMap<String, Vec<String>>,
    pub optional_counts: BTreeMap<String, usize>,
}

pub(crate) fn inspect_skill_closure(root: &Path) -> LibraryClosureInspection {
    let mut out = LibraryClosureInspection::default();
    let listed: BTreeSet<String> = fs::read(root.join("skills/catalog.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|j| j["skills"].as_array().cloned())
        .into_iter()
        .flatten()
        .filter_map(|s| s["name"].as_str().map(str::to_owned))
        .collect();
    if let Ok(report) = walk_closure(root, &listed, Some(&mut out)) {
        for diag in report.optional_diagnostics {
            if let Some(o) = skill_owner(&diag.source) {
                *out.optional_counts.entry(o.to_owned()).or_insert(0) += 1;
            }
        }
    }
    out
}

fn skill_owner(src: &str) -> Option<&str> {
    src.strip_prefix("skills/")?.split('/').next()
}

/// Validate mandatory asset closure for every cataloged skill in `root`.
pub(crate) fn validate_library_closure(
    root: &Path,
    listed: &BTreeSet<String>,
) -> Result<LibraryClosureReport> {
    walk_closure(root, listed, None)
}

fn walk_closure(
    root: &Path,
    listed: &BTreeSet<String>,
    mut inspect: Option<&mut LibraryClosureInspection>,
) -> Result<LibraryClosureReport> {
    use OptionalAssetKind::*;
    let root = root
        .canonicalize()
        .map_err(|_| refused("the library root cannot be resolved"))?;
    let mut report = LibraryClosureReport::default();
    report.mandatory_assets.insert("AGENTS.md".into());
    report.mandatory_assets.insert("skills/catalog.json".into());
    let (mut visited, mut queue) = (BTreeSet::new(), VecDeque::new());
    for skill in listed {
        let entry = format!("skills/{skill}/SKILL.md");
        report.mandatory_assets.insert(entry.clone());
        visited.insert(entry.clone());
        queue.push_back((entry, vec!["skills".into(), skill.clone()], true));
    }
    macro_rules! or_issue {
        (fail: $src:expr, $rel:expr, $msg:expr) => {
            or_issue!(Err(refused($msg)), $src, $rel)
        };
        ($expr:expr, $src:expr, $rel:expr) => {
            match $expr {
                Ok(v) => v,
                Err(err) => {
                    let Some(out) = inspect.as_deref_mut() else {
                        return Err(err);
                    };
                    if let Some(o) = skill_owner($src) {
                        let list = out.missing_by_skill.entry(o.to_owned()).or_default();
                        if !list.iter().any(|x| x == $rel) {
                            list.push($rel.to_owned());
                        }
                    }
                    continue;
                }
            }
        };
    }
    while let Some((src, dir, is_root)) = queue.pop_front() {
        let cap = [MAX_REFERENCED_BYTES, MAX_SKILL_BYTES][usize::from(is_root)];
        let res = read_bounded_regular(&root.join(&src), cap, &src);
        let bytes = or_issue!(res, &src, &src);
        let utf8 = String::from_utf8(bytes).map_err(|_| refused(format!("{src} is not UTF-8")));
        let text = or_issue!(utf8, &src, &src);
        for raw in extract_markdown_links(&text) {
            let trimmed = raw.trim();
            let tok = match trimmed.strip_prefix('<').and_then(|s| s.split_once('>')) {
                Some((i, _)) if i.starts_with(['/', '.']) || i.contains(['/', '\\', ':']) => i,
                Some(_) => trimmed,
                None => trimmed.split_whitespace().next().unwrap_or_default(),
            };
            if tok.is_empty() || tok.starts_with('#') {
                continue;
            }
            if tok.contains(['<', '>', '{', '}']) {
                push_diag(&mut report, &src, tok, Placeholder);
                continue;
            }
            if tok.split_once(':').is_some_and(|(s, _)| {
                let ok = |c: u8| c.is_ascii_alphanumeric() || b"+-.".contains(&c);
                s.len() >= 2 && s.as_bytes()[0].is_ascii_alphabetic() && s.bytes().all(ok)
            }) {
                push_diag(&mut report, &src, tok, ExternalUrl);
                continue;
            }
            let path_part = tok.split(['#', '?']).next().unwrap_or_default();
            if path_part.is_empty() {
                continue;
            }
            let parts = or_issue!(
                resolve_parts(&dir, path_part)
                    .ok_or_else(|| refused(format!("{src} has path traversal {tok:?}"))),
                &src,
                &src
            );
            let (rel, top) = (parts.join("/"), parts[0].as_str());
            if matches!(top, ".git" | "repo" | "output" | "orbyn-references")
                || parts.iter().any(|p| p == ".git")
            {
                or_issue!(fail: &src, &rel, format!("{src} references developer-only {rel}"));
            }
            if top != "skills" {
                if !matches!(top, "docs" | "README.md") && !KEPT_ROOT_FILES.contains(&top) {
                    or_issue!(fail: &src, &rel, format!("{src} escapes skills bundle to {rel}"));
                }
                let full = root.join(&rel);
                if fs::symlink_metadata(&full).is_ok() {
                    or_issue!(verify_target(&root, &full, &src, &rel), &src, &rel);
                }
                if rel != "AGENTS.md" {
                    push_diag(&mut report, &src, &rel, OutsideBundle);
                }
                continue;
            }
            if parts.len() >= 3 && !listed.contains(&parts[1]) {
                or_issue!(fail: &src, &rel, format!("{src} references uncataloged {rel}"));
            }
            let target = verify_target(&root, &root.join(&rel), &src, &rel);
            let is_file = or_issue!(target, &src, &rel);
            report.mandatory_assets.insert(rel.clone());
            if is_file && rel.ends_with(".md") {
                if parts[2.min(parts.len())..].iter().any(|p| p == "upstream") {
                    push_diag(&mut report, &src, &rel, VendoredUpstream);
                } else if visited.insert(rel.clone()) {
                    queue.push_back((rel, parts[..parts.len() - 1].to_vec(), false));
                }
            }
        }
    }
    Ok(report)
}

fn push_diag(r: &mut LibraryClosureReport, src: &str, target: &str, kind: OptionalAssetKind) {
    r.optional_diagnostics.push(ClosureDiagnostic {
        source: src.to_owned(),
        target: target.to_owned(),
        kind,
    });
}

fn verify_target(root: &Path, full: &Path, src: &str, rel: &str) -> Result<bool> {
    let kind = fs::symlink_metadata(full)
        .map_err(|_| refused(format!("{src} references missing asset {rel}")))?
        .file_type();
    if kind.is_symlink() || !(kind.is_file() || kind.is_dir()) {
        return Err(refused(format!("{src} references symlinked asset {rel}")));
    }
    full.canonicalize()
        .ok()
        .filter(|c| c.starts_with(root))
        .ok_or_else(|| refused(format!("{src} escapes library root via {rel}")))?;
    Ok(kind.is_file())
}

fn resolve_parts(base: &[String], t: &str) -> Option<Vec<String>> {
    if t.starts_with('/') || t.contains('\\') || t.as_bytes().get(1) == Some(&b':') {
        return None;
    }
    let mut parts = base.to_vec();
    for seg in t.split('/') {
        if seg == ".." {
            parts.pop()?;
        } else if !matches!(seg, "" | ".") {
            parts.push(seg.to_owned());
        }
    }
    (!parts.is_empty()).then_some(parts)
}

fn skip_code(b: &[u8], start: usize) -> usize {
    let run = b[start..].iter().take_while(|&&c| c == b'`').count();
    let mut i = start + run;
    while i < b.len() {
        let n = b[i..].iter().take_while(|&&c| c == b'`').count();
        i += n.max(1);
        if n == run {
            return i;
        }
    }
    start + run
}

fn scan_balanced(b: &[u8], mut i: usize, open: u8, close: u8, code: bool) -> Option<usize> {
    let mut depth = 1usize;
    while i < b.len() && depth > 0 {
        if b[i] == b'\\' {
            i += 2;
        } else if code && b[i] == b'`' {
            i = skip_code(b, i);
        } else {
            depth = depth + usize::from(b[i] == open) - usize::from(b[i] == close);
            i += 1;
        }
    }
    (depth == 0).then_some(i)
}

fn extract_markdown_links(text: &str) -> Vec<String> {
    let (mut links, mut fence) = (Vec::new(), None::<(u8, usize)>);
    for line in text.lines() {
        let t = line.trim_start();
        if let Some((fb, fl)) = fence {
            let n = t.bytes().take_while(|&b| b == fb).count();
            if n >= fl && t[n..].trim().is_empty() {
                fence = None;
            }
            continue;
        }
        let ch = t.bytes().next().unwrap_or_default();
        let n = t.bytes().take_while(|&b| b == ch).count();
        if matches!(ch, b'`' | b'~') && n >= 3 && (ch == b'~' || !t[n..].contains('`')) {
            fence = Some((ch, n));
            continue;
        }
        let (bytes, mut i) = (line.as_bytes(), 0);
        while i < bytes.len() {
            if bytes[i] == b'`' {
                i = skip_code(bytes, i);
            } else if bytes[i] == b'['
                && let Some(lbl) = scan_balanced(bytes, i + 1, b'[', b']', true)
                && bytes.get(lbl) == Some(&b'(')
                && let Some(dst) = scan_balanced(bytes, lbl + 1, b'(', b')', false)
            {
                links.push(line[lbl + 1..dst - 1].to_owned());
                i = dst;
            } else {
                i += 1;
            }
        }
    }
    links
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{TempDir, library};
    use crate::tools::skills_refresh::skill_library_closure;

    #[test]
    fn closure_validates_links_and_rejects_bad_targets() {
        use OptionalAssetKind::*;
        let dir = TempDir::new();
        let root = library(&dir.path().join("lib"));
        fs::create_dir_all(root.join("skills/how/references")).unwrap();
        fs::create_dir_all(root.join("skills/how/scripts")).unwrap();
        fs::write(root.join("skills/how/scripts/check.py"), "print(1)\n").unwrap();
        let g = "Run [h](../scripts/check.py) & [p](../../social-content/SKILL.md#top).\n";
        fs::write(root.join("skills/how/references/guide.md"), g).unwrap();
        let body = "---\nname: how\ndescription: \"How\"\n---\n[g](references/guide.md \"{draft}\")\
            [w](https://example.com) [m](mailto:a@b.test) [f](file:///tmp/x) [a](#s) [t](<path>)\
            [i](references/{id}.md) [o](../../docs/extra.md)\n```md\n[ig](references/missing.md)\n\
            ```\n`[in](references/missing.md)`\n";
        fs::write(root.join("skills/how/SKILL.md"), body).unwrap();
        let r = skill_library_closure(&root).unwrap();
        let ok = "AGENTS.md|skills/catalog.json|skills/how/SKILL.md|skills/how/references/guide.md|\
            skills/how/scripts/check.py|skills/social-content/SKILL.md";
        let has = |k| r.optional_diagnostics.iter().any(|d| d.kind == k);
        assert!(ok.split('|').all(|a| r.mandatory_assets.contains(a)));
        assert!(has(ExternalUrl) && has(Placeholder) && has(OutsideBundle));
        for (case, link, want) in [
            ("missing", "references/missing.md", "missing asset"),
            ("bundle", "../../outside", "escapes skills bundle"),
            ("root", "../../../outside", "path traversal"),
            ("drive", "C:\\Windows\\win.ini", "path traversal"),
            ("drive-slash", "C:/Windows/win.ini", "path traversal"),
            ("angle-git", "<../../.git/config>", "developer-only"),
            (
                "title-git",
                "../../.git/config \"{draft}\"",
                "developer-only",
            ),
            ("repo", "../../repo/app/README.md", "developer-only"),
            ("output", "../../output/report.txt", "developer-only"),
        ] {
            let bad = library(&dir.path().join(case));
            let s = format!("---\nname: how\ndescription: \"How\"\n---\n[bad]({link})\n");
            fs::write(bad.join("skills/how/SKILL.md"), s).unwrap();
            let err = skill_library_closure(&bad).unwrap_err().to_string();
            assert!(err.contains(want), "{case}: {err}");
        }
    }
}
