use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use serde_json::Value;

use super::*;
use crate::store::Store;
use crate::testing::TempDir;
use crate::util::sha256_hex;

const CATALOG_HEAD: &str = "{\"skills\":[";

fn library_with(dir: &Path, count: usize, description_pad: usize) -> PathBuf {
    let root = dir.join("library");
    std::fs::create_dir_all(root.join("skills")).unwrap();
    let mut entries = Vec::new();
    for i in 0..count {
        let name = format!("skill-{i:04}");
        let pad = "word ".repeat(description_pad / 5);
        let description = format!("Synthetic skill {i} {pad}");
        let folder = root.join("skills").join(&name);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: \"{description}\"\n---\n\n# {name}\n\nUse the {name} workflow.\n"),
        )
        .unwrap();
        entries.push(format!(
            "{{\"name\":\"{name}\",\"category\":\"Engineering practice\"}}"
        ));
    }
    std::fs::write(
        root.join("skills/catalog.json"),
        format!("{CATALOG_HEAD}{}]}}", entries.join(",")),
    )
    .unwrap();
    root
}

fn local_area(dir: &Path) -> LocalSkills {
    let data = dir.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let store = Arc::new(Store::open(&data.join("db"), "e").unwrap());
    LocalSkills::new(&data, store)
}

fn find<'a>(index: &'a SkillIndex, name: &str) -> &'a IndexedSkill {
    index.find(name).unwrap_or_else(|| {
        panic!(
            "skill {name} in index: {:?}",
            index.entries.iter().map(|e| &e.name).collect::<Vec<_>>()
        )
    })
}

fn page(value: &Value) -> &Value {
    value
}

fn suggestions(value: &Value) -> &Vec<Value> {
    value["suggestions"].as_array().unwrap()
}

fn rendered(value: &Value) -> String {
    serde_json::to_string(value).unwrap()
}

#[test]
fn index_records_origin_identity_paths_and_independent_digests() {
    let dir = TempDir::new();
    let root = dir.path().join("lib");
    std::fs::create_dir_all(root.join("skills/how/references")).unwrap();
    std::fs::write(root.join("AGENTS.md"), "policy\n").unwrap();
    std::fs::write(
        root.join("skills/catalog.json"),
        r#"{"skills":[{"name":"how","category":"Engineering practice"}]}"#,
    )
    .unwrap();
    let body = "---\nname: how\ndescription: \"Trace behavior\"\n---\n\n# how\n";
    std::fs::write(root.join("skills/how/SKILL.md"), body).unwrap();
    let guide = "read the guide\n";
    std::fs::write(root.join("skills/how/references/guide.md"), guide).unwrap();
    let local = local_area(dir.path());
    let local_dir = local.root().join("local-one");
    std::fs::create_dir_all(&local_dir).unwrap();
    let local_body = "---\nname: local-one\ndescription: \"A device skill\"\n---\n\n# local\n";
    std::fs::write(local_dir.join("SKILL.md"), local_body).unwrap();
    std::fs::write(local_dir.join("notes.md"), "note\n").unwrap();

    let store = SkillIndexStore::new();
    let index = store.snapshot(Some(&root), &local).unwrap();
    assert!(index.complete, "{:?}", index.omitted);
    assert_eq!(index.generation, 1);
    assert_eq!(index.scans, 1);
    assert_eq!(index.entries.len(), 2);
    assert_eq!(index.body_reads, 2);
    assert_eq!(index.referenced_reads, 2);

    let how = find(&index, "how");
    assert_eq!(how.origin, SkillOrigin::Library);
    assert_eq!(how.identity(), "library:how");
    assert_eq!(how.path, "skills/how/SKILL.md");
    assert_eq!(how.folder, "skills/how");
    assert_eq!(how.category.as_deref(), Some("Engineering practice"));
    assert_eq!(how.description, "Trace behavior");
    assert_eq!(how.description_digest, sha256_hex(b"Trace behavior"));
    assert_eq!(how.body_digest, sha256_hex(body.as_bytes()));
    assert_eq!(how.body_bytes, body.len() as u64);
    assert_eq!(
        how.referenced_files,
        vec![SkillFileDigest {
            relative_path: "references/guide.md".into(),
            digest: sha256_hex(guide.as_bytes()),
            bytes: guide.len() as u64,
        }]
    );
    assert!(index.library_listed("how"));

    let one = find(&index, "local-one");
    assert_eq!(one.origin, SkillOrigin::Device);
    assert_eq!(one.identity(), "device:local-one");
    assert_eq!(one.path, "skills-local/local-one/SKILL.md");
    assert_eq!(one.folder, "local-one");
    assert_eq!(one.body_digest, sha256_hex(local_body.as_bytes()));
    assert_eq!(one.referenced_files[0].relative_path, "notes.md");
    assert!(!index.library_listed("local-one"));
}

