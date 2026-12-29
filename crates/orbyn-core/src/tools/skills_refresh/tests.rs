use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use tokio::sync::Notify;

use super::fetch::SkillLibraryFetcher;
use super::types::{CURRENT_FILE, REVISIONS_DIR, STAGING_PREFIX};
use super::validate::{self, MANIFEST_NAME};
use super::*;
use crate::error::CoreError;
use crate::source_control::git::{git, text};
use crate::testing::{TempDir, library};

struct CountingFetcher {
    source: PathBuf,
    calls: AtomicUsize,
    started: Notify,
    release: Notify,
}

impl CountingFetcher {
    fn new(source: PathBuf) -> Self {
        Self {
            source,
            calls: AtomicUsize::new(0),
            started: Notify::new(),
            release: Notify::new(),
        }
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
        self.started.notify_one();
        self.release.notified().await;
        super::fetch::copy_tree(&self.source, staging, true)
    }
}

struct PartialFetcher;

#[async_trait]
impl SkillLibraryFetcher for PartialFetcher {
    fn source_key(&self) -> String {
        "partial".into()
    }

    fn validate_request(&self, _revision: &str) -> Result<()> {
        Ok(())
    }

    async fn fetch(&self, _revision: &str, staging: &Path) -> Result<()> {
        std::fs::create_dir_all(staging.join("skills")).unwrap();
        std::fs::write(staging.join("skills/catalog.json"), "{\"skills\":[").unwrap();
        Err(CoreError::Invalid("the download stopped early".into()))
    }
}

fn source(dir: &TempDir, name: &str) -> PathBuf {
    library(&dir.path().join(name))
}

fn data(dir: &TempDir) -> PathBuf {
    dir.path().join("data")
}

fn cache(dir: &TempDir) -> PathBuf {
    data(dir).join(LIBRARY_CACHE_DIR)
}

fn revision_dirs(dir: &TempDir) -> Vec<String> {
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

fn staging_dirs(dir: &TempDir) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(cache(dir))
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| name.starts_with(STAGING_PREFIX))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

fn refusal(root: &Path) -> String {
    match skill_library_digest(root) {
        Ok(digest) => panic!("expected the library to be refused, got {digest}"),
        Err(CoreError::Invalid(message)) => message,
        Err(error) => panic!("expected an invalid-library refusal, got {error:?}"),
    }
}

#[tokio::test]
async fn a_pinned_directory_refresh_publishes_once_and_reuses_the_validated_revision() {
    let dir = TempDir::new();
    let source = source(&dir, "source");
    let digest = skill_library_digest(&source).unwrap();
    let store = SkillLibraryStore::open(&data(&dir));

    let first = store
        .refresh(SkillLibraryRefresh::directory(&source, "rev-1").with_expected_digest(&digest))
        .await
        .unwrap();
    assert!(first.published && !first.reused);
    assert_eq!(first.revision, "rev-1");
    assert_eq!(first.tree_digest, digest);
    assert_eq!(first.generation, 1);
    assert!(first.skills.contains(&"how".to_owned()));
    assert!(first.skills.contains(&"social-content".to_owned()));
    assert_eq!(revision_dirs(&dir), ["rev-1"]);
    assert!(store.current_root().unwrap().join(MANIFEST_NAME).is_file());
    assert!(staging_dirs(&dir).is_empty());

    let again = store
        .refresh(SkillLibraryRefresh::directory(&source, "rev-1").with_expected_digest(&digest))
        .await
        .unwrap();
    assert!(!again.published && again.reused);
    assert_eq!(again.generation, 1);
    assert_eq!(revision_dirs(&dir), ["rev-1"]);
    assert_eq!(store.generation(), 1);

    // A reopened cache re-validates the manifest and files before trusting the pointer.
    let reopened = SkillLibraryStore::open(&data(&dir));
    assert_eq!(reopened.current().unwrap().revision, "rev-1");
    assert_eq!(reopened.current_root(), store.current_root());
    assert_eq!(reopened.generation(), 1);
}

