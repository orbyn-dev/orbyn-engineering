//! A project with two trusted repositories, and a thread whose worktree of each one a test can
//! build: the scaffolding the multi-repository tests start from, with `multi_repo` on.

use super::*;

/// A thread in `project` whose folder is not a repository, with a worktree record per `(repo_id, name, path)`.
pub(super) fn multi_thread(core: &Core, project: &str, repos: &[(&str, &str, &Path)]) -> String {
    let thread = core
        .store
        .create_thread(crate::store::NewThread {
            project_id: project.to_owned(),
            title: "t".into(),
            engine: "claude".into(),
            model: None,
            cwd: repos[0].2.parent().unwrap().to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    for (position, (repo_id, name, path)) in repos.iter().enumerate() {
        core.store
            .thread_repo_insert(
                &ThreadRepoRecord {
                    thread_id: thread.id.clone(),
                    repo_id: (*repo_id).to_owned(),
                    position: position as u32,
                    name: (*name).to_owned(),
                    branch: "main".into(),
                    // The fixture writes the rows itself, with no base: it models a thread stored before the column.
                    base_branch: None,
                    worktree_path: path_text(path),
                },
                &crate::util::now(),
            )
            .unwrap();
    }
    thread.id
}

pub(super) fn two_repos(dir: &TempDir) -> (PathBuf, PathBuf) {
    let main = repo(&dir.path().join("main"));
    let other = repo(&dir.path().join("other"));
    std::fs::write(other.join("a.txt"), "other\n").unwrap();
    run_git(&other, &["commit", "-qam", "other"]);
    (main, other)
}

pub(super) async fn two_trusted(dir: &TempDir) -> (Arc<Core>, String, String, PathBuf, PathBuf) {
    let core = core(dir, true).await;
    let (main, other) = two_repos(dir);
    let project = core.add_project(&path_text(&main)).await.unwrap().id;
    core.store.trust_project(&project, "user").unwrap();
    let added = core
        .add_repo_folder(
            &project,
            AddRepoFolder {
                path: path_text(&other),
            },
        )
        .await
        .unwrap();
    core.trust_repo(&project, &added.id).await.unwrap();
    (core, project, added.id, main, other)
}

/// A multi-repository thread whose folder is a task folder outside every repository: one worktree of each
/// `(repo_id, name, source repository)` under it, on one branch, as a started thread has. No engine runs here.
pub(super) fn repo_thread(
    core: &Core,
    project: &str,
    repos: &[(&str, &str, &Path)],
) -> (String, PathBuf) {
    let folder = core.config.data_dir.join("threads").join("task");
    std::fs::create_dir_all(&folder).unwrap();
    let mut worktrees: Vec<(&str, &str, PathBuf)> = Vec::new();
    for &(repo_id, name, source) in repos {
        let worktree = folder.join(name);
        let target = path_text(&worktree);
        run_git(
            source,
            &["worktree", "add", "-q", "-b", "orbyn/thread", "--", &target],
        );
        worktrees.push((repo_id, name, worktree));
    }
    let paths: Vec<(&str, &str, &Path)> = worktrees
        .iter()
        .map(|(repo_id, name, path)| (*repo_id, *name, path.as_path()))
        .collect();
    (multi_thread(core, project, &paths), folder)
}
