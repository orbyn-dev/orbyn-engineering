//! Source control through the real service, a local bare remote and a stand-in
//! `gh` that records its arguments and answers like the real one.

#![cfg(unix)]

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use support::{Options, Service, TempDir, run_git, setup, text_of};

struct Fixture {
    _dir: TempDir,
    service: Service,
    thread: String,
    checkout: PathBuf,
    gh_log: PathBuf,
    state_file: PathBuf,
}

const GH: &str = r#"#!/bin/sh
echo "$@" >> "$GH_LOG"
pull() {
  echo "{\"number\":$1,\"title\":\"$2\",\"url\":\"https://github.com/o/r/pull/$1\",\"state\":\"$(cat "$GH_STATE")\",\"headRefName\":\"$3\",\"baseRefName\":\"$4\",\"author\":{\"login\":\"me\"},\"isDraft\":false,\"labels\":[{\"name\":\"bug\"}],\"reviewDecision\":\"APPROVED\",\"statusCheckRollup\":[]$5}"
}
# GitHub's own viewed state: the file records each path the viewer marked viewed, one a line.
viewed() { grep -qx "$1" "$GH_VIEWED" 2>/dev/null && echo VIEWED || echo UNVIEWED; }
arg_path() { for arg in "$@"; do case "$arg" in path=*) echo "${arg#path=}";; esac; done; }
refuse_write() { [ -f "$GH_FAIL" ] && { echo "HTTP 403: Resource not accessible by integration (https://api.github.com/graphql)" >&2; exit 1; }; }
# gh api graphql binds each -f/-F field other than query and operationName as a GraphQL variable,
# and real GitHub rejects a non-null declared variable that is not provided. Match that here, so a
# mutation whose arguments do not bind cannot pass this stand-in.
graphql_variables() {
  gql_query=""
  gql_provided=""
  for gql_arg in "$@"; do
    case "$gql_arg" in
      query=*) gql_query=${gql_arg#query=} ;;
      operationName=*) ;;
      *=*) gql_provided="$gql_provided ${gql_arg%%=*}" ;;
    esac
  done
  case "$gql_query" in
    *'('*) gql_declarations=$(printf '%s' "$gql_query" | sed 's/^[^(]*(//; s/).*$//') ;;
    *) gql_declarations="" ;;
  esac
  gql_old_ifs=$IFS
  IFS=','
  for gql_declaration in $gql_declarations; do
    gql_variable=$(printf '%s' "$gql_declaration" | sed 's/^[[:space:]]*\$//; s/:.*//; s/[[:space:]]//g')
    [ -n "$gql_variable" ] || continue
    case "$gql_declaration" in
      *'!'*) gql_required=1 ;;
      *) gql_required=0 ;;
    esac
    if [ "$gql_required" = 1 ] && ! printf ' %s ' "$gql_provided" | grep -q " $gql_variable "; then
      echo "GraphQL: Variable \$$gql_variable was not provided" >&2
      exit 1
    fi
  done
  IFS=$gql_old_ifs
}
case "$1 $2" in
  "pr create") [ -f "$GH_FAIL" ] && { echo "no permission" >&2; exit 1; }
    echo "https://github.com/o/r/pull/12" ;;
  "pr view") [ "$3" = 99999 ] && { echo "GraphQL: Could not resolve to a PullRequest with the number of 99999. (repository.pullRequest)" >&2; exit 1; }
    pull 12 T feature main ',"body":"Details","comments":[{"body":"hi"}],"reviews":[],"mergeable":"MERGEABLE","headRefOid":"abc","baseRefOid":"def","additions":3,"reviewRequests":[{"login":"sam"}]' ;;
  "pr checks") echo '[{"name":"ci","state":"SUCCESS","link":"x","bucket":"pass"},{"name":"lint","state":"FAILURE","link":"y","bucket":"fail"}]'; exit 1 ;;
  "pr list") case "$*" in
      *--head*) echo "[$(pull 12 T feature main)]" ;;
      *) echo "[$(pull 3 Other h main),$(pull 4 Next i h)]" ;;
    esac ;;
  "pr merge") echo MERGED > "$GH_STATE" ;;
  "pr close") [ "$3" = 66 ] && { echo "refused" >&2; exit 1; } ;;
  "label list") echo '[{"name":"bug","description":"Broken"}]' ;;
  "api user") echo '{"login":"me"}' ;;
  "api graphql") graphql_variables "$@"; case "$*" in
      *UnmarkFileAsViewed*) refuse_write
        file=$(arg_path "$@")
        { grep -vx "$file" "$GH_VIEWED" 2>/dev/null || true; } > "$GH_VIEWED.tmp"
        mv "$GH_VIEWED.tmp" "$GH_VIEWED"
        echo '{"data":{"unmarkFileAsViewed":{"pullRequest":{"id":"PR_12"}}}}' ;;
      *MarkFileAsViewed*) refuse_write
        file=$(arg_path "$@")
        grep -qx "$file" "$GH_VIEWED" 2>/dev/null || echo "$file" >> "$GH_VIEWED"
        echo '{"data":{"markFileAsViewed":{"pullRequest":{"id":"PR_12"}}}}' ;;
      *ViewedFiles*) [ -f "$GH_RATE" ] && { echo "GraphQL: API rate limit already exceeded" >&2; exit 1; }
        case "$*" in
          *after=page2*) echo "{\"data\":{\"repository\":{\"pullRequest\":{\"id\":\"PR_12\",\"files\":{\"pageInfo\":{\"hasNextPage\":false,\"endCursor\":null},\"nodes\":[{\"path\":\"b.rs\",\"viewerViewedState\":\"$(viewed b.rs)\"}]}}}}}" ;;
          *) if [ -f "$GH_PAGED" ]; then
               echo "{\"data\":{\"repository\":{\"pullRequest\":{\"id\":\"PR_12\",\"files\":{\"pageInfo\":{\"hasNextPage\":true,\"endCursor\":\"page2\"},\"nodes\":[{\"path\":\"a.rs\",\"viewerViewedState\":\"$(viewed a.rs)\"}]}}}}}"
             elif [ -f "$GH_SHORT" ]; then
               echo "{\"data\":{\"repository\":{\"pullRequest\":{\"id\":\"PR_12\",\"files\":{\"pageInfo\":{\"hasNextPage\":false,\"endCursor\":null},\"nodes\":[{\"path\":\"a.rs\",\"viewerViewedState\":\"$(viewed a.rs)\"}]}}}}}"
             else
               echo "{\"data\":{\"repository\":{\"pullRequest\":{\"id\":\"PR_12\",\"files\":{\"pageInfo\":{\"hasNextPage\":false,\"endCursor\":null},\"nodes\":[{\"path\":\"a.rs\",\"viewerViewedState\":\"$(viewed a.rs)\"},{\"path\":\"b.rs\",\"viewerViewedState\":\"$(viewed b.rs)\"}]}}}}}"
             fi ;;
        esac ;;
      *ViewedId*) [ -f "$GH_RATE" ] && { echo "GraphQL: API rate limit already exceeded" >&2; exit 1; }
        echo '{"data":{"repository":{"pullRequest":{"id":"PR_12"}}}}' ;;
      *reviewRequests*) [ -f "$GH_FAIL" ] && { echo "Something went wrong" >&2; exit 1; }
        [ -f "$GH_RATE" ] && { echo "GraphQL: API rate limit already exceeded" >&2; exit 1; }
        echo '{"data":{"viewer":{"login":"me"},"repository":{"p3":{"createdAt":"2026-01-02T03:04:05Z","reviewRequests":{"pageInfo":{"hasNextPage":false},"nodes":[{"requestedReviewer":{"__typename":"User","login":"sam"}},{"requestedReviewer":{"__typename":"Team","slug":"core"}}]},"latestReviews":{"pageInfo":{"hasNextPage":false},"nodes":[{"author":null,"state":"APPROVED"},{"author":{"login":"me"},"state":"CHANGES_REQUESTED"}]},"comments":{"totalCount":2},"reviews":{"totalCount":2,"pageInfo":{"hasNextPage":false},"nodes":[{"comments":{"totalCount":3}},{"comments":{"totalCount":0}}]}},"p4":{"createdAt":"2026-02-02T00:00:00Z","reviewRequests":{"pageInfo":{"hasNextPage":false},"nodes":[]},"latestReviews":{"pageInfo":{"hasNextPage":false},"nodes":[]},"comments":{"totalCount":1},"reviews":{"totalCount":0,"pageInfo":{"hasNextPage":false},"nodes":[]}}}}}' ;;
      *addPullRequestReviewThreadReply*) refuse_write
        echo '{"data":{"addPullRequestReviewThreadReply":{"comment":{"id":"C_1"}}}}' ;;
      *unresolveReviewThread*) refuse_write
        echo '{"data":{"unresolveReviewThread":{"thread":{"id":"T1","isResolved":false}}}}' ;;
      *resolveReviewThread*) refuse_write
        echo '{"data":{"resolveReviewThread":{"thread":{"id":"T1","isResolved":true}}}}' ;;
      *) echo '{"data":{"repository":{"pullRequest":{"reviewThreads":{"nodes":[{"id":"T1","isResolved":false,"path":"a.rs","line":2,"comments":{"nodes":[{"databaseId":11,"body":"line","author":{"login":"them"}}]}}]}}}}}' ;;
    esac ;;
  "auth status") echo "  Logged in to github.com account octo (keyring)" >&2 ;;
  "--version "*) echo "gh version 2.0" ;;
