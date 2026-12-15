use super::templates::{entry, file, folder, paths};
use super::*;
use serde_json::json;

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
