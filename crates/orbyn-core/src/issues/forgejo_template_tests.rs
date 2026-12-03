//! Forgejo keeps its issue templates in repository files (`.forgejo` or `.gitea` `ISSUE_TEMPLATE`), which its REST
//! API answers from the contents endpoint: one listing of the folder and one body per markdown file. A `.yml` form
//! needs a YAML reader this side does not carry, so it is skipped; a repository without the folder answers none.

use super::*;
use base64::Engine as _;

/// The contents listing path of one folder of the fake repository.
fn folder(name: &str) -> String {
    format!("/api/v1/repos/grp/proj/contents/{name}")
}

/// One entry of a folder's contents listing, as Forgejo answers it: a folder carries no content or encoding.
fn entry(path: &str, kind: &str) -> Value {
    json!({
        "name": path.rsplit('/').next().unwrap_or(path),
        "path": path,
        "sha": "0123456",
        "type": kind,
        "size": 10,
        "encoding": null,
        "content": null,
        "target": null,
        "url": null,
        "html_url": null,
        "git_url": null,
        "download_url": null,
        "submodule_git_url": null,
        "_links": null,
    })
}

/// One file's contents answer, as Forgejo sends it: the body base64-encoded under `encoding: base64`.
fn file(path: &str, body: &str) -> Value {
    let mut value = entry(path, "file");
    value["encoding"] = json!("base64");
    value["content"] = json!(base64::engine::general_purpose::STANDARD.encode(body));
    value
}

/// A file answer whose body Forgejo did not send as base64 (a large file, `encoding` absent).
fn raw_file(path: &str) -> Value {
    let mut value = entry(path, "file");
    value["encoding"] = json!("none");
    value
}

/// The paths one test's read requested, in order.
fn paths(server: &Server) -> Vec<String> {
    server
        .seen()
        .iter()
        .map(|req| req.path().to_owned())
        .collect()
}

#[tokio::test]
async fn a_markdown_template_carries_its_front_matter_and_its_body() {
    let template = "---\nname: 'Bug report'\nabout: 'Something is wrong'\nlabels: 'bug, ui'\n---\n\nWhat happened?\n";
    let server = Server::start(move |req| match req.path() {
        p if p == folder(".forgejo/ISSUE_TEMPLATE") => Reply::json(&json!([
            entry(".forgejo/ISSUE_TEMPLATE/bug_report.md", "file"),
            entry(".forgejo/ISSUE_TEMPLATE/feature.md", "file"),
            entry(".forgejo/ISSUE_TEMPLATE/bug_form.yml", "file"),
            entry(".forgejo/ISSUE_TEMPLATE/form.yaml", "file"),
            entry(".forgejo/ISSUE_TEMPLATE/config.yml", "file"),
            entry(".forgejo/ISSUE_TEMPLATE/nested", "dir"),
            entry(".forgejo/ISSUE_TEMPLATE/large.md", "file"),
        ])),
        p if p == folder(".forgejo/ISSUE_TEMPLATE/bug_report.md") => {
            Reply::json(&file(".forgejo/ISSUE_TEMPLATE/bug_report.md", template))
        }
        p if p == folder(".forgejo/ISSUE_TEMPLATE/feature.md") => Reply::json(&file(
            ".forgejo/ISSUE_TEMPLATE/feature.md",
            "A feature, please.\n",
        )),
        p if p == folder(".forgejo/ISSUE_TEMPLATE/large.md") => {
            Reply::json(&raw_file(".forgejo/ISSUE_TEMPLATE/large.md"))
        }
        _ => Reply::status(404),
    })
    .await;
    let templates = reader(&server).templates("grp/proj").await.unwrap();
    assert_eq!(
        templates
            .iter()
            .map(|template| template.id.as_str())
            .collect::<Vec<_>>(),
        vec!["bug_report.md", "feature.md"],
        "only the markdown files are templates, and the large one is skipped rather than failing the read"
    );
    assert_eq!(templates[0].name, "Bug report", "the front matter names it");
    assert_eq!(
        templates[0].description.as_deref(),
        Some("Something is wrong")
    );
    assert_eq!(templates[0].labels, vec!["bug", "ui"]);
    assert_eq!(
        templates[0].body, "\nWhat happened?\n",
        "the front matter is not part of the body"
    );
    assert_eq!(
        templates[1].name, "feature.md",
        "a file without front matter falls back to its own name"
    );
    assert_eq!(templates[1].description, None);
    assert!(templates[1].labels.is_empty());
    assert_eq!(templates[1].body, "A feature, please.\n");
    assert_eq!(
        paths(&server),
        vec![
            folder(".forgejo/ISSUE_TEMPLATE"),
            folder(".forgejo/ISSUE_TEMPLATE/bug_report.md"),
            folder(".forgejo/ISSUE_TEMPLATE/feature.md"),
            folder(".forgejo/ISSUE_TEMPLATE/large.md"),
        ],
        "one listing and one body per markdown file: a form, the config, a folder and a file are not read"
    );
    assert!(
        server
            .seen()
            .iter()
            .all(|req| req.header("authorization") == Some("token fj-SECRET-token-123")),
        "every read carries the connection's token"
    );
}