#[tokio::test]
async fn concurrent_refreshes_of_one_revision_share_one_fetch_and_one_publication() {
    let dir = TempDir::new();
    let source = source(&dir, "source");
    let store = Arc::new(SkillLibraryStore::open(&data(&dir)));
    let fetcher = Arc::new(CountingFetcher::new(source.clone()));
    let started = fetcher.started.notified();
    let one = {
        let store = store.clone();
        let fetcher: Arc<dyn SkillLibraryFetcher> = fetcher.clone();
        tokio::spawn(async move {
            store
                .refresh_with_fetcher(fetcher, "rev-dedupe", None)
                .await
        })
    };
    started.await;
    let two = {
        let store = store.clone();
        let fetcher: Arc<dyn SkillLibraryFetcher> = fetcher.clone();
        tokio::spawn(async move {
            store
                .refresh_with_fetcher(fetcher, "rev-dedupe", None)
                .await
        })
    };
    // The second caller joins the in-flight refresh synchronously before its first await; on this
    // current-thread runtime two yields let it reach that wait before the fetch is released.
    tokio::task::yield_now().await;
    tokio::task::yield_now().await;
    fetcher.release.notify_waiters();
    let (one, two) = tokio::join!(one, two);
    let one = one.unwrap().unwrap();
    let two = two.unwrap().unwrap();
    assert_eq!(fetcher.calls.load(Ordering::SeqCst), 1, "one download");
    assert_eq!(one.revision, two.revision);
    assert_eq!(one.tree_digest, two.tree_digest);
    assert_eq!(one.generation, 1);
    assert_eq!(two.generation, 1);
    assert!(one.published && two.published);
    assert_eq!(revision_dirs(&dir), ["rev-dedupe"], "one publication");
    assert_eq!(store.generation(), 1);
    assert!(staging_dirs(&dir).is_empty());
}

#[tokio::test]
async fn a_bad_reference_or_traversal_or_symlink_is_refused_before_publication() {
    let dir = TempDir::new();
    let store = SkillLibraryStore::open(&data(&dir));

    // A reference file that is a symlink, even inside the skill folder, is refused.
    #[cfg(unix)]
    {
        let root = source(&dir, "bad-ref");
        std::fs::create_dir_all(root.join("skills/how/references")).unwrap();
        std::os::unix::fs::symlink(
            "../../../AGENTS.md",
            root.join("skills/how/references/leak.md"),
        )
        .unwrap();
        let message = refusal(&root);
        assert!(message.contains("symlink"), "{message}");
        let error = store
            .refresh(SkillLibraryRefresh::directory(&root, "rev-bad-ref"))
            .await
            .unwrap_err();
        assert!(error.public_message().contains("symlink"), "{error:?}");
    }
    assert!(store.current().is_none());
    assert!(revision_dirs(&dir).is_empty());
    assert!(staging_dirs(&dir).is_empty());

    // A catalog name with traversal is refused.
    let root = source(&dir, "bad-name");
    std::fs::write(
        root.join("skills/catalog.json"),
        r#"{"skills":[{"name":"../escape","category":"Engineering practice"}]}"#,
    )
    .unwrap();
    assert!(refusal(&root).contains("unsafe skill name"));

    // An unlisted skill folder is refused.
    let root = source(&dir, "unlisted");
    std::fs::create_dir_all(root.join("skills/extra")).unwrap();
    std::fs::write(
        root.join("skills/extra/SKILL.md"),
        "---\nname: extra\ndescription: \"Extra\"\n---\n",
    )
    .unwrap();
    assert!(refusal(&root).contains("does not list"));

    // A root link outside the allowed host skill links is refused, even inside the tree.
    #[cfg(unix)]
    {
        let root = source(&dir, "bad-root-link");
        std::os::unix::fs::symlink("AGENTS.md", root.join("alias.md")).unwrap();
        assert!(refusal(&root).contains("symlink"));
        let root = source(&dir, "escaping-host-link");
        std::os::unix::fs::symlink("../../../outside", root.join(".claude/skills/evil")).unwrap();
        assert!(refusal(&root).contains("symlink"));
    }

    // A missing SKILL.md and a mismatched frontmatter name are both refused.
    let root = source(&dir, "missing-skill");
    std::fs::remove_file(root.join("skills/how/SKILL.md")).unwrap();
    assert!(refusal(&root).contains("SKILL.md"));
    let root = source(&dir, "wrong-name");
    std::fs::write(
        root.join("skills/how/SKILL.md"),
        "---\nname: other\ndescription: \"Wrong\"\n---\n",
    )
    .unwrap();
    assert!(refusal(&root).contains("names the skill"));
}

