use super::write_create::*;
use super::*;
use base64::Engine as _;
use orbyn_scm::forge::{Forge, with_crew_input_fixture};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

/// One contents answer: a file body, base64 and wrapped the way GitHub wraps it.
fn contents_body(body: &str) -> String {
    let encoded = base64::engine::general_purpose::STANDARD.encode(body.as_bytes());
    encoded
        .as_bytes()
        .chunks(60)
        .map(|chunk| format!("{}\n", str::from_utf8(chunk).unwrap_or_default()))
        .collect()
}

/// A contents answer for one template file.
fn contents_file(path: &str, body: &str) -> Value {
    json!({
        "name": path.rsplit('/').next().unwrap_or(path),
        "path": path,
        "type": "file",
        "encoding": "base64",
        "content": contents_body(body),
    })
}

/// A contents listing of the templates folder: `(name, type)` pairs, the file's path built from its name.
fn contents_listing(entries: &[(&str, &str)]) -> Value {
    Value::Array(
        entries
            .iter()
            .map(|(name, kind)| {
                json!({
                    "name": name,
                    "path": format!(".github/ISSUE_TEMPLATE/{name}"),
                    "type": kind,
                })
            })
            .collect(),
    )
}

const TEMPLATE_DIR_ARGS: [&str; 2] = ["api", "repos/acme/app/contents/.github/ISSUE_TEMPLATE"];

#[tokio::test]
async fn a_markdown_template_carries_its_front_matter_and_its_body() {
    // GitHub has no issue-template endpoint, so the read lists `.github/ISSUE_TEMPLATE` and then reads one markdown
    // file's body (docs/issues.md, "As built"). A `.yml` issue form needs a YAML reader Orbyn does not carry, so it
    // is skipped rather than half-read (#1548).
    let calls = calls();
    let record = calls.clone();
    let fixture = Arc::new(
        move |_forge: Forge, _cwd: &Path, args: &[&str], _input: Option<&str>| -> Result<String> {
            let args = strings(args);
            record.lock().unwrap().push((args.clone(), None));
            if args == strings(&TEMPLATE_DIR_ARGS) {
                return Ok(contents_listing(&[
                    ("bug_report.md", "file"),
                    ("feature.yml", "file"),
                    ("config.yml", "file"),
                    ("legacy.md", "file"),
                    ("old", "dir"),
                ])
                .to_string());
            }
            match args.get(1).map(String::as_str) {
                Some("repos/acme/app/contents/.github/ISSUE_TEMPLATE/bug_report.md") => Ok(
                    contents_file(
                        ".github/ISSUE_TEMPLATE/bug_report.md",
                        "---\nname: Bug report\nabout: Something is broken\ntitle: ''\nlabels: 'bug, ui'\nassignees: ''\n---\n\n**What happened?**\n",
                    )
                    .to_string(),
                ),
                // A body GitHub did not send as base64 (a file over 1 MB) is skipped, not guessed at.
                other => {
                    assert_eq!(
                        other,
                        Some("repos/acme/app/contents/.github/ISSUE_TEMPLATE/legacy.md"),
                        "only a markdown file is read, in the list's order, and a form is never read"
                    );
                    Ok(json!({ "name": "legacy.md", "type": "file", "encoding": "none" }).to_string())
                }
            }
        },
    );
    let templates =
        with_crew_input_fixture(fixture, async { github().templates("acme/app").await })
            .await
            .unwrap();
    assert_eq!(
        templates.len(),
        1,
        "a form, the config, a folder and a body GitHub did not send are not templates"
    );
    let one = &templates[0];
    assert_eq!(
        one.id, "bug_report.md",
        "the id is the file name, which is what a create names"
    );
    assert_eq!(
        one.name, "Bug report",
        "the front matter's name is the name"
    );
    assert_eq!(one.description.as_deref(), Some("Something is broken"));
    assert_eq!(one.labels, vec!["bug".to_owned(), "ui".to_owned()]);
    assert_eq!(
        one.body, "\n**What happened?**\n",
        "the front matter is not part of the body and the wrapping of the base64 is not either"
    );
    assert_eq!(
        seen(&calls).len(),
        3,
        "one listing and one body per markdown file"
    );
}

