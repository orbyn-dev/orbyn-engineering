use orbyn_contracts::{AgUiEvent, Attachment, AttachmentSource, ModelSelection};

use super::attachments::check_limits;
use super::commands::command_files;
use super::mentions::rank_files;
use super::{
    MAX_ATTACHMENTS, MAX_FILE_BYTES, MAX_IMAGE_BYTES, MAX_PROMPT_CHARS, check_prompt, safe_name,
};
use crate::app::Core;
use crate::error::CoreError;
use crate::testing::TempDir;

mod commands;

fn stored(mime: &str, size: u64) -> Attachment {
    Attachment {
        id: "a".into(),
        thread_id: "t".into(),
        name: "n".into(),
        mime: mime.into(),
        size,
        created_at: String::new(),
        source: None,
    }
}

#[test]
fn file_matches_rank_names_above_paths() {
    let paths = [
        "src/app/main.rs",
        "main.rs",
        "docs/main-notes.md",
        "maintainers/a",
    ];
    let ranked = rank_files(paths.iter().map(|path| (*path).to_owned()), "main.rs");
    assert_eq!(ranked, ["main.rs", "src/app/main.rs"]);
    let ranked = rank_files(paths.iter().map(|path| (*path).to_owned()), "main");
    assert_eq!(ranked[0], "main.rs");
    assert_eq!(ranked.last().unwrap(), "maintainers/a");
}

#[test]
fn command_files_keep_their_front_matter_description() {
    let tmp = crate::testing::TempDir::new();
    let dir = tmp.path();
    std::fs::write(
        dir.join("ship.md"),
        "---\ndescription: \"Ship it\"\n---\nbody",
    )
    .unwrap();
    std::fs::write(dir.join("plain.md"), "no front matter").unwrap();
    std::fs::write(dir.join("notes.txt"), "not a command").unwrap();
    assert_eq!(
        command_files(dir),
        [
            ("plain".to_owned(), String::new()),
            ("ship".to_owned(), "Ship it".to_owned())
        ]
    );
}

#[test]
fn prompt_limit_counts_characters_not_bytes() {
    assert!(check_prompt(&"é".repeat(MAX_PROMPT_CHARS)).is_ok());
    assert!(check_prompt(&"x".repeat(MAX_PROMPT_CHARS + 1)).is_err());
    assert!(check_prompt("   ").is_err());
}

#[test]
fn limits_follow_kind_and_totals() {
    assert!(check_limits(&[], "image/png", MAX_IMAGE_BYTES).is_ok());
    assert!(check_limits(&[], "image/png", MAX_IMAGE_BYTES + 1).is_err());
    assert!(check_limits(&[], "text/plain", MAX_FILE_BYTES).is_ok());
    assert!(check_limits(&[], "text/plain", MAX_FILE_BYTES + 1).is_err());
    let images = vec![stored("image/png", MAX_IMAGE_BYTES); 8];
    assert!(check_limits(&images, "image/png", 1).is_err());
    assert!(check_limits(&images, "text/plain", 1).is_ok());
    let full = vec![stored("text/plain", 1); MAX_ATTACHMENTS];
    assert!(check_limits(&full, "text/plain", 1).is_err());
}

#[test]
fn names_cannot_steer_the_path() {
    assert_eq!(safe_name("../../etc/passwd"), "passwd");
    assert_eq!(safe_name(r"C:\x\report.pdf"), "report.pdf");
    assert_eq!(safe_name(".."), "attachment");
    assert_eq!(safe_name(""), "attachment");
    assert_eq!(safe_name(".hidden"), "hidden");
}

struct SourceFixture {
    core: Core,
    thread: String,
    _dir: TempDir,
}

