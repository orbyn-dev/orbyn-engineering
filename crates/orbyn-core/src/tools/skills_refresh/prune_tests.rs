use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;

use super::fetch::SkillLibraryFetcher;
use super::types::{CURRENT_FILE, RECENT_REVISIONS, REVISIONS_DIR};
use super::validate::MANIFEST_NAME;
use super::*;
use crate::testing::{TempDir, library};

struct CountingFetcher {
    source: PathBuf,
    calls: AtomicUsize,
}

impl CountingFetcher {
    fn new(source: PathBuf) -> Self {
        Self {
            source,
            calls: AtomicUsize::new(0),
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl SkillLibraryFetcher for CountingFetcher {
    fn source_key(&self) -> String {
        format!("counting:{}", self.source.display())
    }

    fn validate_request(&self, _revision: &str) -> Result<()> {
        Ok(())
    }

    async fn fetch(&self, _revision: &str, staging: &Path) -> Result<()> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        super::fetch::copy_tree(&self.source, staging, true)
    }
}

fn cache(dir: &TempDir) -> PathBuf {
    dir.path().join("data").join(LIBRARY_CACHE_DIR)
}

fn revisions(dir: &TempDir) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(cache(dir).join(REVISIONS_DIR))
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

fn source_library(dir: &TempDir, name: &str) -> PathBuf {
    library(&dir.path().join(name))
}

async fn publish(store: &SkillLibraryStore, source: &Path, revision: &str) {
    let outcome = store
        .refresh(SkillLibraryRefresh::directory(source, revision))
        .await
        .unwrap();
    assert!(outcome.published, "{revision}");
}

#[tokio::test]
async fn pruning_keeps_current_recent_retained_and_pinned_revisions() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let old = source_library(&dir, "old");
    let store = SkillLibraryStore::open(&data);
    store
        .retain_workspace_generation(&old, Some("old-revision"))
        .await
        .unwrap();
    let retained = store.root_for_generation(0).unwrap();
    assert!(retained.join("skills/how/SKILL.md").is_file());

    let mut sources = std::collections::BTreeMap::new();
    for revision in ["rev-1", "rev-2", "rev-3", "rev-4", "rev-5"] {
        let source = source_library(&dir, &format!("source-{revision}"));
        publish(&store, &source, revision).await;
        if revision == "rev-1" {
            // Pin generation 1 (rev-1) so later pruning must keep it beyond the recent set.
            store.pin_generation(1);
        }
        sources.insert(revision.to_owned(), source);
    }
    assert_eq!(
        revisions(&dir),
        ["rev-1", "rev-2", "rev-3", "rev-4", "rev-5"],
        "pinned rev-1 + recent rev-2..4 + current rev-5"
    );
    assert_eq!(store.current_revision().as_deref(), Some("rev-5"));
    assert!(
        store
            .root_for_generation(0)
            .unwrap()
            .join("skills/how/SKILL.md")
            .is_file()
    );
    assert!(
        store
            .root_for_generation(1)
            .unwrap()
            .join("skills/how/SKILL.md")
            .is_file()
    );

    // Releasing the pin prunes rev-1; the current revision, the three recent ones and
    // the retained generation-0 copy stay.
    store.unpin_generation(1);
    assert_eq!(
        revisions(&dir),
        ["rev-2", "rev-3", "rev-4", "rev-5"],
        "current + RECENT_REVISIONS"
    );
    assert_eq!(revisions(&dir).len(), RECENT_REVISIONS + 1);
    assert!(store.root_for_generation(0).unwrap().is_dir());
    assert!(store.root_for_generation(1).is_none());
    assert!(retained.join("skills/how/SKILL.md").is_file());

    // A pinned generation-0 (the retained copy) keeps that copy while newer revisions
    // prune rev-2 and rev-3.
    store.pin_generation(0);
    let rev6 = source_library(&dir, "source-rev-6");
    publish(&store, &rev6, "rev-6").await;
    let rev7 = source_library(&dir, "source-rev-7");
    publish(&store, &rev7, "rev-7").await;
    assert_eq!(revisions(&dir), ["rev-4", "rev-5", "rev-6", "rev-7"]);
    assert!(retained.join("skills/how/SKILL.md").is_file());
    assert_eq!(store.root_for_generation(0).unwrap(), retained);
    assert_eq!(store.current_revision().as_deref(), Some("rev-7"));
    let _ = sources;
}

#[tokio::test]
async fn open_revalidates_recent_revisions_and_prunes_stale_state() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let store = SkillLibraryStore::open(&data);
    for revision in ["rev-1", "rev-2", "rev-3", "rev-4", "rev-5"] {
        let source = source_library(&dir, &format!("source-{revision}"));
        publish(&store, &source, revision).await;
    }
    drop(store);