#[test]
fn a_large_skill_keeps_all_nested_references_in_its_digest() {
    let dir = TempDir::new();
    let root = source(&dir, "large");
    let refs = root.join("skills/how/references/nested");
    std::fs::create_dir_all(&refs).unwrap();
    for index in 0..300 {
        std::fs::write(refs.join(format!("r{index:03}.md")), "x").unwrap();
    }
    // Only the library root reserves this name. Inside a skill it is a normal asset.
    let asset = format!("skills/how/{MANIFEST_NAME}");
    std::fs::write(root.join(&asset), "{}").unwrap();
    let first = validate_library_tree(&root).unwrap();
    assert!(first.files.iter().any(|file| file.path == asset));
    assert_eq!(
        first
            .files
            .iter()
            .filter(|file| file.path.starts_with("skills/how/references/nested/"))
            .count(),
        300
    );
    std::fs::write(refs.join("r299.md"), "changed").unwrap();
    assert_ne!(first.tree_digest, skill_library_digest(&root).unwrap());
}

#[test]
fn a_manifest_too_large_to_reopen_is_refused_before_publication() {
    let manifest = validate::Manifest {
        schema_version: validate::MANIFEST_SCHEMA,
        revision: "large".into(),
        tree_digest: String::new(),
        skills: vec!["x".repeat(validate::MAX_MANIFEST_BYTES as usize)],
        files: Vec::new(),
    };
    let error = manifest.encode().unwrap_err();
    assert!(error.to_string().contains("manifest exceeds"));
}

#[test]
fn the_reference_size_cap_is_enforced() {
    let dir = TempDir::new();
    let root = source(&dir, "too-big");
    let refs = root.join("skills/how/references");
    std::fs::create_dir_all(&refs).unwrap();
    std::fs::write(
        refs.join("big.bin"),
        vec![0u8; validate::MAX_REFERENCED_BYTES as usize + 1],
    )
    .unwrap();
    let message = refusal(&root);
    assert!(message.contains("larger than"), "{message}");
}

#[tokio::test]
async fn a_hash_mismatch_publishes_nothing_and_keeps_the_current_revision() {
    let dir = TempDir::new();
    let store = SkillLibraryStore::open(&data(&dir));
    let root = source(&dir, "source");
    let good = skill_library_digest(&root).unwrap();

    // A pinned digest that no longer matches the source refuses the whole publication.
    std::fs::create_dir_all(root.join("skills/how/references")).unwrap();
    std::fs::write(root.join("skills/how/references/guide.md"), "changed").unwrap();
    let error = store
        .refresh(SkillLibraryRefresh::directory(&root, "rev-hash").with_expected_digest(&good))
        .await
        .unwrap_err();
    let text = error.public_message();
    assert!(
        text.contains("hash mismatch") || text.contains("pinned digest"),
        "{text}"
    );
    assert!(store.current().is_none());
    assert!(revision_dirs(&dir).is_empty());
    assert!(staging_dirs(&dir).is_empty());

    // Once a revision is published, a different pinned digest for that revision is refused
    // and leaves the current revision in place.
    let root = source(&dir, "source-ok");
    let published = store
        .refresh(SkillLibraryRefresh::directory(&root, "rev-ok"))
        .await
        .unwrap();
    assert!(published.published);
    let wrong = "0".repeat(64);
    let error = store
        .refresh(SkillLibraryRefresh::directory(&root, "rev-ok").with_expected_digest(&wrong))
        .await
        .unwrap_err();
    assert!(
        error.public_message().contains("pinned digest"),
        "{error:?}"
    );
    assert_eq!(store.current().unwrap().revision, "rev-ok");
    assert_eq!(store.generation(), 1);
    assert_eq!(revision_dirs(&dir), ["rev-ok"]);
}