#[tokio::test]
async fn a_folder_of_forms_only_answers_none_with_one_listing() {
    let server = Server::start(|req| match req.path() {
        p if p == folder(".forgejo/ISSUE_TEMPLATE") => Reply::json(&json!([
            entry(".forgejo/ISSUE_TEMPLATE/bug_form.yml", "file"),
            entry(".forgejo/ISSUE_TEMPLATE/form.yaml", "file"),
            entry(".forgejo/ISSUE_TEMPLATE/config.yml", "file"),
        ])),
        _ => Reply::status(404),
    })
    .await;
    assert!(
        reader(&server)
            .templates("grp/proj")
            .await
            .unwrap()
            .is_empty(),
        "a `.yml` issue form is skipped: it needs a YAML reader this side does not carry"
    );
    assert_eq!(
        paths(&server),
        vec![folder(".forgejo/ISSUE_TEMPLATE")],
        "no body is read for a form"
    );
}

#[tokio::test]
async fn a_repository_without_any_template_folder_answers_none_without_an_error() {
    let server = Server::start(|_| Reply::status(404)).await;
    assert!(
        reader(&server)
            .templates("grp/proj")
            .await
            .unwrap()
            .is_empty(),
        "a folder the repository does not have is no templates, never an error"
    );
    assert_eq!(
        paths(&server),
        vec![
            folder(".forgejo/ISSUE_TEMPLATE"),
            folder(".forgejo/issue_template"),
            folder(".gitea/ISSUE_TEMPLATE"),
            folder(".gitea/issue_template"),
            folder(".github/ISSUE_TEMPLATE"),
            folder(".github/issue_template"),
            folder("docs/ISSUE_TEMPLATE"),
            folder("docs/issue_template"),
        ],
        "the folders are probed in Forgejo's own order and the probe stops at the first it has"
    );
}

#[tokio::test]
async fn the_gitea_folder_is_read_when_forgejo_has_none() {
    let server = Server::start(|req| match req.path() {
        p if p == folder(".gitea/ISSUE_TEMPLATE") => {
            Reply::json(&json!([entry(".gitea/ISSUE_TEMPLATE/legacy.md", "file"),]))
        }
        p if p == folder(".gitea/ISSUE_TEMPLATE/legacy.md") => Reply::json(&file(
            ".gitea/ISSUE_TEMPLATE/legacy.md",
            "---\nname: Legacy\n---\nOld body\n",
        )),
        _ => Reply::status(404),
    })
    .await;
    let templates = reader(&server).templates("grp/proj").await.unwrap();
    assert_eq!(templates.len(), 1);
    assert_eq!(templates[0].id, "legacy.md");
    assert_eq!(templates[0].name, "Legacy");
    assert_eq!(templates[0].body, "Old body\n");
    assert_eq!(
        paths(&server),
        vec![
            folder(".forgejo/ISSUE_TEMPLATE"),
            folder(".forgejo/issue_template"),
            folder(".gitea/ISSUE_TEMPLATE"),
            folder(".gitea/ISSUE_TEMPLATE/legacy.md"),
        ],
        "the older `.gitea` folder is read when the `.forgejo` one is absent"
    );
}

