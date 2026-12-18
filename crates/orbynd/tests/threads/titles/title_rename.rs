//! Title regeneration against a person's rename: a rename that commits while the engine is
//! answering must win, and the regenerated response must carry the renamed title.

use std::time::Duration;

use serde_json::json;

use crate::support::{self, TempDir, setup};
use crate::threads::{title_options, wait_for_title};

#[tokio::test]
async fn rename_during_title_generation_wins() {
    let dir = TempDir::new();
    let (_record, mut options) = title_options(&dir);
    // Hold the engine's title answer at a barrier until the rename has committed; a fixed
    // sleep races the rename whenever the HTTP patch is delayed under full-suite load.
    let gate = dir.path().join("title-gate");
    options.env.push((
        "ORBYN_FAKE_TITLE_GATE".into(),
        gate.to_string_lossy().into_owned(),
    ));
    let ready = gate.with_extension("ready");
    let release = gate.with_extension("release");
    // The first automatic title call is not gated: its release already exists. Only the manual
    // call below is held until the rename commits.
    std::fs::write(&release, "release").unwrap();
    let (service, thread) = setup(&dir, options, "claude").await;
    service
        .admit(&thread, "rename while the title is being written")
        .await;
    service.finished(&thread).await;
    wait_for_title(&service, &thread, "A fresh title").await;
    std::fs::remove_file(&ready).unwrap();
    std::fs::remove_file(&release).unwrap();

    let path = format!("/api/threads/{thread}/title");
    let wait_rec = async {
        support::poll_until(Duration::from_secs(30), || {
            std::future::ready(ready.exists().then_some(()))
        })
        .await
        .expect("the manual title call must reach the engine");
        let renamed = service.patch(&thread, json!({ "title": "Mine" })).await;
        std::fs::write(&release, "release").unwrap();
        renamed
    };
    let (generated, renamed) = tokio::join!(service.send(&path, json!({})), wait_rec);
    assert_eq!(renamed.0, 200);
    assert_eq!(generated.1["title"], "Mine");
    assert_eq!(
        service.json(&format!("/api/threads/{thread}")).await["title"],
        "Mine"
    );
}
