use super::*;
use crate::tools::skills_refresh::MAX_SKILL_BYTES as MAX_LIBRARY_SKILL_BYTES;

#[test]
fn library_body_cap_symlink_omission_and_new_reference_fingerprint() {
    let dir = TempDir::new();
    let root = library_with(dir.path(), 1, 20);
    let local = local_area(dir.path());
    let store = SkillIndexStore::new();
    let skill_dir = root.join("skills/skill-0000");
    let header = "---\nname: skill-0000\ndescription: \"Big\"\n---\n";
    let has = |i: &SkillIndex, p: &str| {
        find(i, "skill-0000")
            .referenced_files
            .iter()
            .any(|f| f.relative_path == p)
    };
    let ok_body = format!("{header}{}", "a".repeat(70 * 1024));
    std::fs::write(skill_dir.join("SKILL.md"), ok_body).unwrap();
    let ok = store.snapshot(Some(&root), &local).unwrap();
    assert!(ok.complete && ok.scans == 1 && find(&ok, "skill-0000").body_bytes > 64 * 1024);
    std::fs::write(skill_dir.join("extra.md"), "new\n").unwrap();
    let second = store.snapshot(Some(&root), &local).unwrap();
    assert!(second.scans == 2 && has(&second, "extra.md"));
    std::fs::create_dir_all(skill_dir.join("references")).unwrap();
    std::fs::write(skill_dir.join("references/nested.md"), "n\n").unwrap();
    let third = store.snapshot(Some(&root), &local).unwrap();
    assert!(third.scans == 3 && has(&third, "references/nested.md"));
    #[cfg(unix)]
    {
        std::fs::write(root.join("AGENTS.md"), "policy\n").unwrap();
        let link = skill_dir.join("escape.md");
        std::os::unix::fs::symlink("../../AGENTS.md", &link).unwrap();
        let sym = store.snapshot(Some(&root), &local).unwrap();
        assert!(!sym.complete && sym.omitted.iter().any(|o| o.name == "skill-0000"));
        std::fs::remove_file(link).unwrap();
    }
    let huge = format!("{header}{}", "b".repeat(MAX_LIBRARY_SKILL_BYTES as usize));
    std::fs::write(skill_dir.join("SKILL.md"), huge).unwrap();
    let over = store.snapshot(Some(&root), &local).unwrap();
    assert!(!over.complete && over.omitted.iter().any(|o| o.reason == "too_large"));
}
