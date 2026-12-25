mod core;
mod daily;
mod issue_listener_drift;
mod issue_listeners;
pub(in crate::crew::tests) mod listeners;
mod review;
mod schedule_restart;
mod selection;
mod start;
mod triggers;
pub(in crate::crew::tests) mod watch;
mod watch_runner;

use std::path::{Path, PathBuf};

pub(super) fn temp_project_dir(root: &Path) -> PathBuf {
    let project_dir = root.join("project");
    std::fs::create_dir_all(&project_dir).unwrap();
    project_dir
}

pub(super) fn assert_no_crew_files(root: &Path) {
    let project_dir = root.join("project");
    assert!(!project_dir.join(".orbyn").exists());
    assert!(
        std::fs::read_dir(&project_dir).unwrap().next().is_none(),
        "project folder must stay untouched"
    );
    let mut stack = vec![root.join("data")];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            assert_ne!(
                entry.file_name(),
                "crew.json",
                "crew.json must never be written under {}",
                dir.display()
            );
            if entry.file_type().unwrap().is_dir() {
                stack.push(entry.path());
            }
        }
    }
}