#[tokio::test]
async fn a_template_whose_name_is_a_block_header_uses_its_file_name() {
    // docs/issues.md, "As built (#1548)": a `|`/`>` header opens a block of following lines that this reader does not
    // read, so it is not a value, whether it stands alone or carries an inline comment. Such a `name` falls back to
    // the file's own name, and an `about` block gives no description, instead of naming the template `|` and
    // describing it as `>-`.
    let fixture = Arc::new(
        |_forge: Forge, _cwd: &Path, args: &[&str], _input: Option<&str>| -> Result<String> {
            let args = strings(args);
            if args == strings(&TEMPLATE_DIR_ARGS) {
                return Ok(contents_listing(&[("block.md", "file")]).to_string());
            }
            assert_eq!(
                args.get(1).map(String::as_str),
                Some("repos/acme/app/contents/.github/ISSUE_TEMPLATE/block.md"),
                "the one markdown file is read"
            );
            Ok(contents_file(
                ".github/ISSUE_TEMPLATE/block.md",
                "---\nname: |\n  The whole name\nabout: >- # folded\n  A folded description\n---\nBody\n",
            )
            .to_string())
        },
    );
    let templates =
        with_crew_input_fixture(fixture, async { github().templates("acme/app").await })
            .await
            .unwrap();
    assert_eq!(templates.len(), 1, "the one markdown template is read");
    let one = &templates[0];
    assert_eq!(one.id, "block.md", "the id is still the file name");
    assert_eq!(
        one.name, "block.md",
        "a rejected `name` falls back to the file's own name, never the `|` header"
    );
    assert_eq!(
        one.description, None,
        "an `about: >-` header is not a description"
    );
    assert_eq!(one.body, "Body\n", "the block is not the body");
}

#[tokio::test]
async fn a_markdown_template_below_fifty_forms_and_the_config_is_still_read() {
    // The 50 places are for templates, not for listed entries: a folder that starts with its forms, its config and a
    // folder still answers the markdown templates below them, and one file is read per markdown template (#1548).
    let calls = calls();
    let record = calls.clone();
    let fixture = Arc::new(
        move |_forge: Forge, _cwd: &Path, args: &[&str], _input: Option<&str>| -> Result<String> {
            let args = strings(args);
            record.lock().unwrap().push((args.clone(), None));
            if args == strings(&TEMPLATE_DIR_ARGS) {
                let mut entries: Vec<(String, String)> = (0..50)
                    .map(|n| (format!("form_{n}.yml"), "file".to_owned()))
                    .collect();
                entries.push(("config.yml".to_owned(), "file".to_owned()));
                entries.push(("idle".to_owned(), "dir".to_owned()));
                entries.push(("bug_report.md".to_owned(), "file".to_owned()));
                let listed: Vec<(&str, &str)> = entries
                    .iter()
                    .map(|(name, kind)| (name.as_str(), kind.as_str()))
                    .collect();
                return Ok(contents_listing(&listed).to_string());
            }
            assert_eq!(
                args.get(1).map(String::as_str),
                Some("repos/acme/app/contents/.github/ISSUE_TEMPLATE/bug_report.md"),
                "only the markdown file is read"
            );
            Ok(contents_file(
                ".github/ISSUE_TEMPLATE/bug_report.md",
                "---\nname: Bug report\n---\n\nThe body\n",
            )
            .to_string())
        },
    );
    let templates =
        with_crew_input_fixture(fixture, async { github().templates("acme/app").await })
            .await
            .unwrap();
    assert_eq!(
        templates.len(),
        1,
        "forms, the config and a folder above the markdown template do not hide it"
    );
    assert_eq!(templates[0].id, "bug_report.md");
    assert_eq!(
        seen(&calls).len(),
        2,
        "one listing and one body per template, never one per listed entry"
    );
}