#[tokio::test]
async fn the_cap_holds_at_fifty_templates_and_one_body_each() {
    let server = Server::start(|req| {
        let path = req.path();
        if path == folder(".forgejo/ISSUE_TEMPLATE") {
            let entries: Vec<Value> = (0..60)
                .map(|at| {
                    entry(
                        &format!(".forgejo/ISSUE_TEMPLATE/template_{at:02}.md"),
                        "file",
                    )
                })
                .collect();
            return Reply::json(&Value::Array(entries));
        }
        if let Some(name) = path.rsplit_once('/').map(|(_, name)| name)
            && name.starts_with("template_")
        {
            return Reply::json(&file(name, "Body\n"));
        }
        Reply::status(404)
    })
    .await;
    let templates = reader(&server).templates("grp/proj").await.unwrap();
    assert_eq!(templates.len(), 50, "at most 50 templates are kept");
    assert_eq!(templates[49].id, "template_49.md");
    let seen = server.seen();
    assert_eq!(
        seen.len(),
        51,
        "one listing and one body for each of the 50 kept, never a body per file in the folder"
    );
    assert!(
        !seen
            .iter()
            .any(|req| req.path().ends_with("template_50.md")),
        "a template past the cap is not read at all"
    );
}

#[tokio::test]
async fn a_file_where_the_folder_should_be_holds_no_templates() {
    // Anything but a listing at the folder's path is no folder: a file named `ISSUE_TEMPLATE` is not a template.
    let server = Server::start(|req| match req.path() {
        p if p == folder(".forgejo/ISSUE_TEMPLATE") => {
            Reply::json(&entry(".forgejo/ISSUE_TEMPLATE", "file"))
        }
        _ => Reply::status(404),
    })
    .await;
    assert!(
        reader(&server)
            .templates("grp/proj")
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        paths(&server),
        vec![
            folder(".forgejo/ISSUE_TEMPLATE"),
            folder(".forgejo/issue_template"),
            folder(".gitea/ISSUE_TEMPLATE"),
            folder(".gitea/issue_template"),
            folder(".github/ISSUE_TEMPLATE"),
            folder(".github/issue_template"),
            folder("docs/ISSUE_TEMPLATE"),
            folder("docs/issue_template"),
        ],
        "a file at that path is not a folder, so the probe carries on"
    );
}

#[tokio::test]
async fn one_template_is_read_by_id_without_listing_its_folder() {
    // A templated create names one id, so it reads that one file: no listing, and no body for its siblings.
    let server = Server::start(|req| match req.path() {
        p if p == folder(".forgejo/ISSUE_TEMPLATE/bug_report.md") => Reply::json(&file(
            ".forgejo/ISSUE_TEMPLATE/bug_report.md",
            "---\nname: Bug report\nabout: Something is wrong\nlabels: bug\n---\n\nWhat happened?\n",
        )),
        _ => Reply::status(404),
    })
    .await;
    let template = reader(&server)
        .template("grp/proj", "bug_report.md")
        .await
        .unwrap()
        .expect("the folder holds that file");
    assert_eq!(template.id, "bug_report.md");
    assert_eq!(template.name, "Bug report");
    assert_eq!(template.description.as_deref(), Some("Something is wrong"));
    assert_eq!(template.labels, vec!["bug"]);
    assert_eq!(template.body, "\nWhat happened?\n");
    assert_eq!(
        paths(&server),
        vec![folder(".forgejo/ISSUE_TEMPLATE/bug_report.md")],
        "one read of the named file, not a listing and a body per template"
    );
}

