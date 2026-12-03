//! How big a folder may be and still be moved: at most 20,000 entries inside it, through every level, and the folder itself
//! does not count. One more is refused with its own sentence before anything moves.

use super::*;
use orbyn_contracts::ExplorerFileAction as Action;

/// `folder` holding `files` empty files, half of them one level down so the count is over the whole tree, not one listing.
fn fill(folder: &Path, files: usize) {
    std::fs::create_dir_all(folder.join("deep")).unwrap();
    for n in 0..files {
        let at = if n % 2 == 0 {
            folder.join("deep")
        } else {
            folder.to_path_buf()
        };
        std::fs::write(at.join(format!("f{n}")), "").unwrap();
    }
}

async fn move_big(core: &Core, project: &Project, id: &str) -> Result<()> {
    super::write::act(
        core,
        project,
        id,
        Action::Move {
            path: "big".into(),
            destination: "moved".into(),
        },
    )
    .await
}

#[tokio::test]
async fn a_folder_of_exactly_the_cap_moves_and_one_more_is_refused_in_place() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let (project, root) = project(&core, &dir, "app").await;
    let id = main_id(&core, &project).await;
    // `deep` is one entry of `big`, so the cap's worth of entries is 19,999 files plus that folder.
    fill(&root.join("big"), super::super::write::MOVE_ENTRIES - 1);
    move_big(&core, &project, &id).await.unwrap();
    assert!(root.join("moved/deep").is_dir() && !root.join("big").exists());

    std::fs::rename(root.join("moved"), root.join("big")).unwrap();
    std::fs::write(root.join("big/one-more"), "").unwrap();
    let refused = move_big(&core, &project, &id).await.unwrap_err();
    assert!(
        matches!(&refused, CoreError::Invalid(m) if m == "This folder is too large to move here."),
        "{refused:?}"
    );
    assert!(root.join("big/one-more").exists() && !root.join("moved").exists());
}
