use super::*;

/// Point ORBYN_F0_LIBRARY at an unpacked Git archive of the release library.
/// Both linked documents fall beyond the old 128-file cutoff in the bundled revision.
#[tokio::test]
async fn release_archive_serves_late_references_through_pinned_mcp() {
    let f = fixture().await;
    let (root, names) = match std::env::var_os("ORBYN_F0_LIBRARY") {
        Some(path) => (
            PathBuf::from(path),
            ["orbyn-ui-design", "product-illustration"],
        ),
        None => {
            let root = revision_source(&f, "archive", "release");
            let refs = root.join("skills/how/references");
            std::fs::create_dir_all(&refs).unwrap();
            for i in 0..300 {
                std::fs::write(refs.join(format!("{i}.md")), "example").unwrap();
            }
            std::fs::write(refs.join("design-rules.md"), "design").unwrap();
            std::fs::write(refs.join("verify.md"), "verify").unwrap();
            (root, ["how", "how"])
        }
    };
    let published = f
        .core
        .skills
        .refresh_library(SkillLibraryRefresh::directory(&root, "release-archive"))
        .await
        .unwrap();
    assert!(published.published);
    let allowed = allowed_for(&f);
    let page = f.core.skills.discover("", &allowed, 0, 1).unwrap();
    assert_eq!(page["inventory_complete"], true);

    let (thread, run) = thread_and_run(&f).await;
    let token = register(&f, &run, &thread, allowed);
    let files = ["references/design-rules.md", "references/verify.md"];
    for (name, file) in names.into_iter().zip(files) {
        let folder = root.join("skills").join(name);
        let (body, failed) = load(&f.core, &token, name, None).await;
        assert!(!failed, "{name}: {body}");
        let expected_body = std::fs::read_to_string(folder.join("SKILL.md")).unwrap();
        assert_eq!(body, expected_body);
        let path = folder.join(file);
        let expected = std::fs::read_to_string(path).unwrap();
        let (actual, failed) = load(&f.core, &token, name, Some(file)).await;
        assert!(!failed, "{name}/{file}: {actual}");
        assert_eq!(
            sha256_hex(actual.as_bytes()),
            sha256_hex(expected.as_bytes())
        );
        let receipts = custom_events(&f.core, &thread.id, "skill.partial");
        let receipt = receipts.last().unwrap();
        assert_eq!(receipt["file"], file);
        assert_eq!(receipt["library_revision"], "release-archive");
        assert_eq!(receipt["pinned"], true);
        assert_eq!(receipt["truncated"], false);
    }
}