#[tokio::test]
async fn a_form_id_is_no_template_before_a_request() {
    let server = Server::start(|_| Reply::json(&json!({}))).await;
    for id in [
        "bug_form.yml",
        "form.yaml",
        "config.yml",
        "",
        ".forgejo/ISSUE_TEMPLATE/x.md",
    ] {
        assert!(
            reader(&server)
                .template("grp/proj", id)
                .await
                .unwrap()
                .is_none(),
            "{id:?} is not a markdown template"
        );
    }
    assert!(
        server.seen().is_empty(),
        "no request is sent for an id that can never name a template"
    );
}

#[tokio::test]
async fn the_folder_the_list_resolves_is_the_folder_an_id_is_read_from() {
    // docs/issues.md, "As built (#1548)": both reads resolve the folder the same way, so the folder the list
    // reads is the folder an id is read from. With `current.md` in the `.forgejo` folder and `legacy.md` in the
    // older `.gitea` one, the list offers only `current.md`: a create naming `legacy.md` is no template, because a
    // file in a folder the list never offers is never an id. The id the list does offer is read from the same
    // file, at the same path.
    let current = "---\nname: Current\nabout: 'Still here'\nlabels: 'bug, ui'\n---\n\nNow\n";
    let server = Server::start(move |req| match req.path() {
        p if p == folder(".forgejo/ISSUE_TEMPLATE") => Reply::json(&json!([entry(
            ".forgejo/ISSUE_TEMPLATE/current.md",
            "file"
        ),])),
        p if p == folder(".forgejo/ISSUE_TEMPLATE/current.md") => {
            Reply::json(&file(".forgejo/ISSUE_TEMPLATE/current.md", current))
        }
        p if p == folder(".gitea/ISSUE_TEMPLATE") => {
            Reply::json(&json!([entry(".gitea/ISSUE_TEMPLATE/legacy.md", "file"),]))
        }
        p if p == folder(".gitea/ISSUE_TEMPLATE/legacy.md") => Reply::json(&file(
            ".gitea/ISSUE_TEMPLATE/legacy.md",
            "---\nname: Legacy\n---\nOld body\n",
        )),
        _ => Reply::status(404),
    })
    .await;
    let listed = reader(&server).templates("grp/proj").await.unwrap();
    assert_eq!(
        listed
            .iter()
            .map(|template| template.id.as_str())
            .collect::<Vec<_>>(),
        vec!["current.md"],
        "the list reads the first folder that answers and offers only its markdown files"
    );
    assert_eq!(
        paths(&server),
        vec![
            folder(".forgejo/ISSUE_TEMPLATE"),
            folder(".forgejo/ISSUE_TEMPLATE/current.md"),
        ],
        "the list reads one folder and one body per markdown file in it"
    );

    let before = paths(&server).len();
    let read = reader(&server)
        .template("grp/proj", "current.md")
        .await
        .unwrap()
        .expect("the list offered that id");
    assert_eq!(
        paths(&server)[before..].to_vec(),
        vec![folder(".forgejo/ISSUE_TEMPLATE/current.md")],
        "the id the list offers is one read of the same file, at the path the list read"
    );
    assert_eq!(read.id, listed[0].id);
    assert_eq!(read.name, listed[0].name, "the same file names the same");
    assert_eq!(read.description, listed[0].description);
    assert_eq!(read.labels, listed[0].labels);
    assert_eq!(
        read.body, listed[0].body,
        "the same file answers the same body"
    );

    let before = paths(&server).len();
    assert!(
        reader(&server)
            .template("grp/proj", "legacy.md")
            .await
            .unwrap()
            .is_none(),
        "an id the list does not offer is no template, even though the older folder holds a file of that name"
    );
    assert_eq!(
        paths(&server)[before..].to_vec(),
        vec![
            folder(".forgejo/ISSUE_TEMPLATE/legacy.md"),
            folder(".forgejo/ISSUE_TEMPLATE"),
        ],
        "the read stops at the folder the list resolved, without looking in the folder it never offers"
    );
}