#[tokio::test]
async fn a_template_file_whose_name_is_url_syntax_is_percent_encoded_in_its_read() {
    // `gh api` joins the endpoint into the request URL as given, so a name holding a space, a `%`, a `#` or a `?`
    // would read another path or fail before the request. Each `/`-separated segment is escaped and the id stays the
    // file's own name, which is what a create names.
    let calls = calls();
    let record = calls.clone();
    let fixture = Arc::new(
        move |_forge: Forge, _cwd: &Path, args: &[&str], _input: Option<&str>| -> Result<String> {
            let args = strings(args);
            record.lock().unwrap().push((args.clone(), None));
            if args == strings(&TEMPLATE_DIR_ARGS) {
                return Ok(contents_listing(&[("100% #1 bug?.md", "file")]).to_string());
            }
            assert_eq!(
                args.get(1).map(String::as_str),
                Some("repos/acme/app/contents/.github/ISSUE_TEMPLATE/100%25%20%231%20bug%3F.md"),
                "the one segment's URL syntax is escaped and no `/` is added or dropped"
            );
            Ok(contents_file(
                ".github/ISSUE_TEMPLATE/100% #1 bug?.md",
                "---\nname: Bug\n---\n\nBody\n",
            )
            .to_string())
        },
    );
    let templates =
        with_crew_input_fixture(fixture, async { github().templates("acme/app").await })
            .await
            .unwrap();
    assert_eq!(templates.len(), 1, "the file is still a template");
    assert_eq!(
        templates[0].id, "100% #1 bug?.md",
        "the id is the file's own name"
    );
}

#[tokio::test]
async fn a_template_a_create_names_is_one_read_and_no_listing() {
    // docs/issues.md, "As built (#1548, GitHub repository templates)": a create names one template, so the read is
    // that one file and never the folder's listing and the other templates' bodies (#1548, reads cost). Only a `.md`
    // file name is a template, so an id that is not one is no template before a request is sent.
    let calls = calls();
    let record = calls.clone();
    let fixture = Arc::new(
        move |_forge: Forge, _cwd: &Path, args: &[&str], _input: Option<&str>| -> Result<String> {
            let args = strings(args);
            record.lock().unwrap().push((args.clone(), None));
            assert_ne!(
                args,
                strings(&TEMPLATE_DIR_ARGS),
                "the folder's listing is not read for one template"
            );
            match args.get(1).map(String::as_str) {
                Some("repos/acme/app/contents/.github/ISSUE_TEMPLATE/bug_report.md") => Ok(
                    contents_file(
                        ".github/ISSUE_TEMPLATE/bug_report.md",
                        "---\nname: Bug report\nabout: Something is broken\nlabels: 'bug, ui'\n---\n\n**What happened?**\n",
                    )
                    .to_string(),
                ),
                Some("repos/acme/app/contents/.github/ISSUE_TEMPLATE/gone.md") => {
                    Err(CoreError::Git("gh: Not Found (HTTP 404)".into()))
                }
                other => panic!("one `gh` call reads one template file, not {other:?}"),
            }
        },
    );
    let one = with_crew_input_fixture(fixture.clone(), async {
        github().template("acme/app", "bug_report.md").await
    })
    .await
    .unwrap();
    let one = one.expect("the named file is a template");
    assert_eq!(
        one.id, "bug_report.md",
        "the id is the file name, which is what a create names"
    );
    assert_eq!(one.name, "Bug report", "the front matter is read");
    assert_eq!(one.description.as_deref(), Some("Something is broken"));
    assert_eq!(one.labels, vec!["bug".to_owned(), "ui".to_owned()]);
    assert_eq!(
        one.body, "\n**What happened?**\n",
        "the front matter is not part of the body"
    );
    assert_eq!(
        seen(&calls).len(),
        1,
        "one create reads one file: no listing and no other body"
    );
    assert_eq!(
        seen(&calls)[0].0.get(1).map(String::as_str),
        Some("repos/acme/app/contents/.github/ISSUE_TEMPLATE/bug_report.md"),
        "the one call is that file"
    );

    // An id the folder does not hold is no template, and the read is the same one file.
    calls.lock().unwrap().clear();
    let missing = with_crew_input_fixture(fixture.clone(), async {
        github().template("acme/app", "gone.md").await
    })
    .await
    .unwrap();
    assert!(missing.is_none(), "a body that 404s is no template");
    assert_eq!(seen(&calls).len(), 1, "still one read, and no listing");

    // A form, the config and a path are not a template this reader carries, so nothing is sent for one.
    for id in ["feature.yml", "config.yml", "nested/bug_report.md"] {
        calls.lock().unwrap().clear();
        let none = with_crew_input_fixture(fixture.clone(), async {
            github().template("acme/app", id).await
        })
        .await
        .unwrap();
        assert!(none.is_none(), "{id} is not a markdown template");
        assert!(
            seen(&calls).is_empty(),
            "{id} is refused before a request is sent"
        );
    }
}