fn source_fixture() -> SourceFixture {
    let dir = TempDir::new();
    let mut config =
        crate::app::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    let core = Core::open(config).unwrap();
    let project = core
        .store
        .add_project(crate::store::NewProject {
            path: "/repo",
            name: "repo",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "t").unwrap();
    let thread = core
        .store
        .create_thread(crate::store::NewThread {
            project_id: project.id,
            title: "t".into(),
            engine: "script".into(),
            model: None,
            cwd: "/repo".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    SourceFixture {
        _dir: dir,
        core,
        thread: thread.id,
    }
}

impl SourceFixture {
    fn image(&self) -> Attachment {
        self.core
            .add_attachment(&self.thread, "shot.png", "image/png", b"png")
            .unwrap()
    }
}

fn snap_shot(app_name: &str, title: &str, text: Option<&str>) -> AttachmentSource {
    AttachmentSource::SnapShot {
        captured_at: "2026-11-22T10:00:00Z".into(),
        app_name: app_name.into(),
        window_title: title.into(),
        app_id: Some("com.example.app".into()),
        accessible_text: text.map(str::to_owned),
    }
}

#[test]
fn a_source_is_saved_and_replaces_the_one_before_it() {
    let f = source_fixture();
    let image = f.image();
    let first = snap_shot("Notes", "Weekly plan", Some("buy milk"));
    let saved = f
        .core
        .set_attachment_source(&image.id, first.clone())
        .unwrap();
    assert_eq!(saved.source, Some(first));

    let replacement = snap_shot("Browser", "Docs", None);
    let saved = f
        .core
        .set_attachment_source(&image.id, replacement.clone())
        .unwrap();
    assert_eq!(saved.source, Some(replacement));
}

#[test]
fn an_unknown_attachment_is_not_found() {
    let f = source_fixture();
    assert!(matches!(
        f.core
            .set_attachment_source("missing", snap_shot("Notes", "Plan", None)),
        Err(CoreError::NotFound(what)) if what == "attachment"
    ));
}

#[test]
fn only_an_image_takes_a_source() {
    let f = source_fixture();
    let file = f
        .core
        .add_attachment(&f.thread, "notes.txt", "text/plain", b"hi")
        .unwrap();
    assert!(matches!(
        f.core
            .set_attachment_source(&file.id, snap_shot("Notes", "Plan", None)),
        Err(CoreError::Refused {
            status: 422,
            code: "unsupported_type",
            ..
        })
    ));
}

#[test]
fn an_attachment_a_queued_message_names_is_already_sent() {
    let f = source_fixture();
    let image = f.image();
    f.core
        .store
        .enqueue(
            &f.thread,
            "later",
            std::slice::from_ref(&image.id),
            &ModelSelection::default(),
        )
        .unwrap();
    assert!(matches!(
        f.core
            .set_attachment_source(&image.id, snap_shot("Notes", "Plan", None)),
        Err(CoreError::NotFound(what)) if what == "attachment"
    ));
}

#[test]
fn an_attachment_a_sent_run_names_is_already_sent() {
    let f = source_fixture();
    let image = f.image();
    f.core
        .store
        .append_thread_event(
            &f.thread,
            &AgUiEvent::Custom {
                name: "user.attachments".into(),
                value: serde_json::json!({ "attachments": [{ "id": image.id.clone() }] }),
            },
        )
        .unwrap();
    assert!(matches!(
        f.core
            .set_attachment_source(&image.id, snap_shot("Notes", "Plan", None)),
        Err(CoreError::NotFound(what)) if what == "attachment"
    ));
}

#[test]
fn the_source_limits_count_characters() {
    let f = source_fixture();
    let image = f.image();
    assert!(
        f.core
            .set_attachment_source(
                &image.id,
                AttachmentSource::SnapShot {
                    captured_at: "x".repeat(64),
                    app_name: "é".repeat(255),
                    window_title: "t".repeat(1000),
                    app_id: Some("a".repeat(255)),
                    accessible_text: Some("x".repeat(32_000)),
                },
            )
            .is_ok()
    );
    for (source, field, limit) in [
        (
            AttachmentSource::SnapShot {
                captured_at: "2026-11-22T10:00:00Z".into(),
                app_name: "a".repeat(256),
                window_title: String::new(),
                app_id: None,
                accessible_text: None,
            },
            "app_name",
            255,
        ),
        (
            AttachmentSource::SnapShot {
                captured_at: "2026-11-22T10:00:00Z".into(),
                app_name: "Notes".into(),
                window_title: "a".repeat(1001),
                app_id: None,
                accessible_text: None,
            },
            "window_title",
            1000,
        ),
        (
            AttachmentSource::SnapShot {
                captured_at: "2026-11-22T10:00:00Z".into(),
                app_name: "Notes".into(),
                window_title: String::new(),
                app_id: Some("a".repeat(256)),
                accessible_text: None,
            },
            "app_id",
            255,
        ),
        (
            AttachmentSource::SnapShot {
                captured_at: "2026-11-22T10:00:00Z".into(),
                app_name: "Notes".into(),
                window_title: String::new(),
                app_id: None,
                accessible_text: Some("a".repeat(32_001)),
            },
            "accessible_text",
            32_000,
        ),
        (
            AttachmentSource::SnapShot {
                captured_at: "a".repeat(65),
                app_name: "Notes".into(),
                window_title: String::new(),
                app_id: None,
                accessible_text: None,
            },
            "captured_at",
            64,
        ),
    ] {
        assert!(matches!(
            f.core.set_attachment_source(&image.id, source),
            Err(CoreError::SourceTooLarge {
                field: found,
                limit: max,
            }) if found == field && max == limit
        ));
    }
}

#[test]
fn an_empty_app_name_or_capture_time_is_invalid() {
    let f = source_fixture();
    let image = f.image();
    for source in [
        snap_shot("", "Plan", None),
        AttachmentSource::SnapShot {
            captured_at: String::new(),
            app_name: "Notes".into(),
            window_title: "Plan".into(),
            app_id: None,
            accessible_text: None,
        },
    ] {
        assert!(matches!(
            f.core.set_attachment_source(&image.id, source),
            Err(CoreError::Invalid(_))
        ));
    }
}
