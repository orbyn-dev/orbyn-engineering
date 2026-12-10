use super::*;

#[tokio::test]
async fn an_attached_text_file_reaches_the_engine_masked_and_the_original_stays() {
    let secret = a_secret();
    let body = format!("REMOTE={secret}\nMODE=dev\n");
    let (got, stored) = attach_and_run(".env", body.as_bytes(), false).await;
    assert_eq!(got.len(), 1);
    let (path, bytes) = &got[0];
    assert_ne!(
        path, &stored,
        "the engine gets a copy, not the person's file"
    );
    let text = String::from_utf8(bytes.clone()).unwrap();
    assert!(!text.contains(&secret), "{text}");
    assert_eq!(text, "REMOTE=[hidden: GitHub token]\nMODE=dev\n");
}

#[tokio::test]
async fn an_attached_text_file_with_nothing_to_hide_is_passed_by_its_own_path() {
    let (got, stored) = attach_and_run("notes.txt", b"hello\n", false).await;
    assert_eq!(got, vec![(stored, b"hello\n".to_vec())]);
}

#[tokio::test]
async fn a_binary_attachment_is_passed_unchanged() {
    let mut bytes = a_secret().into_bytes();
    bytes.extend_from_slice(&[0, 159, 146, 150]);
    let (got, stored) = attach_and_run("blob.bin", &bytes, false).await;
    assert_eq!(got, vec![(stored, bytes)]);
}

#[tokio::test]
async fn an_attached_file_over_the_cap_is_passed_unchanged() {
    let mut body = format!("TOKEN={}\n", a_secret()).into_bytes();
    body.resize(super::masked_files::CAP + 1, b'x');
    let (got, stored) = attach_and_run("big.txt", &body, false).await;
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].0, stored);
    assert_eq!(got[0].1, body);
}

#[tokio::test]
async fn with_the_agents_switch_off_an_attached_file_is_passed_unchanged() {
    let body = format!("TOKEN={}\n", a_secret());
    let (got, stored) = attach_and_run(".env", body.as_bytes(), true).await;
    assert_eq!(got, vec![(stored, body.into_bytes())]);
}

#[tokio::test]
async fn when_the_redaction_settings_cannot_be_read_nothing_reaches_the_engine() {
    let secret = a_secret();
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let read: Read = Arc::default();
    let both: Script = {
        let (recorder, reader) = (recording(&seen), reading(&read));
        Arc::new(move |spec, events, cancel| {
            reader(spec.clone(), events.clone(), cancel.clone());
            recorder(spec, events, cancel)
        })
    };
    let f = fixture(both).await;
    let body = format!("REMOTE={secret}\n");
    let attachment = f
        .core
        .add_attachment(
            &f.thread,
            ".env",
            "application/octet-stream",
            body.as_bytes(),
        )
        .unwrap();
    // The redaction row holds a value that is not text, so reading it fails while every other
    // setting still reads: admission passes and the failure is the settings read of the turn.
    rusqlite::Connection::open(f.core.config.data_dir.join("orbyn.sqlite3"))
        .unwrap()
        .execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES ('redaction', x'00ff')",
            [],
        )
        .unwrap();
    assert!(f.core.store.redaction_json().is_err());
    for files in [vec![attachment.id.clone()], Vec::new()] {
        let run = f
            .core
            .runs
            .admit_with(&f.thread, &format!("deploy with {secret}"), &files, "t")
            .unwrap();
        assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Failed);
        assert!(f.core.store.run(&run.id).unwrap().error.is_some());
    }
    assert!(seen.lock().unwrap().is_empty(), "the engine was started");
    assert!(read.lock().unwrap().is_empty(), "the engine read a file");
}