    // Tamper with a recent revision, leave an unrelated orphan revision, stale staging,
    // a temporary pointer and a retained copy.
    let cache = cache(&dir);
    let tampered = cache.join(REVISIONS_DIR).join("rev-3/skills/how/SKILL.md");
    let mut body = std::fs::read_to_string(&tampered).unwrap();
    body.push_str("\nTAMPERED\n");
    std::fs::write(&tampered, body).unwrap();
    let orphan = cache.join(REVISIONS_DIR).join("rev-orphan/skills/how");
    std::fs::create_dir_all(&orphan).unwrap();
    std::fs::write(orphan.join("SKILL.md"), "orphan").unwrap();
    std::fs::create_dir_all(cache.join(".staging-left")).unwrap();
    std::fs::write(cache.join("current.json.tmp-left"), "{}").unwrap();
    std::fs::create_dir_all(cache.join("retained/generation-0-left")).unwrap();
    assert!(
        !cache.join(REVISIONS_DIR).join("rev-1").exists(),
        "rev-1 was pruned when rev-5 became current"
    );

    let reopened = SkillLibraryStore::open(&data);
    assert_eq!(reopened.current_revision().as_deref(), Some("rev-5"));
    assert_eq!(
        revisions(&dir),
        ["rev-2", "rev-4", "rev-5"],
        "rev-3 failed re-validation, the orphan is pruned, recent rev-2/rev-4 stay"
    );
    assert!(!cache.join(".staging-left").exists());
    assert!(!cache.join("current.json.tmp-left").exists());
    assert!(!cache.join("retained").exists());
    let pointer: serde_json::Value =
        serde_json::from_slice(&std::fs::read(cache.join(CURRENT_FILE)).unwrap()).unwrap();
    assert_eq!(pointer["revision"], "rev-5");
    assert_eq!(pointer["recent"], serde_json::json!(["rev-4", "rev-2"]));
    assert!(
        cache
            .join(REVISIONS_DIR)
            .join("rev-5")
            .join(MANIFEST_NAME)
            .is_file()
    );
    assert!(reopened.root_for_generation(0).is_none());
}

#[tokio::test]
async fn a_pruned_or_tampered_revision_is_refetched_and_revalidated_on_reuse() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let store = SkillLibraryStore::open(&data);
    let mut sources = std::collections::BTreeMap::new();
    for revision in ["rev-1", "rev-2", "rev-3", "rev-4", "rev-5"] {
        let source = source_library(&dir, &format!("source-{revision}"));
        publish(&store, &source, revision).await;
        sources.insert(revision.to_owned(), source);
    }
    // rev-1 fell out of the recent set and was pruned at rev-5.
    assert!(!cache(&dir).join(REVISIONS_DIR).join("rev-1").exists());

    let fetcher = Arc::new(CountingFetcher::new(sources["rev-1"].clone()));
    let outcome = store
        .refresh_with_fetcher(fetcher.clone(), "rev-1", None)
        .await
        .unwrap();
    assert_eq!(fetcher.calls(), 1, "a pruned revision is fetched again");
    assert!(outcome.published);
    assert!(!outcome.reused);
    assert!(cache(&dir).join(REVISIONS_DIR).join("rev-1").is_dir());
    assert_eq!(store.current_revision().as_deref(), Some("rev-1"));

    // rev-4 is cached and recent, but its files were tampered with. Reuse re-validates
    // the manifest and every file, discards the damaged revision and fetches it again.
    let tampered = cache(&dir)
        .join(REVISIONS_DIR)
        .join("rev-4/skills/how/SKILL.md");
    let mut body = std::fs::read_to_string(&tampered).unwrap();
    body.push_str("\nTAMPERED\n");
    std::fs::write(&tampered, body).unwrap();
    let fetcher = Arc::new(CountingFetcher::new(sources["rev-4"].clone()));
    let outcome = store
        .refresh_with_fetcher(fetcher.clone(), "rev-4", None)
        .await
        .unwrap();
    assert_eq!(
        fetcher.calls(),
        1,
        "a damaged cached revision is fetched again"
    );
    assert!(outcome.published);
    assert!(!outcome.reused);
    let repaired = std::fs::read_to_string(&tampered).unwrap();
    assert!(
        !repaired.contains("TAMPERED"),
        "the repaired copy is validated"
    );
    assert_eq!(store.current_revision().as_deref(), Some("rev-4"));
}