#[tokio::test]
async fn a_file_where_the_folder_should_be_is_no_folder_for_an_id_read_either() {
    // The list walks past a file named `ISSUE_TEMPLATE` to the folder that does answer, and both reads resolve
    // the folder by the same test: a file at a folder's path holds no templates, so the id is read from the older
    // folder the list resolved.
    let server = Server::start(|req| match req.path() {
        p if p == folder(".forgejo/ISSUE_TEMPLATE") => {
            Reply::json(&entry(".forgejo/ISSUE_TEMPLATE", "file"))
        }
        p if p == folder(".gitea/ISSUE_TEMPLATE") => {
            Reply::json(&json!([entry(".gitea/ISSUE_TEMPLATE/legacy.md", "file"),]))
        }
        p if p == folder(".gitea/ISSUE_TEMPLATE/legacy.md") => Reply::json(&file(
            ".gitea/ISSUE_TEMPLATE/legacy.md",
            "---\nname: Legacy\n---\nOld body\n",
        )),
        _ => Reply::status(404),
    })
    .await;
    let template = reader(&server)
        .template("grp/proj", "legacy.md")
        .await
        .unwrap()
        .expect("the older folder holds that file and is the folder the list reads");
    assert_eq!(template.name, "Legacy");
    assert_eq!(
        paths(&server),
        vec![
            folder(".forgejo/ISSUE_TEMPLATE/legacy.md"),
            folder(".forgejo/ISSUE_TEMPLATE"),
            folder(".forgejo/issue_template/legacy.md"),
            folder(".forgejo/issue_template"),
            folder(".gitea/ISSUE_TEMPLATE/legacy.md"),
        ],
        "a file at the first folder's path is no folder either, so the read goes on to the folder that answers"
    );
}

#[tokio::test]
async fn an_id_no_template_folder_holds_is_no_template() {
    let server = Server::start(|_| Reply::status(404)).await;
    assert!(
        reader(&server)
            .template("grp/proj", "missing.md")
            .await
            .unwrap()
            .is_none(),
        "a file no template folder holds is no template, never an error"
    );
    assert_eq!(
        paths(&server),
        vec![
            folder(".forgejo/ISSUE_TEMPLATE/missing.md"),
            folder(".forgejo/ISSUE_TEMPLATE"),
            folder(".forgejo/issue_template/missing.md"),
            folder(".forgejo/issue_template"),
            folder(".gitea/ISSUE_TEMPLATE/missing.md"),
            folder(".gitea/ISSUE_TEMPLATE"),
            folder(".gitea/issue_template/missing.md"),
            folder(".gitea/issue_template"),
            folder(".github/ISSUE_TEMPLATE/missing.md"),
            folder(".github/ISSUE_TEMPLATE"),
            folder(".github/issue_template/missing.md"),
            folder(".github/issue_template"),
            folder("docs/ISSUE_TEMPLATE/missing.md"),
            folder("docs/ISSUE_TEMPLATE"),
            folder("docs/issue_template/missing.md"),
            folder("docs/issue_template"),
        ],
        "the named file is looked for in Forgejo's own folder order, and each folder's listing settles that \
         the folder is not there before the next one is asked"
    );
}

#[tokio::test]
async fn a_refused_read_answers_the_usual_refusal_not_an_empty_list() {
    // Only a folder the repository does not have is "no templates": any other refusal is the read's own, and the
    // tracker's raw text never travels in it.
    let server = Server::start(|_| Reply::status(403)).await;
    match reader(&server).templates("grp/proj").await {
        Err(CoreError::TrackerForbidden(message)) => assert!(
            !message.contains("raw-tracker-text") && !message.contains("secret-detail"),
            "{message}"
        ),
        other => panic!("a 403 is forbidden, not an empty list: {other:?}"),
    }
    assert_eq!(
        paths(&server),
        vec![folder(".forgejo/ISSUE_TEMPLATE")],
        "a refusal fails the read at the first folder, before anything else is sent"
    );
}

