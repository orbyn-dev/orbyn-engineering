//! `GET /api/issues/templates` at the real HTTP edge (docs/issues.md, "Create, comment, react, templates and project
//! binding"). The router and Core are real; the one thing replaced is the person's `gh`, a shell script that answers
//! the contents API reads from files and logs every call, so each case also states how many reads the route made.
//! GitHub is the tracker because it is the only one whose source is the person's own CLI, with no stand-in server.

#![cfg(unix)]

mod support;

use std::os::unix::fs::PermissionsExt;

use base64::Engine;
use serde_json::{Value, json};
use support::{Options, Service, TempDir};

const FOLDER: &str = "repos/acme/app/contents/.github/ISSUE_TEMPLATE";

fn contents(name: &str, text: &str) -> Value {
    let wrapped: String = base64::engine::general_purpose::STANDARD
        .encode(text)
        .as_bytes()
        .chunks(60)
        .map(|chunk| format!("{}\n", std::str::from_utf8(chunk).unwrap()))
        .collect();
    json!({
        "name": name,
        "path": format!(".github/ISSUE_TEMPLATE/{name}"),
        "type": "file",
        "encoding": "base64",
        "content": wrapped,
    })
}

fn listing(entries: &[(&str, &str)]) -> Value {
    Value::Array(
        entries
            .iter()
            .map(|(name, kind)| {
                json!({ "name": name, "path": format!(".github/ISSUE_TEMPLATE/{name}"), "type": kind })
            })
            .collect(),
    )
}