#[test]
fn a_library_name_wins_over_a_device_name_and_removal_reveals_a_distinct_device_identity() {
    let dir = TempDir::new();
    let root = dir.path().join("lib");
    std::fs::create_dir_all(root.join("skills/dup")).unwrap();
    std::fs::write(
        root.join("skills/catalog.json"),
        r#"{"skills":[{"name":"dup","category":"Engineering practice"}]}"#,
    )
    .unwrap();
    std::fs::write(
        root.join("skills/dup/SKILL.md"),
        "---\nname: dup\ndescription: \"Library version\"\n---\n\n# library\n",
    )
    .unwrap();
    let local = local_area(dir.path());
    let local_dir = local.root().join("dup");
    std::fs::create_dir_all(&local_dir).unwrap();
    std::fs::write(
        local_dir.join("SKILL.md"),
        "---\nname: dup\ndescription: \"Device version\"\n---\n\n# device\n",
    )
    .unwrap();

    let store = SkillIndexStore::new();
    let index = store.snapshot(Some(&root), &local).unwrap();
    assert_eq!(index.entries.len(), 1, "library shadows device");
    let first = find(&index, "dup");
    assert_eq!(first.origin, SkillOrigin::Library);
    assert_eq!(first.description, "Library version");
    assert!(index.library_listed("dup"));

    // Confirmed removal from the catalog reveals the device entry under its own identity.
    std::fs::write(root.join("skills/catalog.json"), r#"{"skills":[]}"#).unwrap();
    let index = store.snapshot(Some(&root), &local).unwrap();
    assert!(index.complete);
    assert_eq!(index.entries.len(), 1);
    let second = find(&index, "dup");
    assert_eq!(second.origin, SkillOrigin::Device);
    assert_eq!(second.description, "Device version");
    assert_ne!(first.identity(), second.identity());
    assert_ne!(first.body_digest, second.body_digest);
}

#[test]
fn search_ranks_name_matches_above_description_matches_and_paginates_every_match() {
    let dir = TempDir::new();
    let root = dir.path().join("lib");
    std::fs::create_dir_all(root.join("skills")).unwrap();
    for (name, description) in [
        ("deploy-guide", "Ship releases"),
        ("release-check", "Check deploy steps"),
        ("alpha", "deploy helper"),
        ("unrelated", "nothing here"),
    ] {
        let folder = root.join("skills").join(name);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: \"{description}\"\n---\n"),
        )
        .unwrap();
    }
    std::fs::write(
        root.join("skills/catalog.json"),
        r#"{"skills":[{"name":"release-check","category":"A"},{"name":"alpha","category":"A"},{"name":"unrelated","category":"A"},{"name":"deploy-guide","category":"A"}]}"#,
    )
    .unwrap();
    let local = local_area(dir.path());
    let index = SkillIndexStore::new()
        .snapshot(Some(&root), &local)
        .unwrap();
    let skills = index.discovery_skills();

    let all = search_all(
        &skills,
        &[
            "deploy-guide".into(),
            "release-check".into(),
            "alpha".into(),
            "unrelated".into(),
        ],
        "deploy",
    );
    assert_eq!(all.len(), 3, "{all:?}");
    assert_eq!(all[0]["name"], "deploy-guide", "name match ranks first");
    assert_eq!(all[0]["source"], "library");
    assert_eq!(all[0]["path"], "skills/deploy-guide/SKILL.md");
    assert_eq!(all[0]["digest"], find(&index, "deploy-guide").body_digest);
    assert_eq!(
        all[0]["description_digest"],
        find(&index, "deploy-guide").description_digest
    );
    // Description-only matches keep catalog order for their tie.
    assert_eq!(all[1]["name"], "release-check");
    assert_eq!(all[2]["name"], "alpha");

    // Every term is required, and only allowed entries are eligible.
    assert!(search_all(&skills, &["deploy-guide".into()], "deploy missing").is_empty());
    assert!(search_all(&skills, &["unrelated".into()], "deploy").is_empty());

    let allowed = vec![
        "deploy-guide".to_owned(),
        "release-check".to_owned(),
        "alpha".to_owned(),
        "unrelated".to_owned(),
    ];
    let first = discovery(&skills, &allowed, "deploy", 0, 2, true);
    assert_eq!(first["total"], 3);
    assert_eq!(first["offset"], 0);
    assert_eq!(first["next_offset"], 2);
    assert_eq!(suggestions(&first).len(), 2);
    let second = discovery(&skills, &allowed, "deploy", 2, 2, true);
    assert_eq!(second["total"], 3);
    assert_eq!(second["offset"], 2);
    assert_eq!(second["next_offset"], Value::Null);
    assert_eq!(suggestions(&second).len(), 1);
    let mut names: Vec<String> = suggestions(&first)
        .iter()
        .chain(suggestions(&second))
        .map(|entry| entry["name"].as_str().unwrap().to_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["alpha", "deploy-guide", "release-check"]);
}