esac
case "$*" in
  api*/issues/*/comments*) cat "$GH_COMMENTS" 2>/dev/null || echo '[{"id":7,"body":"hello","user":{"login":"me"}}]' ;;
  api*/issues/*/timeline*) echo '[{"id":1,"event":"labeled","actor":{"login":"me"}}]' ;;
  api*/pulls/*/files*) echo '[{"filename":"a.rs","status":"changed","additions":1,"deletions":2,"patch":"@@"},{"filename":"b.rs","status":"removed","additions":0,"deletions":1}]' ;;
  api*/pulls/*/reviews*--input*) cat >> "$GH_LOG" ;;
  api*assignees*) echo '[{"login":"sam"}]' ;;
esac
"#;

async fn fixture() -> Fixture {
    let dir = TempDir::new();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let gh = bin.join("gh");
    std::fs::write(&gh, GH).unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let gh_log = dir.path().join("gh-log");
    let state_file = dir.path().join("gh-state");
    std::fs::write(&state_file, "OPEN").unwrap();
    std::fs::write(dir.path().join("gh-viewed"), "").unwrap();
    let env = vec![
        (
            "GH_COMMENTS".to_owned(),
            dir.path()
                .join("library/repo/comments.json")
                .to_string_lossy()
                .into_owned(),
        ),
        (
            "PATH".to_owned(),
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        ),
        ("GH_LOG".to_owned(), gh_log.to_string_lossy().into_owned()),
        (
            "GH_STATE".to_owned(),
            state_file.to_string_lossy().into_owned(),
        ),
        (
            "GH_RATE".to_owned(),
            dir.path().join("gh-rate").to_string_lossy().into_owned(),
        ),
        (
            "GH_FAIL".to_owned(),
            dir.path().join("gh-fail").to_string_lossy().into_owned(),
        ),
        (
            "GH_VIEWED".to_owned(),
            dir.path().join("gh-viewed").to_string_lossy().into_owned(),
        ),
        (
            "GH_PAGED".to_owned(),
            dir.path().join("gh-paged").to_string_lossy().into_owned(),
        ),
        (
            "GH_SHORT".to_owned(),
            dir.path().join("gh-short").to_string_lossy().into_owned(),
        ),
    ];
    let (service, thread) = setup(
        &dir,
        Options {
            env,
            ..Options::default()
        },
        "codex",
    )
    .await;
    let checkout = dir.path().join("library/repo/project");
    run_git(&checkout, &["config", "user.email", "t@example.com"]);
    run_git(&checkout, &["config", "user.name", "T"]);
    std::fs::write(checkout.join("base.txt"), "base\n").unwrap();
    run_git(&checkout, &["add", "."]);
    run_git(&checkout, &["commit", "-q", "-m", "first"]);
    let remote = dir.path().join("remote.git");
    run_git(
        dir.path(),
        &["init", "-q", "--bare", remote.to_str().unwrap()],
    );
    run_git(
        &checkout,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    Fixture {
        _dir: dir,
        service,
        thread,
        checkout,
        gh_log,
        state_file,
    }
}

impl Fixture {
    async fn project(&self) -> String {
        let thread = self
            .service
            .json(&format!("/api/threads/{}", self.thread))
            .await;
        thread["project_id"].as_str().unwrap().to_owned()
    }

    fn log(&self) -> String {
        std::fs::read_to_string(&self.gh_log).unwrap_or_default()
    }

    /// Points origin at a GitHub-shaped URL, so forge routes go through `gh`.
    fn hosted(&self) {
        run_git(
            &self.checkout,
            &["remote", "set-url", "origin", "https://github.com/o/r.git"],
        );
    }
}

async fn act(f: &Fixture, body: Value) -> (u16, Value) {
    f.service
        .send(&format!("/api/threads/{}/git/action", f.thread), body)
        .await
}

fn phases(result: &Value) -> Vec<(String, bool)> {
    result["phases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|phase| {
            (
                phase["name"].as_str().unwrap().to_owned(),
                phase["ok"] == true,
            )
        })
        .collect()
}

fn remote_has(checkout: &Path, branch: &str) -> bool {
    std::process::Command::new("git")
        .args(["ls-remote", "--exit-code", "--heads", "origin", branch])
        .current_dir(checkout)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap()
        .success()
}

#[tokio::test]
async fn commit_push_and_pull_request_run_in_phases_and_link_the_thread() {
    let f = fixture().await;
    let (code, _) = f
        .service
        .send(
            &format!("/api/threads/{}/branches", f.thread),
            json!({ "name": "feature" }),
        )
        .await;
    assert_eq!(code, 201);
    std::fs::write(f.checkout.join("work.txt"), "work\n").unwrap();
    let (code, result) = act(
        &f,
        json!({
            "commit_message": "Add work",
            "push": true,
            "pull_request": { "title": "T", "body": "Body; rm -rf / $(id)", "base": "main" },
        }),
    )
    .await;
    assert_eq!(code, 200, "{result}");
    assert_eq!(
        phases(&result),
        [
            ("commit".to_owned(), true),
            ("push".to_owned(), true),
            ("pull_request".to_owned(), true),
        ]
    );
    assert_eq!(result["phases"][2]["url"], "https://github.com/o/r/pull/12");
    assert!(remote_has(&f.checkout, "feature"));
    let log = std::fs::read_to_string(&f.gh_log).unwrap();
    assert!(
        log.contains("--body Body; rm -rf / $(id)"),
        "arguments stay literal: {log}"
    );
    let linked = f
        .service
        .json(&format!("/api/threads/{}/pulls", f.thread))
        .await;
    assert_eq!(linked[0]["number"], 12);
    assert_eq!(linked[0]["state"], "open");
    let events = f
        .service
        .events_until(&f.thread, None, |event| {
            event["event"]["name"] == "git.phase"
                && event["event"]["value"]["name"] == "pull_request"
        })
        .await;
    assert!(!events.is_empty());
}

#[tokio::test]
async fn a_failed_phase_stops_the_rest() {
    let f = fixture().await;
    let (code, result) = act(
        &f,
        json!({
            "commit_message": "Nothing changed",
            "push": true,
        }),
    )
    .await;
    assert_eq!(code, 200);
    assert_eq!(phases(&result), [("commit".to_owned(), false)]);
    assert!(!remote_has(&f.checkout, "main"));

    std::fs::write(f.checkout.join("work.txt"), "x").unwrap();
    std::fs::write(f._dir.path().join("gh-fail"), "").unwrap();
    let (code, result) = act(
        &f,
        json!({
            "commit_message": "Work",
            "push": true,
            "pull_request": { "title": "T", "body": "Manual failure-path fixture" },
        }),
    )
    .await;
    assert_eq!(code, 200);
    assert_eq!(
        phases(&result).last().unwrap(),
        &("pull_request".to_owned(), false)
    );
    assert!(
        result["phases"][2]["message"]
            .as_str()
            .unwrap()
            .contains("no permission")
    );
    assert!(remote_has(&f.checkout, "main"), "earlier phases stand");
}

#[tokio::test]
async fn writes_wait_for_the_run_and_a_failing_commit_hook_is_honored() {
    let f = fixture().await;
    let hook = f.checkout.join(".git/hooks/pre-commit");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, "#!/bin/sh\necho hook refused >&2\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(f.checkout.join("work.txt"), "x").unwrap();
    let (_, result) = act(&f, json!({ "commit_message": "Work" })).await;
    assert!(
        result["phases"][0]["message"]
            .as_str()
            .unwrap()
            .contains("hook refused")
    );
    std::fs::remove_file(&hook).unwrap();

    let run = f.service.admit(&f.thread, "[hang]").await;
    let (code, body) = act(&f, json!({ "commit_message": "Work" })).await;
    assert_eq!(code, 409);
    assert_eq!(body["code"], "thread_busy");
    let (code, _) = f
        .service
        .send(
            &format!("/api/threads/{}/branches/switch", f.thread),
            json!({ "name": "main" }),
        )
        .await;
    assert_eq!(code, 409);
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    f.service
        .send(&format!("/api/runs/{run}/cancel"), json!({}))
        .await;
    f.service.finished(&f.thread).await;
}

#[tokio::test]
async fn branches_list_create_switch_and_refuse_bad_names() {
    let f = fixture().await;
    let path = format!("/api/threads/{}/branches", f.thread);
    let (code, _) = f.service.send(&path, json!({ "name": "--force" })).await;
    assert_eq!(code, 400);
    let (code, _) = f.service.send(&path, json!({ "name": "a..b" })).await;
    assert_eq!(code, 400);
    assert_eq!(
        f.service.send(&path, json!({ "name": "topic" })).await.0,
        201
    );
    let list = f.service.json(&path).await;
    let current: Vec<_> = list
        .as_array()
        .unwrap()
        .iter()
        .filter(|branch| branch["current"] == true)
        .collect();
    assert_eq!(current[0]["name"], "topic");
    let switch = format!("{path}/switch");
    assert_eq!(
        f.service.send(&switch, json!({ "name": "main" })).await.0,
        204
    );

    // Git refuses to overwrite local work, and the refusal reaches the client.
    std::fs::write(f.checkout.join("base.txt"), "main edit\n").unwrap();
    run_git(&f.checkout, &["commit", "-q", "-am", "on main"]);
    run_git(&f.checkout, &["switch", "-q", "topic"]);
    std::fs::write(f.checkout.join("base.txt"), "local edit\n").unwrap();
    let (code, body) = f.service.send(&switch, json!({ "name": "main" })).await;
    assert_eq!(code, 409, "{body}");
    assert_eq!(body["code"], "git_failed");
    assert_eq!(
        std::fs::read_to_string(f.checkout.join("base.txt")).unwrap(),
        "local edit\n"
    );
}

#[tokio::test]
async fn linking_a_pull_request_that_does_not_exist_answers_404() {
    let f = fixture().await;
    let pulls = format!("/api/threads/{}/pulls", f.thread);
    let (code, body) = f.service.send(&pulls, json!({ "number": 99999 })).await;
    assert_eq!(code, 404, "{body}");
}

#[tokio::test]
async fn pull_details_keep_checks_when_gh_exits_nonzero_and_merge_settles_by_rule() {
    let f = fixture().await;
    let pulls = format!("/api/threads/{}/pulls", f.thread);
    let (code, linked) = f.service.send(&pulls, json!({ "number": 12 })).await;
    assert_eq!(code, 201, "{linked}");
    let detail = f.service.json(&format!("{pulls}/12")).await;
    assert_eq!(detail["body"], "Details");
    assert_eq!(detail["pull"]["state"], "open");
    assert_eq!(detail["comments"]["comments"][0]["body"], "hi");

    let (code, _) = f
        .service
        .send(&format!("{pulls}/12/merge"), json!({ "method": "yolo" }))
        .await;
    assert_eq!(code, 400);
    let (code, body) = f
        .service
        .send(&format!("{pulls}/12/merge"), json!({ "method": "squash" }))
        .await;
    assert_eq!(code, 202, "{body}");
    assert!(
        std::fs::read_to_string(&f.gh_log)
            .unwrap()
            .contains("pr merge 12 --squash")
    );
    let thread = f.service.json(&format!("/api/threads/{}", f.thread)).await;
    assert!(thread["lifecycle"]["settled_at"].is_string(), "{thread}");
    assert_eq!(f.service.json(&pulls).await[0]["state"], "merged");
}

#[tokio::test]
async fn a_thread_that_opted_out_stays_active_after_a_merge() {
    let f = fixture().await;
    let pulls = format!("/api/threads/{}/pulls", f.thread);
    f.service.send(&pulls, json!({ "number": 12 })).await;
    f.service
        .patch(&f.thread, json!({ "auto_settle": "disabled" }))
        .await;
    std::fs::write(&f.state_file, "MERGED").unwrap();
    let (code, refreshed) = f.service.send(&format!("{pulls}/refresh"), json!({})).await;
    assert_eq!(code, 200);
    assert_eq!(refreshed[0]["state"], "merged");
    let thread = f.service.json(&format!("/api/threads/{}", f.thread)).await;
    assert!(thread["lifecycle"]["settled_at"].is_null());
}

#[tokio::test]
async fn review_list_and_publish_use_the_users_own_cli() {
    let f = fixture().await;
    let pulls = format!("/api/threads/{}/pulls", f.thread);
    f.service.send(&pulls, json!({ "number": 12 })).await;
    let (code, _) = f
        .service
        .send(
            &format!("{pulls}/12/review"),
            json!({ "event": "request_changes", "body": "Fix" }),
        )
        .await;
    assert_eq!(code, 202);
    let (code, _) = f
        .service
        .send(&format!("{pulls}/12/review"), json!({ "event": "bogus" }))
        .await;
    assert_eq!(code, 400);
    let log = std::fs::read_to_string(&f.gh_log).unwrap();
    assert!(log.contains("pr review 12 --request-changes --body Fix"));

    let thread = f.service.json(&format!("/api/threads/{}", f.thread)).await;
    let project = thread["project_id"].as_str().unwrap();
    let open = f
        .service
        .json(&format!("/api/projects/{project}/pulls"))
        .await;
    assert_eq!(open[0]["number"], 3);
    assert_eq!(open[0]["state"], "open");
    let bad = f
        .service
        .get(&format!("/api/projects/{project}/pulls?state=x"))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), 400);

    let (code, body) = f
        .service
        .send(
            &format!("/api/projects/{project}/publish"),
            json!({ "private": true }),
        )
        .await;
    assert_eq!(
        code, 400,
        "a project with a remote is already published: {body}"
    );
    run_git(&f.checkout, &["remote", "remove", "origin"]);
    let (code, _) = f
        .service
        .send(
            &format!("/api/projects/{project}/publish"),
            json!({ "private": true, "name": "r" }),
        )
        .await;
    assert_eq!(code, 202);
    assert!(
        std::fs::read_to_string(&f.gh_log)
            .unwrap()
            .contains("repo create r --private --source . --push")
    );
}

#[tokio::test]
async fn lists_narrow_and_read_into_one_shape() {
    let f = fixture().await;
    f.hosted();
    let project = f.project().await;
    let pulls = f
        .service
        .json(&format!(
            "/api/projects/{project}/pulls?state=all&q=fix&author=me&label=bug"
        ))
        .await;
    assert_eq!(pulls[0]["labels"][0], "bug");
    assert_eq!(pulls[0]["review_state"], "approved");
    let log = f.log();
    // The base list asks for exactly the fields it always has, so it is as fast as before.
    assert!(
        log.contains(
            "--json number,title,url,state,headRefName,baseRefName,author,isDraft,updatedAt,labels,reviewDecision,statusCheckRollup "
        ),
        "{log}"
    );
    assert!(pulls[0]["checks"]["failing_names"].is_array());
    assert!(
        !log.contains("graphql"),
        "the base list never asks for details"
    );
    assert!(log.contains("--state all"));
    assert!(
        log.contains("--search fix --author me --label bug"),
        "{log}"
    );
    let all = f.service.json("/api/pulls").await;
    assert_eq!(all["pulls"][0]["project_id"], project.as_str());
    assert_eq!(all["failed"].as_array().unwrap().len(), 0);
    let (code, _) = f
        .service
        .send(
            &format!("/api/projects/{project}/pulls/9/action"),
            json!({ "action": "nope" }),
        )
        .await;
    assert_eq!(code, 400);
}

#[tokio::test]
async fn detail_checks_conversation_timeline_and_files_are_normalized() {
    let f = fixture().await;
    f.hosted();
    let project = f.project().await;
    let base = format!("/api/projects/{project}/pulls/12");
    let detail = f.service.json(&base).await;
    assert_eq!(detail["mergeable"], "mergeable");
    assert_eq!(detail["reviewers"][0], "sam");
    assert_eq!(detail["additions"], 3);
    let checks = f.service.json(&format!("{base}/checks")).await;
    assert_eq!(checks[1]["state"], "fail");
    let talk = f.service.json(&format!("{base}/comments")).await;
    assert_eq!(talk["comments"][0]["author"], "me");
    assert_eq!(talk["threads"][0]["id"], "T1");
    let timeline = f.service.json(&format!("{base}/timeline")).await;
    assert_eq!(timeline[0]["kind"], "labeled");
    let (code, _) = f
        .service
        .send(
            &format!("{base}/viewed"),
            json!({ "paths": ["a.rs"], "viewed": true }),
        )
        .await;
    assert_eq!(code, 204);
    let files = f.service.json(&format!("{base}/files")).await;
    assert_eq!(files[0]["status"], "modified");
    assert_eq!(files[0]["viewed"], true);
    assert_eq!(files[1]["status"], "deleted");
    assert_eq!(files[1]["viewed"], false);
}

#[tokio::test]
async fn github_viewed_state_is_read_and_marks_sync_through_gh() {
    let f = fixture().await;
    f.hosted();
    let project = f.project().await;
    let base = format!("/api/projects/{project}/pulls/12");
    // GitHub's own state is what the files read shows, with no mark made here: a.rs was marked
    // viewed in GitHub's own UI.
    std::fs::write(f._dir.path().join("gh-viewed"), "a.rs\n").unwrap();
    let files = f.service.json(&format!("{base}/files")).await;
    assert_eq!(files[0]["path"], "a.rs");
    assert_eq!(files[0]["viewed"], true);
    assert_eq!(files[0]["viewed_synced"], true);
    assert_eq!(files[1]["viewed"], false);
    assert_eq!(files[1]["viewed_synced"], false);
    let log = f.log();
    assert!(log.contains("viewerViewedState"), "{log}");

    // A mark made here is GitHub's own mutation, and the next read shows it as GitHub's.
    let (code, reply) = f
        .service
        .send(
            &format!("{base}/viewed"),
            json!({ "paths": ["b.rs"], "viewed": true }),
        )
        .await;
    assert_eq!(code, 204, "{reply}");
    let log = f.log();
    assert!(log.contains("markFileAsViewed"), "{log}");
    assert!(log.contains("path=b.rs"), "{log}");
    let files = f.service.json(&format!("{base}/files")).await;
    assert_eq!(files[1]["viewed"], true);
    assert_eq!(files[1]["viewed_synced"], true);

    // Unmarking clears GitHub's own state.
    let (code, _) = f
        .service
        .send(
            &format!("{base}/viewed"),
            json!({ "paths": ["b.rs"], "viewed": false }),
        )
        .await;
    assert_eq!(code, 204);
    assert!(f.log().contains("unmarkFileAsViewed"), "{}", f.log());
    let files = f.service.json(&format!("{base}/files")).await;
    assert_eq!(files[1]["viewed"], false);

    let audit = f.service.json("/api/audit?limit=100").await;
    assert!(
        audit
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["action"] == "git.pull_viewed"),
        "{audit}"
    );
}

#[tokio::test]
async fn a_viewed_mark_github_did_not_save_is_kept_here_and_named() {
    let f = fixture().await;
    f.hosted();
    let project = f.project().await;
    let base = format!("/api/projects/{project}/pulls/12");
    // The page reads the files before a mark; then GitHub refuses the write, as it does for a
    // viewer without write access. The mutation itself is attempted and refused, and the
    // person's mark is kept here and the route says GitHub did not save it.
    let files = f.service.json(&format!("{base}/files")).await;
    assert_eq!(files[0]["viewed"], false);
    std::fs::write(f._dir.path().join("gh-fail"), "").unwrap();
    let (code, reply) = f
        .service
        .send(
            &format!("{base}/viewed"),
            json!({ "paths": ["b.rs"], "viewed": true }),
        )
        .await;
    assert_eq!(code, 502, "{reply}");
    assert_eq!(reply["code"], "viewed_unsynced");
    assert!(
        reply["message"].as_str().unwrap().contains("kept in Orbyn"),
        "{reply}"
    );
    let log = f.log();
    assert!(log.contains("markFileAsViewed"), "{log}");
    assert!(log.contains("path=b.rs"), "{log}");
    let files = f.service.json(&format!("{base}/files")).await;
    assert_eq!(files[1]["viewed"], true);
    assert_eq!(files[1]["viewed_synced"], false);

    // An unmark GitHub refuses keeps showing the mark it had, and says so.
    let (code, reply) = f
        .service
        .send(
            &format!("{base}/viewed"),
            json!({ "paths": ["b.rs"], "viewed": false }),
        )
        .await;
    assert_eq!(code, 502, "{reply}");
    assert!(
        reply["message"]
            .as_str()
            .unwrap()
            .contains("Orbyn keeps showing the mark it had"),
        "{reply}"
    );
    let files = f.service.json(&format!("{base}/files")).await;
    assert_eq!(files[1]["viewed"], true);

    // GitHub's GraphQL limit is spent, so its own state cannot be read either; the service's
    // kept marks stand in.
    std::fs::write(f._dir.path().join("gh-rate"), "").unwrap();
    let files = f.service.json(&format!("{base}/files?refresh=1")).await;
    assert_eq!(files[1]["viewed"], true);
    assert_eq!(files[1]["viewed_synced"], false);
    std::fs::remove_file(f._dir.path().join("gh-rate")).unwrap();
    std::fs::remove_file(f._dir.path().join("gh-fail")).unwrap();

    // GitHub is back but has no such mark: the kept mark is still shown, still not GitHub's.
    let files = f.service.json(&format!("{base}/files?refresh=1")).await;
    assert_eq!(files[1]["viewed"], true);
    assert_eq!(files[1]["viewed_synced"], false);

    // Marking it again now reaches GitHub, and the mark becomes GitHub's own.
    let (code, _) = f
        .service
        .send(
            &format!("{base}/viewed"),
            json!({ "paths": ["b.rs"], "viewed": true }),
        )
        .await;
    assert_eq!(code, 204);
    let files = f.service.json(&format!("{base}/files")).await;
    assert_eq!(files[1]["viewed"], true);
    assert_eq!(files[1]["viewed_synced"], true);
}

#[tokio::test]
async fn github_viewed_state_is_read_across_pages_and_a_short_answer_is_refused() {
    let f = fixture().await;
    f.hosted();
    let project = f.project().await;
    let base = format!("/api/projects/{project}/pulls/12");
    // GitHub holds b.rs viewed and answers in two pages; the cursor is followed and both files
    // get their own state.
    std::fs::write(f._dir.path().join("gh-viewed"), "b.rs\n").unwrap();
    std::fs::write(f._dir.path().join("gh-paged"), "").unwrap();
    let files = f.service.json(&format!("{base}/files")).await;
    assert_eq!(files[0]["viewed"], false);
    assert_eq!(files[1]["viewed"], true);
    assert_eq!(files[1]["viewed_synced"], true);
    let log = f.log();
    assert!(log.contains("after=page2"), "{log}");
    // An answer that does not name every changed file is not used at all: the service's marks
    // stand in instead of GitHub's partial answer.
    std::fs::remove_file(f._dir.path().join("gh-paged")).unwrap();
    std::fs::write(f._dir.path().join("gh-short"), "").unwrap();
    let files = f.service.json(&format!("{base}/files?refresh=1")).await;
    assert_eq!(files[0]["viewed"], false);
    assert_eq!(files[1]["viewed"], false);
    assert_eq!(files[0]["viewed_synced"], false);
}

#[tokio::test]
async fn writes_reach_the_forge_with_their_arguments_and_are_audited() {
    let f = fixture().await;
    f.hosted();
    let project = f.project().await;
    let base = format!("/api/projects/{project}/pulls/12");
    for (path, body) in [
        ("comments", json!({ "body": "plain" })),
        (
            "comments",
            json!({ "body": "on a line", "path": "a.rs", "line": 3 }),
        ),
        ("comments", json!({ "body": "reply", "reply_to": "11" })),
        (
            "comments/7/react",
            json!({ "kind": "issue", "content": "rocket" }),
        ),
        ("threads/T1/resolve", json!({ "resolved": true })),
        ("reviewers", json!({ "add": ["sam"], "remove": ["kim"] })),
        ("labels", json!({ "add": ["bug"] })),
        (
            "merge",
            json!({
                "method": "squash", "auto": true, "delete_branch": true,
                "body": "Done\n\nCo-Authored-By: Claude <noreply@anthropic.com>",
                "strip_credits": true,
            }),
        ),
        (
            "review",
            json!({
                "event": "comment", "body": "Notes",
                "comments": [{ "path": "a.rs", "line": 1, "body": "here" }],
            }),
        ),
        ("action", json!({ "action": "update_branch" })),
    ] {
        let (code, reply) = f.service.send(&format!("{base}/{path}"), body).await;
        assert_eq!(code, 202, "{path}: {reply}");
    }
    let (code, _) = f
        .service
        .send(
            &format!("{base}/comments/1%2F..%2F2/react"),
            json!({ "kind": "issue", "content": "+1" }),
        )
        .await;
    assert_eq!(code, 400);
    let (code, _) = f
        .service
        .send(
            &format!("{base}/comments/7/react"),
            json!({ "kind": "issue", "content": "shrug" }),
        )
        .await;
    assert_eq!(code, 400);
    let patched = f
        .service
        .client
        .patch(format!("{}{base}", f.service.url))
        .bearer_auth(&f.service.token)
        .json(&json!({ "title": "New", "draft": true, "maintainer_can_modify": false }))
        .send()
        .await
        .unwrap();
    assert_eq!(patched.status(), 200);
    let log = f.log();
    for expected in [
        "pr comment 12 --body plain",
        "commit_id=abc -f path=path=a.rs"
            .replace("path=path=", "path=")
            .as_str(),
        "repos/{owner}/{repo}/pulls/12/comments/11/replies",
        "repos/{owner}/{repo}/issues/comments/7/reactions -f content=rocket",
        "resolveReviewThread",
        "--add-reviewer sam --remove-reviewer kim",
        "--add-label bug",
        "pr merge 12 --squash --auto --delete-branch --body Done",
        "\"event\":\"COMMENT\"",
        "pr update-branch 12",
        "pr edit 12 --title New",
        "pr ready 12 --undo",
        "maintainer_can_modify=false",
    ] {
        assert!(log.contains(expected), "missing {expected}\n{log}");
    }
    assert!(!log.contains("Co-Authored-By"), "{log}");
    let audit = f.service.json("/api/audit?limit=100").await;
    assert!(
        audit
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["action"] == "git.merge")
    );
}

#[tokio::test]
async fn the_pull_respond_tool_replies_and_resolves_through_the_stand_in_gh() {
    let f = fixture().await;
    f.hosted();
    let (code, body) = f
        .service
        .patch(&f.thread, json!({ "permission_mode": "full_access" }))
        .await;
    assert_eq!(code, 200, "{body}");
    let call = |args: Value| format!("[mcp-call:orbyn_pull_request_respond]{args}[/mcp-call]");

    // One call replies inside the thread and resolves it: both GraphQL mutations run in order.
    let run = f
        .service
        .admit(
            &f.thread,
            &call(json!({ "number": 12, "thread": "T1", "body": "Thanks", "resolved": true })),
        )
        .await;
    let events = f
        .service
        .events_until(&f.thread, None, |event| {
            event["event"]["type"] == "RUN_FINISHED" && event["event"]["runId"] == run
        })
        .await;
    let seen = events.last().unwrap()["seq"].as_i64();
    let text = text_of(&events);
    assert_eq!(f.service.finished(&f.thread).await, "completed");
    assert!(text.contains("tool error=false"), "{text}");
    assert!(text.contains("\"replied\":true"), "{text}");
    assert!(text.contains("\"resolved\":true"), "{text}");
    let log = f.log();
    assert!(log.contains("addPullRequestReviewThreadReply"), "{log}");
    assert!(log.contains("pullRequestReviewThreadId=T1"), "{log}");
    assert!(log.contains("body=Thanks"), "{log}");
    assert!(log.contains("resolveReviewThread"), "{log}");
    assert!(log.contains("id=T1"), "{log}");
    let audit = f.service.json("/api/audit?limit=100").await;
    assert!(
        audit
            .as_array()
            .unwrap()
            .iter()
            .any(|row| { row["action"] == "git.pull_thread_respond" && row["target"] == "T1" }),
        "{audit}"
    );

    // A thread can be reopened without a reply.
    let before = f.log().len();
    let run = f
        .service
        .admit(
            &f.thread,
            &call(json!({ "number": 12, "thread": "T1", "resolved": false })),
        )
        .await;
    let events = f
        .service
        .events_until(&f.thread, seen, |event| {
            event["event"]["type"] == "RUN_FINISHED" && event["event"]["runId"] == run
        })
        .await;
    let text = text_of(&events);
    assert_eq!(f.service.finished(&f.thread).await, "completed");
    assert!(text.contains("tool error=false"), "{text}");
    assert!(text.contains("\"replied\":false"), "{text}");
    assert!(f.log()[before..].contains("unresolveReviewThread"));

    // GitHub refusing the mutation reaches the tool as its own answer, and the write is still
    // audited first.
    std::fs::write(f._dir.path().join("gh-fail"), "").unwrap();
    let run = f
        .service
        .admit(
            &f.thread,
            &call(json!({ "number": 12, "thread": "T1", "resolved": true })),
        )
        .await;
    let events = f
        .service
        .events_until(&f.thread, None, |event| {
            event["event"]["type"] == "RUN_FINISHED" && event["event"]["runId"] == run
        })
        .await;
    let text = text_of(&events);
    assert!(text.contains("tool error=true"), "{text}");
    assert!(text.contains("HTTP 403"), "{text}");
    let audit = f.service.json("/api/audit?limit=100").await;
    assert!(
        audit
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["action"] == "git.pull_thread_respond"),
        "{audit}"
    );
}

#[test]
fn the_stand_in_gh_refuses_a_mutation_whose_variable_is_not_bound() {
    let dir = TempDir::new();
    let gh = dir.path().join("gh");
    std::fs::write(&gh, GH).unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let output = std::process::Command::new(&gh)
        .args([
            "api",
            "graphql",
            "-f",
            "query=mutation($thread:ID!){resolveReviewThread(input:{threadId:$thread}){thread{id}}}",
            "-f",
            "pullRequestReviewThreadId=T1",
        ])
        .env("GH_LOG", dir.path().join("gh-log"))
        .output()
        .unwrap();
    assert!(!output.status.success(), "the unbound mutation passed");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("Variable $thread was not provided"),
        "{stderr}"
    );
}

#[tokio::test]
async fn bulk_close_reports_each_and_stacks_follow_bases() {
    let f = fixture().await;
    f.hosted();
    let project = f.project().await;
    let (code, results) = f
        .service
        .send(
            &format!("/api/projects/{project}/pulls/close"),
            json!({ "numbers": [65, 66, 67] }),
        )
        .await;
    assert_eq!(code, 200);
    assert_eq!(results[1]["ok"], false);
    assert_eq!(results[2]["ok"], true, "one refusal does not stop the rest");
    let stack = f
        .service
        .json(&format!("/api/projects/{project}/pulls/4/stack"))
        .await;
    assert_eq!(stack["layers"][0]["number"], 3);
    assert_eq!(stack["position"], 1);
    let (code, results) = f
        .service
        .send(
            &format!("/api/projects/{project}/pulls/4/stack"),
            json!({ "action": "merge", "method": "squash" }),
        )
        .await;
    assert_eq!(code, 200, "{results}");
    assert_eq!(results.as_array().unwrap().len(), 2);
    let log = f.log();
    let first = log.find("pr merge 3").unwrap();
    assert!(
        first < log.find("pr merge 4").unwrap(),
        "bottom layer first"
    );
}

#[tokio::test]
async fn a_watch_wakes_on_news_and_ends_with_the_pull_request() {
    let f = fixture().await;
    f.hosted();
    let watch = format!("/api/threads/{}/pulls/12/watch", f.thread);
    let (code, _) = f.service.send(&watch, json!({})).await;
    assert_eq!(code, 201);
    // The first pass sees a failing check, which is news.
    let (code, _) = f.service.send("/api/watches/check", json!({})).await;
    assert_eq!(code, 204);
    assert_eq!(f.service.finished(&f.thread).await, "completed");
    let events = f.service.all_events(&f.thread).await;
    assert!(
        format!("{events:?}").contains("A check failed."),
        "{events:?}"
    );
    // Nothing moved, so the next pass stays quiet.
    let (code, _) = f.service.send("/api/watches/check", json!({})).await;
    assert_eq!(code, 204);
    let queue = f
        .service
        .json(&format!("/api/threads/{}/queue", f.thread))
        .await;
    assert_eq!(queue.as_array().unwrap().len(), 0);
    let list = f
        .service
        .json(&format!("/api/threads/{}/watches", f.thread))
        .await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    // A comment from someone else wakes it; your own would not.
    let comments = f.checkout.parent().unwrap().join("comments.json");
    std::fs::write(
        &comments,
        r#"[{"id":8,"body":"hey","user":{"login":"them"}}]"#,
    )
    .unwrap();
    std::fs::write(&f.state_file, "MERGED").unwrap();
    let (code, _) = f.service.send("/api/watches/check", json!({})).await;
    assert_eq!(code, 204);
    let list = f
        .service
        .json(&format!("/api/threads/{}/watches", f.thread))
        .await;
    assert_eq!(list.as_array().unwrap().len(), 0, "a merge ends the watch");
}

#[tokio::test]
async fn settling_ends_watches_and_a_settled_thread_cannot_start_one() {
    let f = fixture().await;
    f.hosted();
    let watch = format!("/api/threads/{}/pulls/12/watch", f.thread);
    assert_eq!(f.service.send(&watch, json!({})).await.0, 201);
    let (code, _) = f.service.patch(&f.thread, json!({ "settled": true })).await;
    assert_eq!(code, 200);
    let list = f
        .service
        .json(&format!("/api/threads/{}/watches", f.thread))
        .await;
    assert_eq!(list.as_array().unwrap().len(), 0);
    assert_eq!(f.service.send(&watch, json!({})).await.0, 400);
}

#[tokio::test]
async fn refresh_links_the_branch_pull_request_on_its_own() {
    let f = fixture().await;
    f.hosted();
    let (code, _) = f
        .service
        .send(
            &format!("/api/threads/{}/branches", f.thread),
            json!({ "name": "feature" }),
        )
        .await;
    assert_eq!(code, 201);
    let (code, linked) = f
        .service
        .send(
            &format!("/api/threads/{}/pulls/refresh", f.thread),
            json!({}),
        )
        .await;
    assert_eq!(code, 200, "{linked}");
    assert_eq!(linked[0]["number"], 12);
}

#[tokio::test]
async fn linked_threads_list_the_projects_threads_that_link_the_pull_request() {
    let f = fixture().await;
    f.hosted();
    let project = f.project().await;
    let (code, _) = f
        .service
        .send(
            &format!("/api/threads/{}/branches", f.thread),
            json!({ "name": "feature" }),
        )
        .await;
    assert_eq!(code, 201);
    let (code, linked) = f
        .service
        .send(
            &format!("/api/threads/{}/pulls/refresh", f.thread),
            json!({}),
        )
        .await;
    assert_eq!(code, 200, "{linked}");
    assert_eq!(linked[0]["number"], 12);
    // Same project, but this thread links no pull request.
    let unlinked = f.service.thread(&project, "codex").await;
    let threads = f
        .service
        .json(&format!("/api/projects/{project}/pulls/12/linked-threads"))
        .await;
    let ids: Vec<&str> = threads
        .as_array()
        .unwrap()
        .iter()
        .map(|thread| thread["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [f.thread.as_str()], "only the linking thread");
    assert_ne!(unlinked, f.thread);
    assert_eq!(threads[0]["project_id"], project.as_str());
    // A number nothing links in this project answers with no threads, not an error.
    let none = f
        .service
        .json(&format!("/api/projects/{project}/pulls/3/linked-threads"))
        .await;
    assert_eq!(none, json!([]));
}

#[tokio::test]
async fn thread_link_metadata_is_the_thread_row() {
    let f = fixture().await;
    f.hosted();
    let project = f.project().await;
    let (code, body) = f
        .service
        .send(
            &format!("/api/threads/{}/pulls", f.thread),
            json!({ "number": 12 }),
        )
        .await;
    assert_eq!(code, 201, "{body}");
    let thread = f.service.json(&format!("/api/threads/{}", f.thread)).await;
    let linked = f
        .service
        .json(&format!("/api/projects/{project}/pulls/12/linked-threads"))
        .await;
    let link = &linked[0];
    assert_eq!(link["id"], thread["id"]);
    assert_eq!(link["title"], thread["title"]);
    assert_eq!(link["project_id"], thread["project_id"]);
    assert_eq!(link["active_run"], thread["active_run"]);
    assert_eq!(link["id"], f.thread.as_str());
    assert_eq!(link["project_id"], project.as_str());
    assert_eq!(link["active_run"], Value::Null);
}

#[tokio::test]
async fn change_breakdown_counts_the_files_by_change_kind() {
    let f = fixture().await;
    f.hosted();
    let project = f.project().await;
    let breakdown = f
        .service
        .json(&format!("/api/projects/{project}/pulls/12/breakdown"))
        .await;
    assert_eq!(breakdown["files"], 2);
    assert_eq!(breakdown["added"], 0);
    assert_eq!(breakdown["modified"], 1);
    assert_eq!(breakdown["deleted"], 1);
    assert_eq!(breakdown["renamed"], 0);
    assert_eq!(breakdown["additions"], 1);
    assert_eq!(breakdown["deletions"], 3);
    // The counts are the same file rows the files read serves.
    let files = f
        .service
        .json(&format!("/api/projects/{project}/pulls/12/files"))
        .await;
    assert_eq!(files.as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn forges_report_each_cli_and_bitbucket_says_why_not() {
    let f = fixture().await;
    let forges = f.service.json("/api/forges").await;
    let github = forges
        .as_array()
        .unwrap()
        .iter()
        .find(|forge| forge["id"] == "github")
        .unwrap();
    assert_eq!(github["installed"], true);
    assert_eq!(github["signed_in"], true);
    assert_eq!(github["enabled"], true);
    assert_eq!(github["accounts"][0], "octo");
    assert_eq!(github["viewer"], "me");
    let bitbucket = forges
        .as_array()
        .unwrap()
        .iter()
        .find(|forge| forge["id"] == "bitbucket")
        .unwrap();
    assert!(bitbucket["program"].is_null());
    assert!(bitbucket["problem"].as_str().unwrap().contains("tokens"));
    // Turning a host off is a setting; the list still carries its real CLI state.
    let off = json!({ "values": { "disabled_source_control_hosts": ["github"] } });
    assert_eq!(put_json(&f.service, "/api/preferences", off).await, 200);
    let forges = f.service.json("/api/forges").await;
    let github = forges
        .as_array()
        .unwrap()
        .iter()
        .find(|forge| forge["id"] == "github")
        .unwrap();
    assert_eq!(github["enabled"], false);
    assert_eq!(github["signed_in"], true);
    f.hosted();
    run_git(
        &f.checkout,
        &["remote", "set-url", "origin", "git@bitbucket.org:o/r.git"],
    );
    let project = f.project().await;
    let response = f
        .service
        .get(&format!("/api/projects/{project}/pulls"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 422);
}

/// Stand-ins for the other CLIs: each logs its arguments and prints one record in
/// that tool's own JSON. They prove the routing and parsing, not the real flags.
const OTHER_CLIS: &[(&str, &str, &str)] = &[
    (
        "glab",
        "https://gitlab.com/o/r.git",
        r#"[{"iid":5,"title":"Lab","web_url":"u","state":"opened","source_branch":"h","target_branch":"main","author":{"username":"a"}}]"#,
    ),
    (
        "az",
        "https://dev.azure.com/o/p/_git/r",
        r#"[{"pullRequestId":5,"title":"Lab","status":"active","sourceRefName":"refs/heads/h","targetRefName":"refs/heads/main","createdBy":{"displayName":"a"}}]"#,
    ),
    (
        "tea",
        "https://codeberg.org/o/r.git",
        r#"[{"index":5,"title":"Lab","state":"open","head":"h","base":"main","poster":"a"}]"#,
    ),
];

#[tokio::test]
async fn gitlab_azure_and_forgejo_list_and_merge_through_their_own_clis() {
    let f = fixture().await;
    let dir = f
        .checkout
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let project = f.project().await;
    for (program, remote, reply) in OTHER_CLIS {
        let script = format!("#!/bin/sh\necho \"{program} $@\" >> \"$GH_LOG\"\necho '{reply}'\n");
        let path = dir.join("bin").join(program);
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        run_git(&f.checkout, &["remote", "set-url", "origin", remote]);
        let pulls = f
            .service
            .json(&format!("/api/projects/{project}/pulls"))
            .await;
        assert_eq!(pulls[0]["number"], 5, "{program}: {pulls}");
        assert_eq!(pulls[0]["state"], "open", "{program}");
        assert_eq!(pulls[0]["head"], "h", "{program}");
        assert_eq!(pulls[0]["author"], "a", "{program}");
        let (code, body) = f
            .service
            .send(
                &format!("/api/projects/{project}/pulls/5/merge"),
                json!({ "method": "squash", "delete_branch": true }),
            )
            .await;
        assert_eq!(code, 202, "{program}: {body}");
    }
    let log = f.log();
    for expected in [
        "glab mr merge 5 --yes --squash --remove-source-branch",
        "az repos pr update --id 5 --detect true --status completed --squash true",
        "tea pulls merge --style squash 5",
    ] {
        assert!(log.contains(expected), "missing {expected}\n{log}");
    }
    // A forge with no route for this says so instead of guessing.
    let (code, body) = f
        .service
        .send(
            &format!("/api/projects/{project}/pulls/5/comments"),
            json!({ "body": "hi" }),
        )
        .await;
    assert_eq!((code, body["code"].as_str()), (422, Some("unsupported")));
}

/// Stand-ins that answer the head read with a sha from a file beside them, or fail when told to.
/// `read` is the part of the command that asks for the pull request.
const HEAD_CLIS: &[(&str, &str, &str, &str)] = &[
    (
        "glab",
        "https://gitlab.com/o/r.git",
        "mr view",
        r#"{"iid":5,"sha":"HEAD"}"#,
    ),
    (
        "az",
        "https://dev.azure.com/o/p/_git/r",
        "repos pr show",
        r#"{"pullRequestId":5,"lastMergeSourceCommit":{"commitId":"HEAD"}}"#,
    ),
    (
        "tea",
        "https://codeberg.org/o/r.git",
        "api repos",
        r#"{"head":{"sha":"HEAD"}}"#,
    ),
];

#[tokio::test]
async fn forges_without_a_head_flag_read_the_head_before_they_merge() {
    let f = fixture().await;
    let dir = f
        .checkout
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let bin = dir.join("bin");
    let project = f.project().await;
    for (program, remote, read, reply) in HEAD_CLIS {
        let script = format!(
            "#!/bin/sh\necho \"{program} $@\" >> \"$GH_LOG\"\ncase \"$*\" in\n  *'{read}'*) [ -f \"{dir}/unreadable\" ] && {{ echo boom >&2; exit 1; }}\n    echo '{reply}' | sed \"s/HEAD/$(cat {dir}/head)/\" ;;\nesac\n",
            dir = bin.display()
        );
        let path = bin.join(program);
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        run_git(&f.checkout, &["remote", "set-url", "origin", remote]);
        let merge = |expected: Option<&str>| {
            let mut body =
                json!({ "method": if *program == "glab" { "rebase" } else { "squash" } });
            if let Some(head) = expected {
                body["expected_head"] = json!(head);
            }
            let service = &f.service;
            let url = format!("/api/projects/{project}/pulls/5/merge");
            async move { service.send(&url, body).await }
        };
        let merged = |log: &str| {
            log.lines()
                .filter(|line| line.contains("merge") || line.contains("update --id"))
                .count()
        };
        let _ = std::fs::remove_file(bin.join("unreadable"));
        std::fs::write(bin.join("head"), "aaa").unwrap();

        // A match merges, after one read of the head.
        let before = merged(&f.log());
        let (code, body) = merge(Some("aaa")).await;
        assert_eq!(code, 202, "{program}: {body}");
        assert_eq!(merged(&f.log()), before + 1, "{program}");
        assert!(f.log().contains(read), "{program} read the head first");

        // A head that moved refuses with its own code and merges nothing.
        std::fs::write(bin.join("head"), "bbb").unwrap();
        let before = merged(&f.log());
        let (code, body) = merge(Some("aaa")).await;
        assert_eq!(
            (code, body["code"].as_str()),
            (409, Some("pull_head_changed")),
            "{program}: {body}"
        );
        assert_eq!(merged(&f.log()), before, "{program}");

        // A head that cannot be read fails closed.
        std::fs::write(bin.join("unreadable"), "").unwrap();
        let (code, body) = merge(Some("aaa")).await;
        assert_ne!(code, 202, "{program}: {body}");
        assert!(
            body["message"]
                .as_str()
                .unwrap_or("")
                .contains("not merged"),
            "{program}: {body}"
        );
        assert_eq!(merged(&f.log()), before, "{program}");

        // With no expected head there is nothing to compare, so no read and the merge goes ahead.
        std::fs::write(bin.join("head"), "ccc").unwrap();
        let _ = std::fs::remove_file(bin.join("unreadable"));
        let reads = f.log().matches(read).count();
        let (code, _) = merge(None).await;
        assert_eq!(code, 202, "{program}");
        assert_eq!(
            f.log().matches(read).count(),
            reads,
            "{program} read nothing"
        );
    }
}

#[tokio::test]
async fn github_and_a_gitlab_merge_that_is_not_a_rebase_leave_the_head_check_to_the_forge() {
    let f = fixture().await;
    let dir = f
        .checkout
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let project = f.project().await;
    // GitHub: the flag goes with the merge, and the head is not read first.
    f.hosted();
    let before = f.log().matches("pr view").count();
    let (code, _) = f
        .service
        .send(
            &format!("/api/projects/{project}/pulls/12/merge"),
            json!({ "method": "squash", "expected_head": "abc" }),
        )
        .await;
    assert_eq!(code, 202);
    let log = f.log();
    assert!(
        log.contains("pr merge 12 --squash --match-head-commit abc"),
        "{log}"
    );
    assert_eq!(log.matches("pr view").count(), before, "{log}");
    // GitLab squash: the flag goes with the merge, and nothing is read first.
    let script = "#!/bin/sh\necho \"glab $@\" >> \"$GH_LOG\"\n";
    let path = dir.join("bin").join("glab");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    run_git(
        &f.checkout,
        &["remote", "set-url", "origin", "https://gitlab.com/o/r.git"],
    );
    let (code, _) = f
        .service
        .send(
            &format!("/api/projects/{project}/pulls/5/merge"),
            json!({ "method": "squash", "expected_head": "abc" }),
        )
        .await;
    assert_eq!(code, 202);
    let log = f.log();
    assert!(
        log.contains("glab mr merge 5 --yes --squash --sha abc"),
        "{log}"
    );
    assert!(!log.contains("mr view"), "{log}");
}

/// The first message a thread was sent, as its prompt events carry it.
async fn prompt_of(service: &Service, thread: &str) -> String {
    service.finished(thread).await;
    service
        .all_events(thread)
        .await
        .iter()
        .filter(|event| event["event"]["type"] == "TEXT_MESSAGE_CONTENT")
        .filter(|event| {
            event["event"]["messageId"]
                .as_str()
                .unwrap_or_default()
                .ends_with(":prompt")
        })
        .filter_map(|event| event["event"]["delta"].as_str())
        .collect()
}

async fn put_json(service: &Service, path: &str, body: Value) -> u16 {
    service
        .client
        .put(format!("{}{path}", service.url))
        .bearer_auth(&service.token)
        .json(&body)
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

#[tokio::test]
async fn a_review_guide_is_written_by_a_linked_thread_that_reads_the_pull_request() {
    let f = fixture().await;
    f.hosted();
    let project = f.project().await;
    let guide = format!("/api/projects/{project}/pulls/12/guide");
    let state = f.service.json(&guide).await;
    assert_eq!(state, json!({ "enabled": false, "guide": null }));
    let (code, refused) = f.service.send(&guide, json!({ "engine": "codex" })).await;
    assert!((400..500).contains(&code), "{refused}");
    assert!(refused.to_string().contains("Review guides are off"));

    let preferences = format!("/api/projects/{project}/preferences");
    let on = json!({ "values": {
        "review_guides_enabled": true,
        "review_guide_instructions": "Lead with the migration.",
        "review_guide_model": "guide-model",
    } });
    assert_eq!(put_json(&f.service, &preferences, on).await, 200);
    assert_eq!(f.service.json(&guide).await["enabled"], true);
    let (code, thread) = f.service.send(&guide, json!({ "engine": "codex" })).await;
    assert_eq!(code, 201, "{thread}");
    let id = thread["id"].as_str().unwrap();
    assert_eq!(thread["title"], "Review guide for #12");
    assert_eq!(thread["project_id"], project.as_str());
    assert!(thread["worktree"].is_null());
    let linked = f.service.json(&format!("/api/threads/{id}/pulls")).await;
    assert_eq!(linked[0]["number"], 12);
    let prompt = prompt_of(&f.service, id).await;
    assert!(
        prompt.contains("pull request #12, \"T\" at commit abc"),
        "{prompt}"
    );
    assert!(prompt.contains("with `gh`"), "{prompt}");
    assert!(prompt.contains("`orbyn_pull_guide_write` once with number 12, head_sha \"abc\""));
    assert!(
        !f.log().contains("pr comment"),
        "reading writes nothing to the forge"
    );
}

#[tokio::test]
async fn details_come_from_one_batched_query_and_merge_per_pull_request() {
    let f = fixture().await;
    f.hosted();
    let project = f.project().await;
    let asked = |log: &str| {
        log.lines()
            .filter(|line| line.contains("reviewRequests"))
            .count()
    };
    let body = |fresh: bool| {
        json!({ "fresh": fresh, "pulls": [
            { "project_id": project, "number": 3, "updated_at": "t1" },
            { "project_id": project, "number": 4, "updated_at": "t1" },
        ] })
    };
    let (code, response) = f.service.send("/api/pulls/details", body(false)).await;
    assert_eq!(code, 200, "{response}");
    let first = &response["details"][0];
    assert_eq!(first["number"], 3);
    assert_eq!(first["comment_count"], 5);
    assert_eq!(first["requested_reviewers"][1]["kind"], "team");
    assert_eq!(first["viewer_review_state"], "changes_requested");
    assert_eq!(response["details"][1]["comment_count"], 1);
    assert_eq!(response["paused"].as_array().unwrap().len(), 0);
    assert_eq!(asked(&f.log()), 1);
    // Known details are reused, a changed pull request is asked again, fresh recounts.
    f.service.send("/api/pulls/details", body(false)).await;
    assert_eq!(asked(&f.log()), 1, "an unchanged row reuses its details");
    let changed = json!({ "pulls": [{ "project_id": project, "number": 3, "updated_at": "t2" }] });
    f.service.send("/api/pulls/details", changed).await;
    assert_eq!(asked(&f.log()), 2, "a changed updated_at asks again");
    f.service.send("/api/pulls/details", body(true)).await;
    assert_eq!(asked(&f.log()), 3, "fresh bypasses the cache");
}

#[tokio::test]
async fn details_repeats_count_once_extras_are_ignored_and_queries_are_batched() {
    let f = fixture().await;
    f.hosted();
    let project = f.project().await;
    // 3 twice, then 4..=121: 119 distinct rows asked, the first 100 kept.
    let mut numbers = vec![3, 3];
    numbers.extend(4..=121);
    let pulls: Vec<Value> = numbers
        .iter()
        .map(|n| json!({ "project_id": project, "number": n }))
        .collect();
    let (code, response) = f
        .service
        .send("/api/pulls/details", json!({ "pulls": pulls }))
        .await;
    assert_eq!(code, 200, "{response}");
    assert_eq!(response["details"].as_array().unwrap().len(), 2);
    let log = f.log();
    let queries: Vec<&str> = log
        .lines()
        .filter(|l| l.contains("reviewRequests"))
        .collect();
    assert_eq!(queries.len(), 4, "100 rows make four batches of 25");
    assert!(
        queries
            .iter()
            .all(|q| q.matches("pullRequest(").count() == 25)
    );
    assert!(log.contains("p102:") && !log.contains("p103:"));
}

#[tokio::test]
async fn a_failed_query_keeps_the_cached_rows_and_leaves_out_the_rest() {
    let f = fixture().await;
    f.hosted();
    let project = f.project().await;
    let row = |n: u64| json!({ "project_id": project, "number": n, "updated_at": "t1" });
    f.service
        .send("/api/pulls/details", json!({ "pulls": [row(3)] }))
        .await;
    std::fs::write(f._dir.path().join("gh-fail"), "").unwrap();
    let (code, response) = f
        .service
        .send("/api/pulls/details", json!({ "pulls": [row(3), row(4)] }))
        .await;
    assert_eq!(code, 200, "{response}");
    let numbers: Vec<u64> = response["details"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["number"].as_u64().unwrap())
        .collect();
    assert_eq!(
        numbers,
        vec![3],
        "the cached row stays, the asked one is absent"
    );
    assert_eq!(response["paused"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn a_spent_rate_limit_withholds_every_detail_and_names_them() {
    let f = fixture().await;
    f.hosted();
    let project = f.project().await;
    let body = json!({ "pulls": [{ "project_id": project, "number": 3 }] });
    std::fs::write(f._dir.path().join("gh-rate"), "").unwrap();
    let (_, limited) = f.service.send("/api/pulls/details", body.clone()).await;
    assert_eq!(
        limited["details"].as_array().unwrap().len(),
        0,
        "never partial"
    );
    let paused: Vec<&str> = limited["paused"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_str().unwrap())
        .collect();
    assert!(paused.contains(&"comment_count") && paused.contains(&"requested_reviewers"));
    assert!(
        limited["resume_at"]
            .as_str()
            .is_some_and(|at| at.ends_with('Z')),
        "{limited}"
    );
    // The pause holds without asking GitHub again.
    std::fs::remove_file(f._dir.path().join("gh-rate")).unwrap();
    let before = f.log();
    let (_, again) = f.service.send("/api/pulls/details", body).await;
    assert_eq!(again["paused"], limited["paused"]);
    assert_eq!(f.log(), before);
}