#[tokio::test]
async fn invalid_listing_names_are_skipped_before_the_template_limit() {
    let server = Server::start(|req| {
        if req.path() == folder(".forgejo/ISSUE_TEMPLATE") {
            let mut entries = Vec::new();
            for name in ["nested/bug.md", "./bug.md", "../bug.md"] {
                let mut item = entry(name, "file");
                item["name"] = json!(name);
                entries.push(item);
            }
            for at in 0..50 {
                let mut item = entry("nested/ignored.md", "file");
                item["name"] = json!(format!("nested/{at}.md"));
                entries.push(item);
            }
            entries.push(entry(".forgejo/ISSUE_TEMPLATE/bug.md", "file"));
            return Reply::json(&Value::Array(entries));
        }
        Reply::json(&file(req.path(), "Body"))
    })
    .await;
    let templates = reader(&server).templates("grp/proj").await.unwrap();
    assert_eq!(
        templates
            .iter()
            .map(|template| template.id.as_str())
            .collect::<Vec<_>>(),
        vec!["bug.md"]
    );
    assert_eq!(
        paths(&server),
        vec![
            folder(".forgejo/ISSUE_TEMPLATE"),
            folder(".forgejo/ISSUE_TEMPLATE/bug.md"),
        ],
        "invalid names are never requested and do not consume the template limit"
    );
    let before = paths(&server).len();
    for id in ["nested/bug.md", "./bug.md", "../bug.md"] {
        assert!(
            reader(&server)
                .template("grp/proj", id)
                .await
                .unwrap()
                .is_none()
        );
    }
    assert_eq!(paths(&server).len(), before);
}

#[tokio::test]
async fn documented_fallback_folders_list_and_read_the_same_file() {
    for selected in [
        ".github/ISSUE_TEMPLATE",
        ".github/issue_template",
        "docs/ISSUE_TEMPLATE",
        "docs/issue_template",
    ] {
        let directory = selected.to_owned();
        let server = Server::start(move |req| {
            if req.path() == folder(&directory) {
                let mut item = entry("misleading/bug.md", "file");
                item["path"] = json!("unrelated/other.md");
                return Reply::json(&json!([item]));
            }
            if req.path() == folder(&format!("{directory}/bug.md")) {
                return Reply::json(&file("unrelated/other.md", "Fallback body"));
            }
            Reply::status(404)
        })
        .await;
        let listed = reader(&server).templates("grp/proj").await.unwrap();
        assert_eq!(listed.len(), 1, "{selected}");
        let read = reader(&server)
            .template("grp/proj", "bug.md")
            .await
            .unwrap()
            .expect("listed template can be read by id");
        assert_eq!(listed[0].id, read.id);
        assert_eq!(listed[0].body, read.body);
        assert_eq!(read.body, "Fallback body");
        assert!(paths(&server).contains(&folder(&format!("{selected}/bug.md"))));
        assert!(!paths(&server).iter().any(|path| path.contains("unrelated")));
    }
}

#[tokio::test]
async fn existing_empty_form_or_config_folder_blocks_later_fallbacks() {
    for entries in [
        json!([]),
        json!([entry(".gitea/issue_template/form.yml", "file")]),
        json!([entry(".gitea/issue_template/config.yml", "file")]),
    ] {
        let server = Server::start(move |req| {
            if req.path() == folder(".gitea/issue_template") {
                return Reply::json(&entries);
            }
            if req.path() == folder(".github/ISSUE_TEMPLATE") {
                return Reply::json(&json!([entry(".github/ISSUE_TEMPLATE/bug.md", "file")]));
            }
            if req.path() == folder(".github/ISSUE_TEMPLATE/bug.md") {
                return Reply::json(&file(".github/ISSUE_TEMPLATE/bug.md", "Later body"));
            }
            Reply::status(404)
        })
        .await;
        assert!(
            reader(&server)
                .templates("grp/proj")
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            reader(&server)
                .template("grp/proj", "bug.md")
                .await
                .unwrap()
                .is_none()
        );
        assert!(!paths(&server).iter().any(|path| path.contains(".github")));
    }
}