#[test]
fn discovery_budget_bounds_the_rendered_catalog_and_every_entry_stays_paginated() {
    let dir = TempDir::new();
    let root = library_with(dir.path(), 50, 80);
    let local = local_area(dir.path());
    let index = SkillIndexStore::new()
        .snapshot(Some(&root), &local)
        .unwrap();
    let skills = index.discovery_skills();
    let allowed: Vec<String> = skills.iter().map(|skill| skill.name.clone()).collect();

    let first = discovery(&skills, &allowed, "", 0, 8, index.complete);
    let first_text = rendered(&first);
    assert!(suggestions(&first).len() <= DISCOVERY_MAX_SUGGESTIONS);
    assert!(
        token_bound(&first_text) <= DISCOVERY_MAX_TOKENS,
        "rendered catalog over budget: {} bytes / {} tokens: {first_text}",
        first_text.len(),
        token_bound(&first_text)
    );
    assert_eq!(first["budget"]["max_suggestions"], 8);
    assert_eq!(first["budget"]["max_tokens"], 1000);
    assert_eq!(first["budget"]["conservative_bytes_per_token"], 2);
    assert_eq!(first["total"], 50);
    assert_eq!(first["inventory_complete"], true);

    // Every eligible entry stays reachable through pagination.
    let mut seen: Vec<String> = Vec::new();
    let mut offset = 0usize;
    loop {
        let next = discovery(&skills, &allowed, "", offset, 8, index.complete);
        let page_text = rendered(&next);
        assert!(
            token_bound(&page_text) <= DISCOVERY_MAX_TOKENS,
            "page at {offset} over budget: {} bytes",
            page_text.len()
        );
        assert!(suggestions(&next).len() <= DISCOVERY_MAX_SUGGESTIONS);
        for entry in suggestions(&next) {
            seen.push(entry["name"].as_str().unwrap().to_owned());
        }
        match next["next_offset"].as_u64() {
            Some(next_offset) => offset = next_offset as usize,
            None => break,
        }
    }
    seen.sort();
    seen.dedup();
    assert_eq!(
        seen.len(),
        50,
        "no duplicate or lost suggestion across pages"
    );
    assert_eq!(seen[0], "skill-0000");
    assert_eq!(seen[49], "skill-0049");
}

#[test]
fn a_long_single_description_is_trimmed_and_marked_to_fit_the_budget() {
    let dir = TempDir::new();
    let root = dir.path().join("lib");
    std::fs::create_dir_all(root.join("skills/long-one")).unwrap();
    let long = "detail ".repeat(900);
    std::fs::write(
        root.join("skills/long-one/SKILL.md"),
        format!("---\nname: long-one\ndescription: \"{long}\"\n---\n"),
    )
    .unwrap();
    std::fs::write(
        root.join("skills/catalog.json"),
        r#"{"skills":[{"name":"long-one","category":"A"}]}"#,
    )
    .unwrap();
    let local = local_area(dir.path());
    let index = SkillIndexStore::new()
        .snapshot(Some(&root), &local)
        .unwrap();
    let skills = index.discovery_skills();
    let value = discovery(&skills, &["long-one".into()], "", 0, 8, true);
    let text = rendered(&value);
    assert!(
        token_bound(&text) <= DISCOVERY_MAX_TOKENS,
        "{} bytes",
        text.len()
    );
    assert_eq!(suggestions(&value).len(), 1);
    let entry = page(&suggestions(&value)[0]);
    assert_eq!(entry["name"], "long-one");
    assert_eq!(entry["description_truncated"], true);
    let description = entry["description"].as_str().unwrap();
    assert!(description.ends_with('\u{2026}'), "{description}");
    assert!(description.chars().count() < long.chars().count());
    assert_eq!(value["total"], 1);
    assert_eq!(value["next_offset"], Value::Null);
}