#[tokio::test]
async fn an_attached_transcript_reaches_the_engine_as_a_masked_copy_never_the_stored_file() {
    let read: Read = Arc::default();
    let f = fixture(reading(&read)).await;
    let doc = serde_json::json!({
        "format": "orbyn-transcript", "version": 1, "exported_at": "2026-11-22T10:00:00Z",
        "thread": { "title": "Old", "engine": "claude", "model": "opus", "created_at": "2026-11-20T10:00:00Z" },
        "messages": [{ "role": "user", "ts": "2026-11-20T10:00:00Z", "text": "the corp word is zebra-quartz-91" }],
        "omitted_earlier": 0
    });
    let attached = f
        .core
        .attach_transcript(&f.thread, doc.to_string().as_bytes(), false)
        .unwrap();
    let attachment = attached.attachment.unwrap();
    let stored = f.core.store.list_attachments(&f.thread).unwrap()[0]
        .1
        .clone();
    // A pattern the person adds after the attach: the stored text holds the word, the send must still hide it.
    f.core
        .save_redaction_pattern(
            "t",
            None,
            &orbyn_contracts::RedactionPatternInput {
                name: "Corp word".into(),
                pattern: "zebra-quartz-91".into(),
                kind: orbyn_contracts::PatternKind::Text,
                applies_to: orbyn_contracts::PatternScope::Anywhere,
                accept_broad: None,
            },
        )
        .unwrap();
    let run = f
        .core
        .runs
        .admit_with(
            &f.thread,
            "use it",
            std::slice::from_ref(&attachment.id),
            "t",
        )
        .unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    assert!(
        std::fs::read_to_string(&stored)
            .unwrap()
            .contains("zebra-quartz-91")
    );
    let got = read.lock().unwrap().clone();
    assert_eq!(got.len(), 1);
    assert_ne!(
        got[0].0, stored,
        "the engine gets a copy, not the stored file"
    );
    let text = String::from_utf8(got[0].1.clone()).unwrap();
    assert!(!text.contains("zebra-quartz-91"), "{text}");
    assert!(
        text.contains("[hidden: Corp word]") && text.contains("Imported transcript"),
        "{text}"
    );
}

#[tokio::test]
async fn attached_image_and_masked_text_paths_reach_run_spec_attachments() {
    type Recorded = Arc<std::sync::Mutex<Vec<(Vec<std::path::PathBuf>, Vec<Vec<u8>>)>>>;
    let secret = a_secret();
    let seen: Recorded = Arc::default();
    let script: Script = {
        let seen = seen.clone();
        Arc::new(move |spec: RunSpec, events, _| {
            let bytes = spec
                .attachments
                .iter()
                .map(|path| std::fs::read(path).unwrap_or_default())
                .collect();
            seen.lock().unwrap().push((spec.attachments, bytes));
            tokio::spawn(async move {
                let _ = events.send(text("done")).await;
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
            })
        })
    };
    let f = fixture(script).await;
    let png_bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";
    let env_body = format!("REMOTE={secret}\nMODE=dev\n");
    let png = f
        .core
        .add_attachment(&f.thread, "shot.png", "image/png", png_bytes)
        .unwrap();
    let env = f
        .core
        .add_attachment(&f.thread, ".env", "text/plain", env_body.as_bytes())
        .unwrap();
    let stored = f.core.store.list_attachments(&f.thread).unwrap();
    let stored_png = std::path::PathBuf::from(&stored[0].1);
    let stored_env = std::path::PathBuf::from(&stored[1].1);

    let run = f
        .core
        .runs
        .admit_with(&f.thread, "inspect", &[png.id, env.id], "t")
        .unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);

    let plain = f.core.runs.admit(&f.thread, "no files", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &plain.id).await,
        RunState::Completed
    );

    let recorded = seen.lock().unwrap().clone();
    assert_eq!(recorded.len(), 2);
    let (paths, contents) = &recorded[0];
    assert_eq!(paths.len(), 2);
    assert_eq!(paths[0], stored_png);
    assert_eq!(contents[0], png_bytes);
    assert_ne!(paths[1], stored_env);
    assert_eq!(
        String::from_utf8(contents[1].clone()).unwrap(),
        "REMOTE=[hidden: GitHub token]\nMODE=dev\n"
    );
    assert!(recorded[1].0.is_empty());
}