#[tokio::test]
async fn a_partial_stage_is_never_published_and_stale_stages_are_recovered() {
    let dir = TempDir::new();
    let store = SkillLibraryStore::open(&data(&dir));
    let root = source(&dir, "source");

    // A fetch that stops after writing part of the tree leaves no revision and no stage.
    let error = store
        .refresh_with_fetcher(Arc::new(PartialFetcher), "rev-partial", None)
        .await
        .unwrap_err();
    assert!(error.public_message().contains("stopped early"));
    assert!(store.current().is_none());
    assert!(revision_dirs(&dir).is_empty());
    assert!(staging_dirs(&dir).is_empty());

    // A partial folder left by a crash is removed on open, and a damaged current pointer
    // falls back to the workspace library instead of naming a partial revision.
    std::fs::create_dir_all(cache(&dir).join(".staging-leftover/skills")).unwrap();
    std::fs::write(
        cache(&dir).join(".staging-leftover/skills/catalog.json"),
        r#"{"skills":["#,
    )
    .unwrap();
    std::fs::write(cache(&dir).join("current.json.tmp-old"), "{}").unwrap();
    std::fs::write(
        cache(&dir).join(CURRENT_FILE),
        r#"{"revision":"ghost","tree_digest":"0000000000000000000000000000000000000000000000000000000000000000"}"#,
    )
    .unwrap();
    let recovered = SkillLibraryStore::open(&data(&dir));
    assert!(recovered.current().is_none());
    assert!(staging_dirs(&dir).is_empty());
    assert!(!cache(&dir).join("current.json.tmp-old").exists());

    // A good refresh after recovery publishes the only current revision.
    let outcome = recovered
        .refresh(SkillLibraryRefresh::directory(&root, "rev-good"))
        .await
        .unwrap();
    assert!(outcome.published);
    assert_eq!(recovered.current().unwrap().revision, "rev-good");
    assert_eq!(revision_dirs(&dir), ["rev-good"]);
}