#[test]
fn unchanged_lookup_does_not_rescan_or_reread_bodies() {
    let dir = TempDir::new();
    let root = library_with(dir.path(), 50, 40);
    let local = local_area(dir.path());
    let store = SkillIndexStore::new();
    let first = store.snapshot(Some(&root), &local).unwrap();
    assert!(first.complete);
    let (scans, reads, generation) = (first.scans, first.body_reads, first.generation);
    assert_eq!(scans, 1);
    assert_eq!(reads, 50);
    let second = store.snapshot(Some(&root), &local).unwrap();
    assert_eq!(second.scans, scans);
    assert_eq!(second.body_reads, reads);
    assert_eq!(second.generation, generation);
    assert!(
        Arc::ptr_eq(&first, &second),
        "warm lookup shares the snapshot"
    );
    // Search reads only the snapshot.
    let skills = second.discovery_skills();
    let allowed: Vec<String> = skills.iter().map(|skill| skill.name.clone()).collect();
    let _ = discovery(&skills, &allowed, "synthetic", 0, 8, true);
    let third = store.snapshot(Some(&root), &local).unwrap();
    assert_eq!(third.scans, scans);
    assert_eq!(third.body_reads, reads);
}

#[test]
fn metadata_body_and_referenced_file_changes_each_trigger_one_refresh_with_independent_digests() {
    let dir = TempDir::new();
    let root = library_with(dir.path(), 2, 20);
    std::fs::write(root.join("skills/skill-0000/notes.md"), "first note\n").unwrap();
    let local = local_area(dir.path());
    let store = SkillIndexStore::new();
    let base = store.snapshot(Some(&root), &local).unwrap();
    let before = find(&base, "skill-0000").clone();
    assert_eq!(
        before.body_digest,
        sha256_hex(
            std::fs::read(root.join("skills/skill-0000/SKILL.md"))
                .unwrap()
                .as_slice()
        )
    );
    assert_eq!(base.scans, 1);

    // Metadata-only: the catalog category changes. No body content changes.
    let catalog_path = root.join("skills/catalog.json");
    let catalog = std::fs::read_to_string(&catalog_path).unwrap();
    std::fs::write(
        &catalog_path,
        catalog.replacen("Engineering practice", "Engineering practice ", 1),
    )
    .unwrap();
    let metadata = store.snapshot(Some(&root), &local).unwrap();
    assert_eq!(metadata.scans, 2);
    assert_eq!(metadata.body_reads, base.body_reads + 2);
    let after_metadata = find(&metadata, "skill-0000");
    assert_eq!(after_metadata.body_digest, before.body_digest);
    assert_eq!(after_metadata.description_digest, before.description_digest);
    assert_eq!(
        after_metadata.category.as_deref(),
        Some("Engineering practice ")
    );

    // Body-only: instructions change while front matter metadata stays identical.
    let skill_md = root.join("skills/skill-0000/SKILL.md");
    let original = std::fs::read_to_string(&skill_md).unwrap();
    // Keep the same byte length so only modification time can reveal the change;
    // append a line in another test if the filesystem has coarse timestamps.
    std::fs::write(
        &skill_md,
        format!("{original}\nOne more instruction line.\n"),
    )
    .unwrap();
    let body = store.snapshot(Some(&root), &local).unwrap();
    assert_eq!(body.scans, 3);
    let after_body = find(&body, "skill-0000");
    assert_ne!(after_body.body_digest, before.body_digest);
    assert_eq!(after_body.description_digest, before.description_digest);

    // Referenced-file-only: SKILL.md is unchanged; the referenced file changes.
    std::fs::write(
        root.join("skills/skill-0000/notes.md"),
        "second note, changed\n",
    )
    .unwrap();
    let referenced = store.snapshot(Some(&root), &local).unwrap();
    assert_eq!(referenced.scans, 4);
    let after_ref = find(&referenced, "skill-0000");
    assert_eq!(after_ref.body_digest, after_body.body_digest);
    assert_eq!(after_ref.description_digest, after_body.description_digest);
    assert_ne!(
        after_ref.referenced_files[0].digest,
        before.referenced_files[0].digest
    );
    assert_eq!(after_ref.referenced_files[0].relative_path, "notes.md");
    assert_eq!(
        after_ref.referenced_files[0].digest,
        sha256_hex(b"second note, changed\n")
    );
}