#[tokio::test]
async fn a_repository_without_a_templates_folder_answers_none() {
    // A repository that never made templates is the common case: GitHub answers 404 for the path it does not have,
    // and that is "no templates", never an error.
    let fixture = Arc::new(
        |_forge: Forge, _cwd: &Path, _args: &[&str], _input: Option<&str>| -> Result<String> {
            Err(CoreError::Git("gh: Not Found (HTTP 404)".into()))
        },
    );
    let templates =
        with_crew_input_fixture(fixture, async { github().templates("acme/app").await })
            .await
            .unwrap();
    assert!(templates.is_empty());
}

#[tokio::test]
async fn a_template_read_failure_is_named_and_never_a_template() {
    // A refusal other than "no such folder" is the usual GitHub refusal, and the read answers it rather than an
    // empty list: a broken connection must not read as a repository without templates.
    let fixture = Arc::new(
        |_forge: Forge, _cwd: &Path, _args: &[&str], _input: Option<&str>| -> Result<String> {
            Err(CoreError::Git("gh: HTTP 401: Bad credentials".into()))
        },
    );
    let error = with_crew_input_fixture(fixture, async { github().templates("acme/app").await })
        .await
        .unwrap_err();
    assert!(
        matches!(error, CoreError::TrackerNotConnected(_)),
        "{error:?}"
    );
}

#[tokio::test]
async fn candidates_requests_201_labels_and_sets_truncated_when_more_than_200_exist() {
    let seen_limit = Arc::new(std::sync::Mutex::new(None::<String>));
    let capture = seen_limit.clone();
    let fixture = Arc::new(
        move |_forge: Forge, _cwd: &Path, args: &[&str], _input: Option<&str>| -> Result<String> {
            if args.first().copied() == Some("label") {
                if let Some(pos) = args.iter().position(|a| *a == "--limit") {
                    *capture.lock().unwrap() = args.get(pos + 1).map(|s| (*s).to_owned());
                }
                let rows: Vec<Value> = (0..201)
                    .map(|i| json!({ "name": format!("label-{i}"), "color": "ff0000" }))
                    .collect();
                return Ok(Value::Array(rows).to_string());
            }
            Ok("[]".to_owned())
        },
    );
    let result = with_crew_input_fixture(fixture, async { github().candidates("acme/app").await })
        .await
        .unwrap();
    assert_eq!(seen_limit.lock().unwrap().as_deref(), Some("201"));
    assert_eq!(result.labels.len(), 200);
    assert!(result.truncated);
}