#[tokio::test]
async fn a_cached_revision_with_a_stale_digest_is_rebuilt_for_the_pinned_digest() {
    let dir = TempDir::new();
    let store = SkillLibraryStore::open(&data(&dir));
    let root = source(&dir, "source");
    let first = store
        .refresh(SkillLibraryRefresh::directory(&root, "rev-rebuild"))
        .await
        .unwrap();
    assert!(first.published);
    let old = first.tree_digest;
    std::fs::write(
        root.join("skills/how/SKILL.md"),
        "---\nname: how\ndescription: \"Trace behavior\"\n---\n\n# how\n\nUpdated.\n",
    )
    .unwrap();
    let updated = skill_library_digest(&root).unwrap();
    assert_ne!(old, updated);

    let rebuilt = store
        .refresh(
            SkillLibraryRefresh::directory(&root, "rev-rebuild").with_expected_digest(&updated),
        )
        .await
        .unwrap();
    assert!(rebuilt.published && !rebuilt.reused);
    assert_eq!(rebuilt.tree_digest, updated);
    let current = store.current().unwrap();
    assert_eq!(current.tree_digest, updated);
    assert_ne!(
        current.root,
        cache(&dir).join(REVISIONS_DIR).join("rev-rebuild")
    );
    assert!(
        std::fs::read_to_string(current.root.join("skills/how/SKILL.md"))
            .unwrap()
            .contains("Updated.")
    );

    let reused = store
        .refresh(
            SkillLibraryRefresh::directory(&root, "rev-rebuild").with_expected_digest(&updated),
        )
        .await
        .unwrap();
    assert!(reused.reused && !reused.published);
    assert_eq!(reused.tree_digest, updated);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_concurrent_pin_waits_for_a_rebuilt_revision() {
    let dir = TempDir::new();
    let root = source(&dir, "source");
    let store = Arc::new(SkillLibraryStore::open(&data(&dir)));
    let first = store
        .refresh(SkillLibraryRefresh::directory(&root, "rev-rebuild"))
        .await
        .unwrap();
    let old = first.tree_digest;
    std::fs::write(
        root.join("skills/how/SKILL.md"),
        "---\nname: how\ndescription: \"Trace behavior\"\n---\n\n# how\n\nUpdated.\n",
    )
    .unwrap();
    let updated = skill_library_digest(&root).unwrap();
    assert_ne!(old, updated);

    let started = Arc::new(std::sync::Barrier::new(2));
    let release = Arc::new(std::sync::Barrier::new(2));
    store.hold_replace_for_test(started.clone(), release.clone());
    let rebuild_store = store.clone();
    let rebuild_root = root.clone();
    let refreshed = updated.clone();
    let refresh = tokio::spawn(async move {
        rebuild_store
            .refresh(
                SkillLibraryRefresh::directory(&rebuild_root, "rev-rebuild")
                    .with_expected_digest(&refreshed),
            )
            .await
    });
    tokio::task::spawn_blocking(move || started.wait())
        .await
        .unwrap();
    let pin_store = store.clone();
    let mut pin = tokio::task::spawn_blocking(move || pin_store.pin_current_generation());
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(50), &mut pin)
            .await
            .is_err(),
        "pinning waits while the revision is replaced"
    );
    tokio::task::spawn_blocking(move || release.wait())
        .await
        .unwrap();
    let generation = pin.await.unwrap();
    let outcome = refresh.await.unwrap().unwrap();
    assert_eq!(outcome.tree_digest, updated);
    assert_eq!(store.current().unwrap().tree_digest, updated);
    assert_eq!(generation, store.generation());
    let pinned_root = store.root_for_generation(generation).unwrap();
    assert!(
        std::fs::read_to_string(pinned_root.join("skills/how/SKILL.md"))
            .unwrap()
            .contains("Updated.")
    );

    // A generation pinned before the next rebuild keeps its old content at its old
    // path; the rebuilt revision is published at a fresh path.
    let next = source(&dir, "source-next");
    std::fs::write(
        next.join("skills/how/SKILL.md"),
        "---\nname: how\ndescription: \"Trace behavior\"\n---\n\n# how\n\nAgain.\n",
    )
    .unwrap();
    let next_digest = skill_library_digest(&next).unwrap();
    let rebuilt = store
        .refresh(
            SkillLibraryRefresh::directory(&next, "rev-rebuild").with_expected_digest(&next_digest),
        )
        .await
        .unwrap();
    assert_eq!(rebuilt.tree_digest, next_digest);
    assert_eq!(
        store.root_for_generation(generation),
        Some(pinned_root.clone())
    );
    assert!(
        std::fs::read_to_string(pinned_root.join("skills/how/SKILL.md"))
            .unwrap()
            .contains("Updated.")
    );
    let current = store.current().unwrap();
    assert_eq!(current.tree_digest, next_digest);
    assert_ne!(current.root, pinned_root);
    assert!(
        std::fs::read_to_string(current.root.join("skills/how/SKILL.md"))
            .unwrap()
            .contains("Again.")
    );
}

#[tokio::test]
async fn a_git_revision_is_fetched_by_pinned_commit_and_a_short_revision_is_refused() {
    let dir = TempDir::new();
    let root = source(&dir, "git-source");
    let head = git(&root, &["rev-parse", "HEAD"]).await.unwrap();
    let commit = text(&head).trim().to_owned();
    let store = SkillLibraryStore::open(&data(&dir));

    let error = store
        .refresh(SkillLibraryRefresh::git(
            root.to_string_lossy().into_owned(),
            "HEAD",
        ))
        .await
        .unwrap_err();
    assert!(error.public_message().contains("full commit"), "{error:?}");

    let expected = skill_library_digest(&root).unwrap();
    let outcome = store
        .refresh(
            SkillLibraryRefresh::git(root.to_string_lossy().into_owned(), &commit)
                .with_expected_digest(&expected),
        )
        .await
        .unwrap();
    assert!(outcome.published);
    assert_eq!(
        outcome.tree_digest, expected,
        "the pinned Git tree validates to the same content digest as the directory"
    );
    assert_eq!(store.current().unwrap().revision, commit);
}
