//! A mark from one viewer or revision must never move with a cached files response (#3308).
use super::*;

const HEAD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const NEXT: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

const GT: &str = r#"#!/bin/sh
dir=$(dirname "$0")
head=$(cat "$dir/head")
viewer=$(cat "$dir/viewer")
uid=7
[ "$viewer" = "ada" ] || uid=8
base=https://codeberg.org
case "$*" in
  --version) echo 'gt version 2.1.0' ;;
  "auth status "*) echo "[{\"host\":\"$base\",\"user\":\"$viewer\",\"active\":true,\"credential_available\":true}]" ;;
  *"/api/v1/user") echo "{\"login\":\"$viewer\",\"id\":$uid}" ;;
  *"/api/v1/repos/o/"*)
    case "$*" in
      *"/repos/o/primary"*) repo=o/primary; id=11 ;;
      *"/repos/o/linked"*) repo=o/linked; id=12 ;;
      *) exit 1 ;;
    esac
    detail="{\"id\":$id,\"full_name\":\"$repo\",\"html_url\":\"$base/$repo\",\"permissions\":{\"pull\":true}}"
    case "$*" in
      *"/pulls/12/files?"*) echo '[{"filename":"a.rs","status":"modified"}]' ;;
      *"/pulls/12.diff") printf 'diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-x\n+y\n' ;;
      *"/pulls/12") echo "{\"number\":12,\"state\":\"open\",\"html_url\":\"$base/$repo/pulls/12\",\"head\":{\"sha\":\"$head\",\"ref\":\"feature\",\"repo\":$detail},\"base\":{\"sha\":\"cccccccccccccccccccccccccccccccccccccccc\",\"ref\":\"main\",\"repo\":$detail}}" ;;
      *"/repos/$repo") echo "$detail" ;;
      *) exit 1 ;;
    esac ;;
  *) exit 1 ;;
esac
"#;

fn install(bin: &Path, name: &str, script: &str) {
    let path = bin.join(name);
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

async fn changed(f: &Fixture, url: &str, request: Value) {
    let (code, reply) = f.service.send(url, request).await;
    assert_eq!(code, 409, "{reply}");
    assert_eq!(reply["code"], "pull_head_changed");
}

#[tokio::test]
async fn forgejo_marks_are_bound_to_repository_viewer_and_revision() {
    let f = fixture_with(vec![("ORBYN_MULTI_REPO".into(), "1".into())]).await;
    let bin = f._dir.path().join("bin");
    install(&bin, "gt", GT);
    std::fs::write(bin.join("head"), HEAD).unwrap();
    std::fs::write(bin.join("viewer"), "ada").unwrap();
    run_git(
        &f.checkout,
        &[
            "remote",
            "set-url",
            "origin",
            "https://codeberg.org/o/primary.git",
        ],
    );
    let project = f.project().await;
    let repo = add_repo(&f, &project, "linked", "https://codeberg.org/o/linked.git").await;
    let base = format!("/api/projects/{project}/pulls/12");
    let files = format!("{base}/files?repo_id={repo}&expected_head={HEAD}");
    let viewed = format!("{base}/viewed?repo_id={repo}");
    let rows = f.service.json(&files).await;
    assert_eq!(rows[0]["path"], "a.rs");
    let scope = rows[0]["viewed_scope"].as_str().unwrap();
    assert!(!scope.is_empty());
    let mark = json!({"paths":["a.rs"],"viewed":true,"expected_head":HEAD,"viewed_scope":scope});
    changed(&f, &viewed, json!({"paths":["a.rs"],"viewed":true})).await;
    changed(&f, &format!("{base}/viewed"), mark.clone()).await;
    let (code, body) = f.service.send(&viewed, mark.clone()).await;
    assert_eq!(code, 204, "{body}");
    assert_eq!(f.service.json(&files).await[0]["viewed"], true);
    let primary = f
        .service
        .json(&format!("{base}/files?expected_head={HEAD}"))
        .await;
    assert_eq!(primary[0]["viewed"], false);

    std::fs::write(bin.join("viewer"), "bea").unwrap();
    let other = f.service.json(&files).await;
    assert_eq!(other[0]["viewed"], false);
    assert_ne!(other[0]["viewed_scope"], scope);
    changed(&f, &viewed, mark.clone()).await;
    std::fs::write(bin.join("viewer"), "ada").unwrap();
    assert_eq!(f.service.json(&files).await[0]["viewed"], true);

    std::fs::write(bin.join("head"), NEXT).unwrap();
    let (code, reply) = get(&f, &files).await;
    assert_eq!(code, 409, "{reply}");
    assert_eq!(reply["code"], "pull_head_changed");
    changed(&f, &viewed, mark).await;
    let latest = f.service.json(&files.replace(HEAD, NEXT)).await;
    assert_eq!(latest[0]["viewed"], false);
    assert_ne!(latest[0]["viewed_scope"], scope);
}

#[tokio::test]
async fn azure_marks_require_a_verified_viewer_even_when_files_are_cached() {
    let f = fixture().await;
    let bin = f._dir.path().join("bin");
    let reads = r#"
case "$*" in
  *"--resource pullRequestIterations"*)
    echo '{"value":[{"id":2,"sourceRefCommit":{"commitId":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},"targetRefCommit":{"commitId":"cccccccccccccccccccccccccccccccccccccccc"},"commonRefCommit":{"commitId":"cccccccccccccccccccccccccccccccccccccccc"}}]}' ;;
  *"--resource pullRequestIterationChanges"*)
    echo '{"changeEntries":[{"changeType":"edit","item":{"path":"/a.rs","gitObjectType":"blob"}}]}' ;;
  "repos pr list "*"--creator me"*)
    if [ -f "$(dirname "$0")/unknown" ]; then
      echo '[]'
    else
      echo '[{"pullRequestId":5,"repository":{"id":"aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee","project":{"id":"11111111-2222-3333-4444-555555555555"}},"createdBy":{"id":"12121212-3434-5656-7878-909090909090"}}]'
    fi ;;
  *) exit 1 ;;
esac
"#;
    install(
        &bin,
        "az",
        &format!("#!/bin/sh\n{}\n{reads}", super::forges::AZURE_LIFECYCLE),
    );
    run_git(
        &f.checkout,
        &[
            "remote",
            "set-url",
            "origin",
            "https://dev.azure.com/o/p/_git/r",
        ],
    );
    let base = format!("/api/projects/{}/pulls/5", f.project().await);
    let files = format!("{base}/files?expected_head={HEAD}");
    let viewed = format!("{base}/viewed");
    let rows = f.service.json(&files).await;
    let scope = rows[0]["viewed_scope"].as_str().unwrap();
    let mark = json!({"paths":["a.rs"],"viewed":true,"expected_head":HEAD,"viewed_scope":scope});
    let (code, body) = f.service.send(&viewed, mark.clone()).await;
    assert_eq!(code, 204, "{body}");
    assert_eq!(f.service.json(&files).await[0]["viewed"], true);
    std::fs::write(bin.join("unknown"), "").unwrap();
    let rows = f.service.json(&files).await;
    assert_eq!(rows[0]["path"], "a.rs");
    assert!(rows[0]["viewed_scope"].is_null());
    assert_eq!(rows[0]["viewed"], false);
    changed(&f, &viewed, mark).await;
}