/// A `gh` that answers `gh api <FOLDER>` and `gh api <FOLDER>/<file>` from `answers/<file>` (`folder.json` for the
/// folder), logs every argument list to `calls.log`, and fails with GitHub's own 404 words for anything else.
fn stand_in_gh(dir: &TempDir, folder: Option<Value>, files: &[(&str, Value)]) {
    let bin = dir.path().join("bin");
    let answers = dir.path().join("answers");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(&answers).unwrap();
    if let Some(folder) = folder {
        std::fs::write(answers.join("folder.json"), folder.to_string()).unwrap();
    }
    for (name, value) in files {
        std::fs::write(answers.join(name), value.to_string()).unwrap();
    }
    let script = format!(
        "#!/bin/sh\necho \"$*\" >> '{log}'\n\
         if [ \"$1\" = api ] && [ \"$2\" = '{FOLDER}' ] && [ -f '{a}/folder.json' ]; then cat '{a}/folder.json'; exit 0; fi\n\
         if [ \"$1\" = api ]; then f=\"${{2#{FOLDER}/}}\"; if [ \"$f\" != \"$2\" ] && [ -f \"{a}/$f\" ]; then cat \"{a}/$f\"; exit 0; fi; fi\n\
         echo 'gh: Not Found (HTTP 404)' >&2\nexit 1\n",
        log = dir.path().join("calls.log").display(),
        a = answers.display(),
    );
    std::fs::write(bin.join("gh"), script).unwrap();
    std::fs::set_permissions(bin.join("gh"), std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn calls(dir: &TempDir) -> Vec<String> {
    std::fs::read_to_string(dir.path().join("calls.log"))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn options(dir: &TempDir, issues: bool) -> Options {
    let mut paths = vec![dir.path().join("bin")];
    paths.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    Options {
        args: Vec::new(),
        env: vec![
            (
                "PATH".into(),
                std::env::join_paths(paths)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
            ),
            ("ORBYN_ISSUES".into(), if issues { "1" } else { "0" }.into()),
        ],
    }
}

async fn connected(dir: &TempDir) -> Service {
    let service = Service::start(&dir.path().join("data"), options(dir, true));
    let (status, body) = service
        .send(
            "/api/issues/trackers/github/connect",
            json!({ "scope": "acme/app" }),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    service
}

async fn read(service: &Service, query: &str) -> (u16, Value) {
    let response = service
        .get(&format!("/api/issues/templates?{query}"))
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

#[tokio::test]
async fn the_route_lists_markdown_templates_only_and_reads_one_file_each() {
    let dir = TempDir::new();
    stand_in_gh(
        &dir,
        Some(listing(&[
            ("bug_report.md", "file"),
            ("feature.yml", "file"),
            ("config.yml", "file"),
            ("plain.md", "file"),
            ("old", "dir"),
        ])),
        &[
            (
                "bug_report.md",
                contents(
                    "bug_report.md",
                    "---\nname: Bug report\nabout: Something is broken\nlabels: 'bug, ui'\n---\n\n**What happened?**\n",
                ),
            ),
            (
                "plain.md",
                contents("plain.md", "Describe the change.\n"),
            ),
        ],
    );
    let service = connected(&dir).await;
    let (status, body) = read(&service, "tracker=github&scope=acme%2Fapp").await;
    assert_eq!(status, 200, "{body}");
    let list = body.as_array().expect("a list");
    assert_eq!(list.len(), 2, "forms, config and folders are not templates: {body}");
    assert_eq!(list[0]["id"], "bug_report.md", "{body}");
    assert_eq!(list[0]["name"], "Bug report", "{body}");
    assert_eq!(list[0]["description"], "Something is broken", "{body}");
    assert_eq!(list[0]["labels"], json!(["bug", "ui"]), "{body}");
    assert_eq!(list[0]["body"], "\n**What happened?**\n", "{body}");
    assert_eq!(list[1]["id"], "plain.md", "{body}");
    assert_eq!(
        list[1]["name"], "plain.md",
        "no front matter: the file name is the name"
    );
    assert_eq!(list[1]["body"], "Describe the change.\n", "{body}");
    assert_eq!(
        calls(&dir),
        vec![
            format!("api {FOLDER}"),
            format!("api {FOLDER}/bug_report.md"),
            format!("api {FOLDER}/plain.md"),
        ],
        "one listing and one read per markdown file, nothing else"
    );
    service.stop().await;
}

#[tokio::test]
async fn a_repository_with_no_template_folder_answers_an_empty_list_not_an_error() {
    let dir = TempDir::new();
    stand_in_gh(&dir, None, &[]);
    let service = connected(&dir).await;
    let (status, body) = read(&service, "tracker=github&scope=acme%2Fapp").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, json!([]));
    assert_eq!(calls(&dir), vec![format!("api {FOLDER}")], "one listing");
    service.stop().await;
}

#[tokio::test]
async fn a_body_over_sixteen_kib_is_cut_in_the_answer() {
    let dir = TempDir::new();
    let big = "a".repeat(20 * 1024);
    stand_in_gh(
        &dir,
        Some(listing(&[("big.md", "file")])),
        &[("big.md", contents("big.md", &big))],
    );
    let service = connected(&dir).await;
    let (status, body) = read(&service, "tracker=github&scope=acme%2Fapp").await;
    assert_eq!(status, 200, "{body}");
    let text = body[0]["body"].as_str().unwrap();
    assert_eq!(text.len(), 16 * 1024, "cut to 16 KiB");
    service.stop().await;
}

#[tokio::test]
async fn the_gates_refuse_before_any_gh_call() {
    let dir = TempDir::new();
    stand_in_gh(&dir, Some(listing(&[])), &[]);
    let service = connected(&dir).await;
    // A scope outside the connection.
    let (status, body) = read(&service, "tracker=github&scope=other%2Frepo").await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["code"], "invalid_input", "{body}");
    // A tracker that is not connected.
    let (status, body) = read(&service, "tracker=gitlab&scope=grp%2Fproj").await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["code"], "tracker_not_connected", "{body}");
    // A query missing its scope, and an unknown tracker.
    let (status, _) = read(&service, "tracker=github").await;
    assert_eq!(status, 400);
    let (status, _) = read(&service, "tracker=jira&scope=acme%2Fapp").await;
    assert_eq!(status, 400);
    assert_eq!(calls(&dir), Vec::<String>::new(), "gh was never run");
    service.stop().await;

    let off = TempDir::new();
    stand_in_gh(&off, Some(listing(&[])), &[]);
    let service = Service::start(&off.path().join("data"), options(&off, false));
    let (status, body) = read(&service, "tracker=github&scope=acme%2Fapp").await;
    assert_eq!(status, 404, "{body}");
    service.stop().await;
}
