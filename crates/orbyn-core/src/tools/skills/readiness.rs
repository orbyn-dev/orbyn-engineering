//! Per-skill F1 closure and helper-runtime readiness metadata for pinned runs.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use crate::tools::skills_index::{IndexedSkill, SkillOrigin};
use crate::tools::skills_pin::{SkillReadiness, SkillReadinessStatus};
use crate::tools::skills_refresh::{LibraryClosureInspection, inspect_skill_closure};

use super::runtime::probe_referenced_runtime_readiness;

type CacheSlot = Option<(PathBuf, String, Arc<LibraryClosureInspection>)>;

#[derive(Default)]
pub(super) struct ClosureCache(Mutex<CacheSlot>);

impl ClosureCache {
    pub(super) fn get(&self, root: Option<&Path>, digest: &str) -> Arc<LibraryClosureInspection> {
        let Some(root) = root else {
            return Arc::default();
        };
        let guard = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(hit) = guard.as_ref().filter(|(r, k, _)| r == root && k == digest) {
            return Arc::clone(&hit.2);
        }
        drop(guard);
        let out = Arc::new(inspect_skill_closure(root));
        let slot = (root.to_path_buf(), digest.to_owned(), Arc::clone(&out));
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(slot);
        out
    }
}

pub(super) fn skill_readiness(
    entry: &IndexedSkill,
    lib_root: Option<&Path>,
    local_root: &Path,
    closure: &LibraryClosureInspection,
    path_env: Option<&OsStr>,
) -> SkillReadiness {
    use SkillReadinessStatus::*;
    let is_lib = entry.origin == SkillOrigin::Library;
    let m = is_lib
        .then(|| closure.missing_by_skill.get(&entry.name))
        .flatten();
    let missing_assets = m.cloned().unwrap_or_default();
    let o = is_lib
        .then(|| closure.optional_counts.get(&entry.name))
        .flatten();
    let optional_diagnostics_count = o.copied().unwrap_or(0);
    let dir = if is_lib {
        lib_root.map(|r| r.join(&entry.folder))
    } else {
        Some(local_root.join(&entry.folder))
    };
    let missing_runtimes = match dir {
        Some(dir) if !entry.referenced_files.is_empty() => {
            let refs: Vec<_> = entry
                .referenced_files
                .iter()
                .map(|f| f.relative_path.clone())
                .collect();
            probe_referenced_runtime_readiness(&dir, &refs, path_env).missing_runtimes
        }
        _ => Vec::new(),
    };
    let status = if !missing_assets.is_empty() {
        MissingMandatoryAsset
    } else if !missing_runtimes.is_empty() {
        RuntimeMissing
    } else if optional_diagnostics_count > 0 {
        PartialOptional
    } else {
        Ready
    };
    SkillReadiness {
        status,
        missing_assets,
        missing_runtimes,
        optional_diagnostics_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use crate::testing::TempDir;
    use crate::tools::local_skills::LocalSkills;
    use crate::tools::skills_index::SkillIndexStore;

    #[test]
    fn coexisting_broken_partial_and_ready_skills_do_not_mask_each_other() {
        use SkillReadinessStatus::*;
        let dir = TempDir::new();
        let (root, data) = (dir.path().join("lib"), dir.path().join("data"));
        std::fs::create_dir_all(&data).unwrap();
        for (n, b) in [
            ("a", "[m](a.md)"),
            ("b", "[m](b.md)"),
            ("p", "[docs](https://example.com)"),
            ("r", "No links."),
        ] {
            let f = root.join("skills").join(n);
            std::fs::create_dir_all(&f).unwrap();
            let md = format!("---\nname: {n}\ndescription: \"{n}\"\n---\n{b}\n");
            std::fs::write(f.join("SKILL.md"), md).unwrap();
        }
        let cat = r#"{"skills":[{"name":"a","category":"E"},{"name":"b","category":"E"},{"name":"p","category":"E"},{"name":"r","category":"E"}]}"#;
        std::fs::write(root.join("skills/catalog.json"), cat).unwrap();
        let local = LocalSkills::new(&data, Arc::new(Store::open(&data.join("db"), "e").unwrap()));
        let idx = SkillIndexStore::new()
            .snapshot(Some(&root), &local)
            .unwrap();
        let c = inspect_skill_closure(&root);
        let eval = |n| {
            let e = idx.find(n).unwrap();
            skill_readiness(e, Some(&root), local.root(), &c, Some(OsStr::new("")))
        };
        let (a, b, p) = (eval("a"), eval("b"), eval("p"));
        assert!(a.status == MissingMandatoryAsset && a.missing_assets == ["skills/a/a.md"]);
        assert!(b.status == MissingMandatoryAsset && b.missing_assets == ["skills/b/b.md"]);
        assert!(p.status == PartialOptional && p.optional_diagnostics_count == 1);
        assert_eq!(eval("r").status, Ready);
    }
}
