use std::sync::Arc;
use std::time::Instant;

use crate::testing::TempDir;

use super::*;

#[test]
fn simultaneous_workers_share_cold_indexing_and_warm_lookups_scale() {
    for count in [50usize, 250, 1_000] {
        let dir = TempDir::new();
        let root = library_with(dir.path(), count, 60);
        let local = local_area(dir.path());
        let store = Arc::new(SkillIndexStore::new());
        let local = Arc::new(local);

        let cold_started = Instant::now();
        let mut cold = Vec::new();
        std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for _ in 0..4 {
                let store = Arc::clone(&store);
                let local = Arc::clone(&local);
                let root = root.clone();
                handles.push(scope.spawn(move || store.snapshot(Some(&root), &local).unwrap()));
            }
            for handle in handles {
                cold.push(handle.join().unwrap());
            }
        });
        let cold_elapsed = cold_started.elapsed();
        let index = cold[0].clone();
        assert!(index.complete);
        assert_eq!(index.entries.len(), count);
        assert_eq!(
            index.scans, 1,
            "concurrent workers coalesce into one cold scan"
        );
        assert_eq!(index.body_reads, count as u64);
        for worker in &cold {
            assert!(
                Arc::ptr_eq(worker, &index),
                "workers share the published snapshot"
            );
        }

        // Warm lookups: no scan and no body read on an unchanged step.
        let skills = index.discovery_skills();
        let allowed: Vec<String> = skills.iter().map(|skill| skill.name.clone()).collect();
        let mut durations = Vec::new();
        for _ in 0..40 {
            let started = Instant::now();
            let value = discovery(&skills, &allowed, "synthetic", 0, 8, index.complete);
            durations.push(started.elapsed());
            let rendered = rendered(&value);
            assert!(
                token_bound(&rendered) <= DISCOVERY_MAX_TOKENS,
                "{count} skills rendered {} bytes",
                rendered.len()
            );
            assert!(suggestions(&value).len() <= DISCOVERY_MAX_SUGGESTIONS);
            assert_eq!(value["total"], count);
        }
        durations.sort();
        let p95 = durations[(durations.len() * 95 / 100).min(durations.len() - 1)];
        let warm = store.snapshot(Some(&root), &local).unwrap();
        assert_eq!(warm.scans, 1, "warm lookups add no scan");
        assert_eq!(
            warm.body_reads, count as u64,
            "warm lookups reread no bodies"
        );
        assert_eq!(
            warm.entries.len(),
            count,
            "an unchanged step adds no duplicate catalog"
        );
        assert!(
            p95 < std::time::Duration::from_millis(500),
            "{count} skills warm p95 {p95:?}"
        );
        let first = discovery(&skills, &allowed, "synthetic", 0, 8, index.complete);
        let first_render = rendered(&first);
        println!(
            "scale count={count} cold_ms={:.1} warm_p95_ms={:.2} prompt_tokens_bound={} suggestions={} body_reads={} scans={}",
            cold_elapsed.as_secs_f64() * 1000.0,
            p95.as_secs_f64() * 1000.0,
            token_bound(&first_render),
            suggestions(&first).len(),
            warm.body_reads,
            warm.scans
        );
    }
}

#[test]
fn a_large_skill_keeps_late_nested_references_and_the_next_skill() {
    let dir = TempDir::new();
    let root = library_with(dir.path(), 2, 60);
    let refs = root.join("skills/skill-0000/references");
    std::fs::create_dir_all(refs.join("z")).unwrap();
    for i in 0..300 {
        std::fs::write(refs.join(format!("{i}.md")), "example").unwrap();
    }
    std::fs::write(refs.join("z/verify.md"), "verify").unwrap();
    std::fs::write(root.join("skills/skill-0001/notes.md"), "notes").unwrap();

    let local = local_area(dir.path());
    let store = SkillIndexStore::new();
    let index = store.snapshot(Some(&root), &local).unwrap();
    assert!(index.complete, "{:?}", index.omitted);
    let files = &find(&index, "skill-0000").referenced_files;
    assert_eq!(files.len(), 301);
    assert_eq!(files[300].relative_path, "references/z/verify.md");
    assert_eq!(files[300].digest, sha256_hex(b"verify"));
    assert_eq!(find(&index, "skill-0001").referenced_files.len(), 1);
    assert_eq!(index.referenced_reads, 302);
}