#[test]
fn a_failed_scan_keeps_the_previous_good_index_and_recovers() {
    let dir = TempDir::new();
    let root = library_with(dir.path(), 2, 20);
    let local = local_area(dir.path());
    let store = SkillIndexStore::new();
    let good = store.snapshot(Some(&root), &local).unwrap();
    assert_eq!(good.entries.len(), 2);
    let generation = good.generation;

    // First-ever unreadable catalog is an error.
    let bad_dir = TempDir::new();
    let store_bad = SkillIndexStore::new();
    let bad = bad_dir.path().join("bad-library");
    std::fs::create_dir_all(bad.join("skills")).unwrap();
    assert!(
        store_bad
            .snapshot(Some(&bad), &local_area(bad_dir.path()))
            .is_err()
    );

    // A failed scan after a good one never replaces the good index with an empty one.
    let catalog_path = root.join("skills/catalog.json");
    std::fs::write(&catalog_path, "{not json").unwrap();
    let kept = store.snapshot(Some(&root), &local).unwrap();
    assert_eq!(kept.generation, generation);
    assert_eq!(kept.entries.len(), 2);
    assert!(kept.find("skill-0000").is_some());

    // Recovery publishes a fresh complete scan with the new entry.
    std::fs::create_dir_all(root.join("skills/skill-new")).unwrap();
    std::fs::write(
        root.join("skills/skill-new/SKILL.md"),
        "---\nname: skill-new\ndescription: \"New one\"\n---\n",
    )
    .unwrap();
    std::fs::write(
        &catalog_path,
        r#"{"skills":[{"name":"skill-0000","category":"A"},{"name":"skill-0001","category":"A"},{"name":"skill-new","category":"A"}]}"#,
    )
    .unwrap();
    let recovered = store.snapshot(Some(&root), &local).unwrap();
    assert!(recovered.complete);
    assert_eq!(recovered.generation, generation + 1);
    assert_eq!(recovered.entries.len(), 3);
    assert!(recovered.find("skill-new").is_some());
}

#[test]
fn a_partial_scan_is_not_a_confirmed_removal_and_recovers() {
    let dir = TempDir::new();
    let root = library_with(dir.path(), 2, 20);
    let local = local_area(dir.path());
    let store = SkillIndexStore::new();
    let good = store.snapshot(Some(&root), &local).unwrap();
    assert!(good.complete);
    let generation = good.generation;

    // The catalog still lists skill-0001, but its file cannot be read.
    std::fs::remove_file(root.join("skills/skill-0001/SKILL.md")).unwrap();
    let partial = store.snapshot(Some(&root), &local).unwrap();
    assert!(!partial.complete);
    assert!(
        partial
            .omitted
            .iter()
            .any(|entry| entry.name == "skill-0001" && entry.reason == "unreadable"),
        "{:?}",
        partial.omitted
    );
    // The previous known entry is retained, not treated as a deletion.
    let carried = find(&partial, "skill-0001");
    assert_eq!(carried.body_digest, find(&good, "skill-0001").body_digest);
    assert!(partial.library_listed("skill-0001"));
    assert_eq!(partial.generation, generation + 1);

    // Restoring the file recovers a complete inventory.
    std::fs::write(
        root.join("skills/skill-0001/SKILL.md"),
        "---\nname: skill-0001\ndescription: \"Synthetic skill 1 word word word word \"\n---\n",
    )
    .unwrap();
    let recovered = store.snapshot(Some(&root), &local).unwrap();
    // The restored text differs from the carried body, so a fresh scan must publish.
    assert!(recovered.complete);
    assert!(recovered.omitted.is_empty(), "{:?}", recovered.omitted);
    assert_eq!(recovered.generation, generation + 2);

    // A confirmed removal (catalog entry and folder both gone) drops the entry.
    let catalog_path = root.join("skills/catalog.json");
    std::fs::write(
        &catalog_path,
        r#"{"skills":[{"name":"skill-0000","category":"Engineering practice"}]}"#,
    )
    .unwrap();
    std::fs::remove_dir_all(root.join("skills/skill-0001")).unwrap();
    let removed = store.snapshot(Some(&root), &local).unwrap();
    assert!(removed.complete);
    assert_eq!(removed.entries.len(), 1);
    assert!(removed.find("skill-0001").is_none());
}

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
fn an_unreadable_device_area_is_reported_incomplete_without_failing_the_library_index() {
    let dir = TempDir::new();
    let root = library_with(dir.path(), 1, 20);
    let broken = dir.path().join("broken-data");
    std::fs::write(&broken, b"not a folder").unwrap();
    let store = Arc::new(Store::open(&dir.path().join("db"), "e").unwrap());
    let local = LocalSkills::new(&broken, store);
    let index = SkillIndexStore::new()
        .snapshot(Some(&root), &local)
        .unwrap();
    assert!(!index.complete);
    assert_eq!(index.entries.len(), 1);
    assert_eq!(index.entries[0].origin, SkillOrigin::Library);
}