#[tokio::test]
async fn corrupt_current_promotes_first_valid_recent_revision_on_open() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let store = SkillLibraryStore::open(&data);
    for rev in ["rev-1", "rev-2", "rev-3", "rev-4", "rev-5"] {
        publish(&store, &source_library(&dir, &format!("src-{rev}")), rev).await;
    }
    drop(store);
    let cache = cache(&dir);
    let tamper = |rev: &str| {
        let p = cache.join(format!("{REVISIONS_DIR}/{rev}/skills/how/SKILL.md"));
        let text = format!("{}\nTAMPERED\n", std::fs::read_to_string(&p).unwrap());
        std::fs::write(&p, text).unwrap();
    };
    tamper("rev-5");
    let reopened = SkillLibraryStore::open(&data);
    assert!(reopened.current_revision().as_deref() == Some("rev-4") && reopened.generation() == 1);
    assert_eq!(revisions(&dir), ["rev-2", "rev-3", "rev-4"]);
    let raw = std::fs::read(cache.join(CURRENT_FILE)).unwrap();
    let ptr: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    assert!(ptr["revision"] == "rev-4" && ptr["recent"] == serde_json::json!(["rev-3", "rev-2"]));
    drop(reopened);
    tamper("rev-4");
    tamper("rev-3");
    let second = SkillLibraryStore::open(&data);
    assert!(second.current_revision().as_deref() == Some("rev-2") && revisions(&dir) == ["rev-2"]);
    drop(second);
    tamper("rev-2");
    let fallback = SkillLibraryStore::open(&data);
    assert!(fallback.current().is_none() && fallback.generation() == 0);
    assert!(revisions(&dir).is_empty());
}

#[tokio::test]
async fn retain_workspace_generation_copies_only_kept_library_paths_and_skips_caches() {
    let dir = TempDir::new();
    #[cfg(unix)]
    let old = {
        let root = PathBuf::from(format!("/tmp/orbyn-retain-{}", crate::util::new_id()));
        let _ = std::fs::remove_dir_all(&root);
        library(&root)
    };
    #[cfg(not(unix))]
    let old = source_library(&dir, "old");
    std::fs::create_dir_all(old.join("cache")).unwrap();
    std::fs::write(old.join("cache/huge.bin"), b"ignored").unwrap();
    #[cfg(unix)]
    let _sock = {
        use std::os::unix::fs::symlink;
        use std::os::unix::net::UnixListener;
        symlink("/etc/passwd", old.join("bad-link")).unwrap();
        symlink("../../../outside", old.join(".claude/skills/escape")).unwrap();
        symlink("../../skills/missing", old.join(".claude/skills/missing")).unwrap();
        UnixListener::bind(old.join("dev.sock")).unwrap()
    };
    let store = SkillLibraryStore::open(&dir.path().join("data"));
    store
        .retain_workspace_generation(&old, Some("old-rev"))
        .await
        .unwrap();
    let retained = store.root_for_generation(0).unwrap();
    assert!(retained.join("AGENTS.md").is_file() && retained.join("skills/how/SKILL.md").is_file());
    for gone in [
        "cache",
        "dev.sock",
        "bad-link",
        ".claude/skills/escape",
        ".claude/skills/missing",
    ] {
        assert!(!retained.join(gone).exists(), "{gone}");
    }
    #[cfg(unix)]
    assert!(
        std::fs::symlink_metadata(retained.join(".claude/skills/how"))
            .is_ok_and(|m| m.file_type().is_symlink())
    );
    #[cfg(unix)]
    let _ = std::fs::remove_dir_all(&old);
}

