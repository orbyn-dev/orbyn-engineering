use super::*;
use crate::testing::TempDir;

fn checkout() -> TempDir {
    let dir = TempDir::new();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    std::fs::create_dir_all(dir.path().join("web/src")).unwrap();
    std::fs::write(dir.path().join("AGENTS.md"), "root policy\n").unwrap();
    std::fs::write(dir.path().join("src/AGENTS.md"), "src policy\n").unwrap();
    std::fs::write(dir.path().join("web/src/CLAUDE.md"), "web policy\n").unwrap();
    std::fs::write(dir.path().join("src/main.rs"), "fn main() {}\n").unwrap();
    dir
}

#[test]
fn root_and_scoped_instruction_files_resolve_in_root_to_specific_order() {
    let dir = checkout();
    let hints = vec![
        "web/src/**".to_owned(),
        "src/main.rs".to_owned(),
        "../escape".to_owned(),
        "/absolute/path".to_owned(),
        "src".to_owned(),
    ];
    let discovery = discover(dir.path(), &hints);
    assert!(discovery.complete, "{:?}", discovery);
    let paths: Vec<&str> = discovery
        .files
        .iter()
        .map(|file| file.path.as_str())
        .collect();
    assert_eq!(
        paths,
        ["AGENTS.md", "src/AGENTS.md", "web/src/CLAUDE.md",],
        "{paths:?}"
    );
    assert_eq!(discovery.files[0].scope, "");
    assert_eq!(discovery.files[0].depth, 0);
    assert_eq!(discovery.files[1].scope, "src");
    assert_eq!(discovery.files[1].depth, 1);
    assert_eq!(discovery.files[2].scope, "web/src");
    assert_eq!(discovery.files[2].depth, 2);
    assert_eq!(discovery.files[0].state, InstructionReadState::Available);
    let digest = discovery.files[0].digest.as_deref().unwrap();
    assert_eq!(digest.len(), 64);
    assert_eq!(discovery.files[0].bytes, Some("root policy\n".len() as u64));
    assert_eq!(
        discovery.available,
        ["AGENTS.md", "src/AGENTS.md", "web/src/CLAUDE.md"]
    );
    assert!(discovery.omitted.is_empty());
}

#[test]
fn a_missing_scope_or_file_is_absent_not_omitted() {
    let dir = checkout();
    let discovery = discover(dir.path(), &["missing-dir".to_owned(), "src".to_owned()]);
    assert!(discovery.complete);
    assert!(discovery.omitted.is_empty());
    assert!(
        discovery
            .files
            .iter()
            .all(|file| file.state == InstructionReadState::Available)
    );
    assert!(
        discovery
            .files
            .iter()
            .all(|file| !file.path.starts_with("missing-dir"))
    );
}

#[test]
fn a_failed_read_is_omitted_never_available_and_marks_discovery_incomplete() {
    let dir = checkout();
    // Replace the nested file with a directory: it exists, but reading it fails.
    std::fs::remove_file(dir.path().join("src/AGENTS.md")).unwrap();
    std::fs::create_dir_all(dir.path().join("src/AGENTS.md")).unwrap();
    std::fs::write(dir.path().join("src/AGENTS.md/inner"), "x").unwrap();
    let discovery = discover(dir.path(), &["src".to_owned()]);
    assert!(!discovery.complete);
    let nested = discovery
        .files
        .iter()
        .find(|file| file.path == "src/AGENTS.md")
        .expect("nested file recorded");
    assert_eq!(nested.state, InstructionReadState::Omitted);
    assert_eq!(nested.reason, Some("unreadable"));
    assert!(nested.digest.is_none());
    assert!(discovery.omitted.contains(&"src/AGENTS.md".to_owned()));
    assert!(!discovery.available.contains(&"src/AGENTS.md".to_owned()));
    // The readable root file is unaffected.
    assert!(discovery.available.contains(&"AGENTS.md".to_owned()));
}

#[test]
fn an_oversize_instruction_file_is_omitted_not_truncated() {
    let dir = TempDir::new();
    let huge = "x".repeat(MAX_INSTRUCTION_BYTES as usize + 1);
    std::fs::write(dir.path().join("AGENTS.md"), huge).unwrap();
    let discovery = discover(dir.path(), &[]);
    assert!(!discovery.complete);
    let file = &discovery.files[0];
    assert_eq!(file.state, InstructionReadState::Omitted);
    assert_eq!(file.reason, Some("too_large"));
    assert!(file.digest.is_none());
    assert!(discovery.available.is_empty());
}

#[test]
fn scope_dirs_derive_from_owned_paths_directories_and_globs() {
    let dir = checkout();
    assert_eq!(
        scope_dir_for(dir.path(), "src/main.rs").as_deref(),
        Some("src")
    );
    assert_eq!(
        scope_dir_for(dir.path(), "web/src/**").as_deref(),
        Some("web/src")
    );
    assert_eq!(scope_dir_for(dir.path(), "src/").as_deref(), Some("src"));
    assert_eq!(scope_dir_for(dir.path(), "./src").as_deref(), Some("src"));
    assert_eq!(
        scope_dir_for(dir.path(), "dir with space/file.md").as_deref(),
        Some("dir with space")
    );
    assert_eq!(scope_dir_for(dir.path(), "."), None);
    assert_eq!(scope_dir_for(dir.path(), "../outside"), None);
    assert_eq!(scope_dir_for(dir.path(), "/etc"), None);
    assert_eq!(scope_dir_for(dir.path(), "C:\\Users\\x"), None);
}
