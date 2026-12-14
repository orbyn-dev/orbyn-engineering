//! Native Azure Boards links on a project's secondary repository, through the real service.
use super::*;

const HEAD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

// The Azure extension changes the relation before a connection can fail. Keep the
// observed writes separate from the relation so a repeated add cannot pass unnoticed.
const WORK_ITEMS: &str = r#"
dir=$(dirname "$0")
item='{"id":42,"fields":{"System.TeamProject":"p","System.Title":"Fix rounding","System.State":"Active"}}'
case "$*" in
  "repos pr list "*"--creator me"*)
    if [ -f "$dir/unknown" ]; then echo '[]'; exit 0; fi
    viewer=12121212-3434-5656-7878-909090909090
    [ -f "$dir/switched" ] && viewer=21212121-4343-6565-8787-090909090909
    echo '[{"pullRequestId":5,"repository":{"id":"aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee","project":{"id":"11111111-2222-3333-4444-555555555555"}},"createdBy":{"id":"VIEWER"}}]' | sed "s/VIEWER/$viewer/" ;;
  "repos pr work-item list "*)
    if [ -f "$dir/linked" ]; then echo "[$item]"; else echo '[]'; fi ;;
  "boards work-item show "*)
    case "$*" in
      *"--id 42"*) echo "$item" ;;
      *"--id 43"*) echo '{"id":43,"fields":{"System.TeamProject":"elsewhere","System.Title":"Other","System.State":"New"}}' ;;
      *) exit 1 ;;
    esac ;;
  "repos pr work-item add "*|"repos pr work-item remove "*)
    echo "$4" >> "$dir/writes"
    case "$*" in *"--work-items 42"*) ;; *) exit 1 ;; esac
    if [ "$4" = add ]; then touch "$dir/linked"; else rm "$dir/linked"; fi
    [ -f "$dir/disconnect" ] && exit 1
    exit 0 ;;
  *) exit 1 ;;
esac
"#;

async fn boards() -> (Fixture, String) {
    let f = fixture_with_options(Options {
        args: vec!["--parent-stdin".into()],
        env: vec![
            ("ORBYN_MULTI_REPO".into(), "1".into()),
            ("ORBYN_DEV_DISABLE_PERSON_KEY".into(), "0".into()),
        ],
    })
    .await;
    assert!(f.service.person_key.is_some());
    f.hosted();
    let az = f._dir.path().join("bin/az");
    std::fs::write(
        &az,
        format!(
            "#!/bin/sh\n{}\n{WORK_ITEMS}",
            super::forges::AZURE_LIFECYCLE
        ),
    )
    .unwrap();
    std::fs::set_permissions(&az, std::fs::Permissions::from_mode(0o755)).unwrap();
    let project = f.project().await;
    let repo = add_repo(&f, &project, "azure", "https://dev.azure.com/o/p/_git/r").await;
    let url = format!("/api/projects/{project}/pulls/5/work-items?repo_id={repo}");
    (f, url)
}

fn change(list: &Value, id: u32, linked: bool) -> Value {
    json!({"id":id,"linked":linked,"head_sha":list["head_sha"],"scope":list["scope"]})
}

#[tokio::test]
async fn boards_links_require_the_person_and_the_selected_repository_and_revision() {
    let (f, url) = boards().await;
    let bin = f._dir.path().join("bin");
    let list = f.service.json(&url).await;
    assert_eq!(list["items"], json!([]));
    assert_eq!(list["head_sha"], HEAD);
    assert_eq!(list["can_edit"], true);
    assert!(!list["scope"].as_str().unwrap().is_empty());
    let link = change(&list, 42, true);
    let worker = f.service.post(&url).json(&link).send().await.unwrap();
    assert_eq!(worker.status(), 403);
    assert_eq!(
        worker.json::<Value>().await.unwrap()["code"],
        "person_required"
    );
    let ambiguous = format!("{url}&repo_id=other");
    assert_eq!(get(&f, &ambiguous).await.0, 400);
    assert_eq!(f.service.send(&ambiguous, link.clone()).await.0, 400);
    let primary = url.split_once('?').unwrap().0;
    assert_eq!(f.service.send(primary, link.clone()).await.0, 422);
    let missing_scope = json!({"id":42,"linked":true,"head_sha":HEAD});
    assert_eq!(f.service.send(&url, missing_scope).await.0, 400);
    let mut wrong = link.clone();
    wrong["scope"] = json!("another-repository");
    assert_eq!(f.service.send(&url, wrong).await.0, 400);
    std::fs::write(bin.join("switched"), "").unwrap();
    let switched = f.service.json(&url).await;
    assert_eq!(switched["can_edit"], true);
    assert_ne!(switched["scope"], list["scope"]);
    let (status, refusal) = f.service.send(&url, link.clone()).await;
    assert!((400..500).contains(&status), "{refusal}");
    std::fs::remove_file(bin.join("switched")).unwrap();
    std::fs::write(bin.join("unknown"), "").unwrap();
    let unknown = f.service.json(&url).await;
    assert_eq!(unknown["can_edit"], false);
    let (status, refusal) = f.service.send(&url, link.clone()).await;
    assert!((400..500).contains(&status), "{refusal}");
    std::fs::remove_file(bin.join("unknown")).unwrap();
    let other = change(&list, 43, true);
    assert_eq!(f.service.send(&url, other).await.0, 400);
    std::fs::write(bin.join("head"), "b".repeat(40)).unwrap();
    let (status, refusal) = f.service.send(&url, link.clone()).await;
    assert_eq!(status, 409, "{refusal}");
    assert_eq!(refusal["code"], "pull_head_changed");
    assert!(!bin.join("writes").exists());
    std::fs::write(bin.join("head"), HEAD).unwrap();

    let (status, linked) = f.service.send(&url, link).await;
    assert_eq!(status, 200, "{linked}");
    assert_eq!(
        linked["items"],
        json!([{"id":42,"title":"Fix rounding","state":"Active","url":"https://dev.azure.com/o/p/_workitems/edit/42"}])
    );
    let (status, removed) = f.service.send(&url, change(&linked, 42, false)).await;
    assert_eq!(status, 200, "{removed}");
    assert_eq!(removed["items"], json!([]));
    assert_eq!(
        std::fs::read_to_string(bin.join("writes")).unwrap(),
        "add\nremove\n"
    );
}

#[tokio::test]
async fn uncertain_boards_write_is_reconciled_by_reading_without_replaying() {
    let (f, url) = boards().await;
    let bin = f._dir.path().join("bin");
    let list = f.service.json(&url).await;
    std::fs::write(bin.join("disconnect"), "").unwrap();
    let (status, reply) = f.service.send(&url, change(&list, 42, true)).await;
    assert!(status >= 400, "{reply}");
    let refreshed = f.service.json(&url).await;
    assert_eq!(refreshed["items"][0]["id"], 42);
    let off = json!({"values":{"disabled_source_control_hosts":["azure"]}});
    assert_eq!(put_json(&f.service, "/api/preferences", off).await, 200);
    assert_eq!(get(&f, &url).await.0, 400);
    assert_eq!(
        f.service.send(&url, change(&refreshed, 42, false)).await.0,
        400
    );
    assert_eq!(
        std::fs::read_to_string(bin.join("writes")).unwrap(),
        "add\n"
    );
}