#[tokio::test]
async fn a_rebuilt_fresh_root_survives_later_publication_and_reopen() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let store = SkillLibraryStore::open(&data);
    let source = source_library(&dir, "source");
    publish(&store, &source, "rev-rebuild").await;
    let rebuilt_source = source_library(&dir, "rebuilt");
    std::fs::write(
        rebuilt_source.join("skills/how/SKILL.md"),
        "---\nname: how\ndescription: \"Trace behavior\"\n---\n\n# how\n\nUpdated.\n",
    )
    .unwrap();
    let updated = skill_library_digest(&rebuilt_source).unwrap();
    store
        .refresh(
            SkillLibraryRefresh::directory(&rebuilt_source, "rev-rebuild")
                .with_expected_digest(&updated),
        )
        .await
        .unwrap();
    let fresh = store.current().unwrap().root;
    let fresh_dir = fresh.file_name().unwrap().to_string_lossy().into_owned();
    assert_ne!(fresh, cache(&dir).join(REVISIONS_DIR).join("rev-rebuild"));
    let next = source_library(&dir, "next");
    publish(&store, &next, "rev-two").await;
    assert!(
        fresh.join("skills/how/SKILL.md").is_file(),
        "a checkpoint root must survive pruning"
    );
    let raw = std::fs::read(cache(&dir).join(CURRENT_FILE)).unwrap();
    let pointer: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(pointer["recent"], serde_json::json!([fresh_dir.clone()]));
    drop(store);
    let reopened = SkillLibraryStore::open(&data);
    assert_eq!(reopened.current().unwrap().revision, "rev-two");
    assert!(fresh.join("skills/how/SKILL.md").is_file());
    assert!(revisions(&dir).contains(&fresh_dir));
}

#[tokio::test]
async fn an_unsafe_persisted_root_falls_back_to_a_recent_revision() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let store = SkillLibraryStore::open(&data);
    let first = source_library(&dir, "first");
    publish(&store, &first, "rev-one").await;
    let second = source_library(&dir, "second");
    publish(&store, &second, "rev-two").await;
    drop(store);
    let path = cache(&dir).join(CURRENT_FILE);
    let mut pointer: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    pointer["root"] = serde_json::json!("../rev-two");
    std::fs::write(&path, serde_json::to_vec_pretty(&pointer).unwrap()).unwrap();
    let reopened = SkillLibraryStore::open(&data);
    let current = reopened.current().unwrap();
    assert_eq!(current.revision, "rev-one");
    assert!(current.root.join("skills/how/SKILL.md").is_file());
}

#[tokio::test]
async fn restoring_an_old_checkpoint_keeps_newer_generations_and_pins() {
    let dir = TempDir::new();
    let old = source_library(&dir, "old");
    let store = SkillLibraryStore::open(&dir.path().join("data"));
    publish(&store, &old, "rev-1").await;
    let checkpoint = store.checkpoint();
    let next = source_library(&dir, "next");
    publish(&store, &next, "rev-2").await;
    store.pin_generation(2);
    let pinned = store.root_for_generation(2).unwrap();
    store.restore_overlay(checkpoint).unwrap();
    assert_eq!(store.current().unwrap().revision, "rev-1");
    assert_eq!(store.generation(), 3);
    assert_eq!(
        store.root_for_generation(2).as_deref(),
        Some(pinned.as_path())
    );
    store.pin_generation(3);
    assert!(
        store
            .root_for_generation(3)
            .unwrap()
            .join("skills/how/SKILL.md")
            .is_file()
    );
}

#[tokio::test]
async fn restoring_a_checkpoint_with_a_missing_root_falls_back_to_the_workspace() {
    let dir = TempDir::new();
    let store = SkillLibraryStore::open(&dir.path().join("data"));
    let old = source_library(&dir, "old");
    publish(&store, &old, "rev-1").await;
    let checkpoint = store.checkpoint();
    let missing = checkpoint.current.as_ref().unwrap().root.clone();
    let next = source_library(&dir, "next");
    publish(&store, &next, "rev-2").await;
    std::fs::remove_dir_all(&missing).unwrap();
    store.restore_overlay(checkpoint).unwrap();
    assert!(store.current().is_none());
    assert!(!cache(&dir).join(CURRENT_FILE).exists());
}

#[tokio::test]
async fn incompatible_schema_version_rolls_back_to_first_valid_recent_revision_on_open() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let store = SkillLibraryStore::open(&data);
    for rev in ["rev-1", "rev-2"] {
        publish(&store, &source_library(&dir, &format!("src-{rev}")), rev).await;
    }
    drop(store);

    let manifest_path = cache(&dir)
        .join(REVISIONS_DIR)
        .join("rev-2")
        .join(MANIFEST_NAME);
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    manifest["schema_version"] = serde_json::json!(99);
    std::fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();

    let reopened = SkillLibraryStore::open(&data);
    assert_eq!(reopened.current_revision().as_deref(), Some("rev-1"));
    assert_eq!(revisions(&dir), ["rev-1"]);
    let ptr: serde_json::Value =
        serde_json::from_slice(&std::fs::read(cache(&dir).join(CURRENT_FILE)).unwrap()).unwrap();
    assert_eq!(ptr["revision"], "rev-1");
    assert_eq!(ptr["recent"], serde_json::json!([]));
}
