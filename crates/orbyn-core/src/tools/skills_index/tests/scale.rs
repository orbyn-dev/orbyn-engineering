use std::sync::Arc;
use std::time::Instant;

use orbyn_contracts::{PermissionMode, WorkspaceSetup};

use crate::governance::approvals::RunScope;
use crate::project::workspace::Workspace;
use crate::store::Store;
use crate::testing::{TempDir, library};
use crate::tools::skills::SkillService;

use super::*;

fn grow_lib(root: &Path, from: usize, to: usize, entries: &mut Vec<String>) {
    let pad = "word ".repeat(12);
    for i in from..to {
        let name = format!("skill-{i:04}");
        let folder = root.join("skills").join(&name);
        std::fs::create_dir_all(&folder).unwrap();
        let body = format!("---\nname: {name}\ndescription: \"Synthetic skill {i} {pad}\"\n---\n");
        std::fs::write(folder.join("SKILL.md"), body).unwrap();
        entries.push(format!("{{\"name\":\"{name}\",\"category\":\"Eng\"}}"));
    }
    let cat = format!("{CATALOG_HEAD}{}]}}", entries.join(","));
    std::fs::write(root.join("skills/catalog.json"), cat).unwrap();
}

#[tokio::test]
async fn simultaneous_workers_share_cold_indexing_and_warm_lookups_scale() {
    let dir = TempDir::new();
    let root = library(&dir.path().join("library"));
    let data = dir.path().join("svc-data");
    std::fs::remove_dir_all(root.join("skills")).unwrap();
    std::fs::create_dir_all(root.join("skills")).unwrap();
    let (mut catalog_entries, mut prev) = (Vec::new(), 0usize);
    grow_lib(&root, 0, 0, &mut catalog_entries);
    std::fs::create_dir_all(&data).unwrap();
    let local = Arc::new(local_area(dir.path()));
    let db = Arc::new(Store::open(&data.join("db"), "e").unwrap());
    let ws = Arc::new(Workspace::new(db.clone(), data.clone(), "u".into(), None).unwrap());
    ws.setup(WorkspaceSetup {
        url: None,
        adopt_path: Some(root.to_string_lossy().into_owned()),
    })
    .await
    .unwrap();
    let service = SkillService::new(db, ws, data);
    for count in [0usize, 50, 500, 5_000] {
        grow_lib(&root, prev, count, &mut catalog_entries);
        prev = count;
        let store = Arc::new(SkillIndexStore::new());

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
        for _ in 0..20 {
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
        let run_id = format!("scale-run-{count}");
        let scope = RunScope {
            run_id: run_id.clone(),
            thread_id: format!("scale-thread-{count}"),
            project_id: "scale-proj".into(),
            engine: "codex".into(),
            family: "codex".into(),
            write_scope: None,
            mode: PermissionMode::Supervised,
        };
        let pin_t = Instant::now();
        service.pin_run(&run_id, &allowed, false).unwrap();
        let pin_ms = pin_t.elapsed().as_secs_f64() * 1000.0;
        let pinned = service.pinned(&run_id).unwrap();
        assert!(pinned.entries().count() == count && pinned.readiness_summary().ready == count);
        let search_t = Instant::now();
        let first = service
            .search_for_run(&scope, "synthetic", 0, 8, &allowed)
            .unwrap();
        let search_ms = search_t.elapsed().as_secs_f64() * 1000.0;
        let first_render = rendered(&first);
        assert_eq!(first["total"], count);
        assert!(suggestions(&first).len() <= DISCOVERY_MAX_SUGGESTIONS);
        assert!(token_bound(&first_render) <= DISCOVERY_MAX_TOKENS);
        service.forget_run(&run_id);
        println!(
            "scale count={count} cold_ms={:.1} warm_p95_ms={:.2} pin_ms={pin_ms:.1} search_ms={search_ms:.1} prompt_tokens_bound={} suggestions={} body_reads={} scans={}",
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
