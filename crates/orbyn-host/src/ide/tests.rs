use super::*;

#[test]
fn unavailable_state_reports_reason_and_refuses_ide_mode() {
    let ide = IdeState::new(false, None);
    let shell = ShellBridge::default();

    let status = ide.status();
    assert!(!status.available);
    assert_eq!(status.mode, IdeMode::Ade);
    assert_eq!(status.dock, IdeDockState::Docked);
    assert_eq!(status.host, None);
    assert_eq!(status.reason.as_deref(), Some(IDE_UNAVAILABLE_REASON));

    let err = ide
        .set_mode(
            &shell,
            SetIdeMode {
                mode: IdeMode::Ide,
                dock: None,
            },
        )
        .unwrap_err();
    assert!(matches!(err, CoreError::Invalid(msg) if msg == IDE_UNAVAILABLE_REASON));

    // Staying in ADE mode and toggling dock is still allowed.
    let updated = ide
        .set_mode(
            &shell,
            SetIdeMode {
                mode: IdeMode::Ade,
                dock: Some(IdeDockState::Hidden),
            },
        )
        .unwrap();
    assert_eq!(updated.mode, IdeMode::Ade);
    assert_eq!(updated.dock, IdeDockState::Hidden);
}

#[test]
fn available_state_switches_mode_and_publishes_shell_event() {
    let ide = IdeState::new(true, None);
    let shell = ShellBridge::default();
    let mut watch = shell.watch();

    let status = ide.status();
    assert!(status.available);
    assert_eq!(status.host.as_deref(), Some(DEFAULT_IDE_HOST));
    assert_eq!(status.reason, None);

    let to_ide = ide
        .set_mode(
            &shell,
            SetIdeMode {
                mode: IdeMode::Ide,
                dock: Some(IdeDockState::Docked),
            },
        )
        .unwrap();
    assert_eq!(to_ide.mode, IdeMode::Ide);
    assert_eq!(to_ide.dock, IdeDockState::Hidden);
    assert_eq!(
        watch.events.try_recv().unwrap(),
        ShellEvent::IdeModeChanged {
            status: to_ide.clone()
        }
    );

    let back_to_ade = ide
        .set_mode(
            &shell,
            SetIdeMode {
                mode: IdeMode::Ade,
                dock: Some(IdeDockState::Docked),
            },
        )
        .unwrap();
    assert_eq!(back_to_ade.mode, IdeMode::Ade);
    assert_eq!(back_to_ade.dock, IdeDockState::Docked);
    assert_eq!(
        watch.events.try_recv().unwrap(),
        ShellEvent::IdeModeChanged {
            status: back_to_ade
        }
    );
}

#[test]
fn open_file_validates_path_and_emits_events() {
    let ide = IdeState::new(true, Some("custom-host".into()));
    let shell = ShellBridge::default();
    let mut watch = shell.watch();

    // Rejects traversal, backslashes, absolute/drive paths, empty, control characters and oversized paths.
    for bad in [
        "",
        "   ",
        "../secret",
        "src/../../etc/passwd",
        "..\\secret",
        "src\\..\\..\\etc\\passwd",
        "/etc/passwd",
        "C:\\Windows\\win.ini",
        "src/main.rs\0",
        "src/\nmain.rs",
    ] {
        let err = ide
            .open_file(
                &shell,
                IdeOpenFileRequest {
                    project_id: None,
                    path: bad.to_owned(),
                    line: Some(1),
                    column: None,
                    switch_to_ide: None,
                    worktree_id: None,
                    repo_id: None,
                    worktree_path: None,
                },
            )
            .unwrap_err();
        assert!(
            matches!(err, CoreError::Invalid(_)),
            "expected invalid for {bad:?}"
        );
    }

    // Rejects 0-based line or column and oversized or control-char metadata fields.
    for bad_req in [
        IdeOpenFileRequest {
            project_id: None,
            path: "src/lib.rs".into(),
            line: Some(0),
            column: None,
            switch_to_ide: None,
            worktree_id: None,
            repo_id: None,
            worktree_path: None,
        },
        IdeOpenFileRequest {
            project_id: None,
            path: "src/lib.rs".into(),
            line: Some(1),
            column: Some(0),
            switch_to_ide: None,
            worktree_id: None,
            repo_id: None,
            worktree_path: None,
        },
        IdeOpenFileRequest {
            project_id: Some("p".repeat(MAX_ID_CHARS + 1)),
            path: "src/lib.rs".into(),
            line: Some(1),
            column: None,
            switch_to_ide: None,
            worktree_id: None,
            repo_id: None,
            worktree_path: None,
        },
        IdeOpenFileRequest {
            project_id: Some("proj\n1".into()),
            path: "src/lib.rs".into(),
            line: Some(1),
            column: None,
            switch_to_ide: None,
            worktree_id: None,
            repo_id: None,
            worktree_path: None,
        },
        IdeOpenFileRequest {
            project_id: None,
            path: "src/lib.rs".into(),
            line: Some(1),
            column: None,
            switch_to_ide: None,
            worktree_id: Some("w".repeat(MAX_ID_CHARS + 1)),
            repo_id: None,
            worktree_path: None,
        },
        IdeOpenFileRequest {
            project_id: None,
            path: "src/lib.rs".into(),
            line: Some(1),
            column: None,
            switch_to_ide: None,
            worktree_id: None,
            repo_id: Some("repo\0id".into()),
            worktree_path: None,
        },
        IdeOpenFileRequest {
            project_id: None,
            path: "src/lib.rs".into(),
            line: Some(1),
            column: None,
            switch_to_ide: None,
            worktree_id: None,
            repo_id: None,
            worktree_path: Some("/tmp/\nwt".into()),
        },
        IdeOpenFileRequest {
            project_id: None,
            path: "src/lib.rs".into(),
            line: Some(1),
            column: None,
            switch_to_ide: None,
            worktree_id: None,
            repo_id: None,
            worktree_path: Some("   ".into()),
        },
        IdeOpenFileRequest {
            project_id: None,
            path: "src/lib.rs".into(),
            line: Some(1),
            column: None,
            switch_to_ide: None,
            worktree_id: None,
            repo_id: None,
            worktree_path: Some("relative/worktree".into()),
        },
        IdeOpenFileRequest {
            project_id: None,
            path: "src/lib.rs".into(),
            line: Some(1),
            column: None,
            switch_to_ide: None,
            worktree_id: None,
            repo_id: None,
            worktree_path: Some(if cfg!(windows) {
                r"C:\tmp\..\secret".into()
            } else {
                "/tmp/../secret".into()
            }),
        },
    ] {
        assert!(matches!(
            ide.open_file(&shell, bad_req),
            Err(CoreError::Invalid(_))
        ));
    }

    let too_long = "a".repeat(MAX_PATH_CHARS + 1);
    assert!(matches!(
        ide.open_file(
            &shell,
            IdeOpenFileRequest {
                project_id: None,
                path: too_long,
                line: None,
                column: None,
                switch_to_ide: None,
                worktree_id: None,
                repo_id: None,
                worktree_path: None,
            }
        ),
        Err(CoreError::Invalid(_))
    ));

    // Valid open switches to IDE by default, forwards worktree/repo context, and emits both events.
    let wt_path = if cfg!(windows) {
        r"C:\tmp\worktree"
    } else {
        "/tmp/worktree"
    };
    let req = IdeOpenFileRequest {
        project_id: Some("proj-1".into()),
        path: "src/lib.rs".into(),
        line: Some(42),
        column: Some(7),
        switch_to_ide: None,
        worktree_id: Some("wt-0123456789abcdef".into()),
        repo_id: Some("repo-2".into()),
        worktree_path: Some(wt_path.into()),
    };
    let status = ide.open_file(&shell, req.clone()).unwrap();
    assert_eq!(status.mode, IdeMode::Ide);
    assert_eq!(status.project_id.as_deref(), Some("proj-1"));
    assert_eq!(status.worktree_path.as_deref(), Some(wt_path));
    assert_eq!(
        status.active_file,
        Some(IdeFileLocation {
            path: "src/lib.rs".into(),
            line: Some(42),
            column: Some(7),
        })
    );
    assert_eq!(
        watch.events.try_recv().unwrap(),
        ShellEvent::IdeOpenFile { request: req }
    );
    assert_eq!(
        watch.events.try_recv().unwrap(),
        ShellEvent::IdeModeChanged { status }
    );

    // Switching projects without a new `worktree_path` clears the previous project's stale path.
    let switched = ide
        .open_file(
            &shell,
            IdeOpenFileRequest {
                project_id: Some("proj-2".into()),
                path: "src/main.rs".into(),
                line: Some(1),
                column: None,
                switch_to_ide: Some(false),
                worktree_id: None,
                repo_id: None,
                worktree_path: None,
            },
        )
        .unwrap();
    assert_eq!(switched.project_id.as_deref(), Some("proj-2"));
    assert_eq!(switched.worktree_path, None);
}

#[test]
fn open_file_refuses_when_unavailable() {
    let ide = IdeState::new(false, None);
    let shell = ShellBridge::default();
    let err = ide
        .open_file(
            &shell,
            IdeOpenFileRequest {
                project_id: None,
                path: "src/lib.rs".into(),
                line: Some(1),
                column: None,
                switch_to_ide: Some(false),
                worktree_id: None,
                repo_id: None,
                worktree_path: None,
            },
        )
        .unwrap_err();
    assert!(matches!(err, CoreError::Invalid(msg) if msg == IDE_UNAVAILABLE_REASON));
}

#[test]
fn handoff_validates_bounds_and_publishes_event() {
    let ide = IdeState::new(true, None);
    let shell = ShellBridge::default();
    let mut watch = shell.watch();

    // line == 0 rejected
    let err = ide
        .handoff_selection(
            &shell,
            IdeSelectionHandoff {
                thread_id: None,
                project_id: None,
                path: "src/main.rs".into(),
                line: 0,
                end_line: None,
                excerpt: None,
                language: None,
                diagnostic: None,
                prompt: None,
            },
        )
        .unwrap_err();
    assert!(matches!(err, CoreError::Invalid(_)));

    // Oversized excerpt rejected
    let err = ide
        .handoff_selection(
            &shell,
            IdeSelectionHandoff {
                thread_id: None,
                project_id: None,
                path: "src/main.rs".into(),
                line: 10,
                end_line: Some(12),
                excerpt: Some("x".repeat(MAX_EXCERPT_CHARS + 1)),
                language: Some("rust".into()),
                diagnostic: None,
                prompt: None,
            },
        )
        .unwrap_err();
    assert!(matches!(err, CoreError::Invalid(_)));

    // Oversized diagnostic and prompt rejected
    let err = ide
        .handoff_selection(
            &shell,
            IdeSelectionHandoff {
                thread_id: None,
                project_id: None,
                path: "src/main.rs".into(),
                line: 10,
                end_line: None,
                excerpt: None,
                language: None,
                diagnostic: Some("d".repeat(MAX_NOTE_CHARS + 1)),
                prompt: None,
            },
        )
        .unwrap_err();
    assert!(matches!(err, CoreError::Invalid(_)));

    let err = ide
        .handoff_selection(
            &shell,
            IdeSelectionHandoff {
                thread_id: None,
                project_id: None,
                path: "src/main.rs".into(),
                line: 10,
                end_line: None,
                excerpt: None,
                language: None,
                diagnostic: None,
                prompt: Some("p".repeat(MAX_NOTE_CHARS + 1)),
            },
        )
        .unwrap_err();
    assert!(matches!(err, CoreError::Invalid(_)));

    // Oversized or control-char project_id, thread_id and language rejected
    for bad_handoff in [
        IdeSelectionHandoff {
            thread_id: Some("t".repeat(MAX_ID_CHARS + 1)),
            project_id: None,
            path: "src/main.rs".into(),
            line: 10,
            end_line: None,
            excerpt: None,
            language: None,
            diagnostic: None,
            prompt: None,
        },
        IdeSelectionHandoff {
            thread_id: Some("thread\x00-1".into()),
            project_id: None,
            path: "src/main.rs".into(),
            line: 10,
            end_line: None,
            excerpt: None,
            language: None,
            diagnostic: None,
            prompt: None,
        },
        IdeSelectionHandoff {
            thread_id: None,
            project_id: Some("p".repeat(MAX_ID_CHARS + 1)),
            path: "src/main.rs".into(),
            line: 10,
            end_line: None,
            excerpt: None,
            language: None,
            diagnostic: None,
            prompt: None,
        },
        IdeSelectionHandoff {
            thread_id: None,
            project_id: Some("proj\r1".into()),
            path: "src/main.rs".into(),
            line: 10,
            end_line: None,
            excerpt: None,
            language: None,
            diagnostic: None,
            prompt: None,
        },
        IdeSelectionHandoff {
            thread_id: None,
            project_id: None,
            path: "src/main.rs".into(),
            line: 10,
            end_line: None,
            excerpt: None,
            language: Some("l".repeat(MAX_LANGUAGE_CHARS + 1)),
            diagnostic: None,
            prompt: None,
        },
        IdeSelectionHandoff {
            thread_id: None,
            project_id: None,
            path: "src/main.rs".into(),
            line: 10,
            end_line: None,
            excerpt: None,
            language: Some("rust\n".into()),
            diagnostic: None,
            prompt: None,
        },
    ] {
        assert!(matches!(
            ide.handoff_selection(&shell, bad_handoff),
            Err(CoreError::Invalid(_))
        ));
    }

    // Valid handoff publishes event
    let handoff = IdeSelectionHandoff {
        thread_id: Some("thread-1".into()),
        project_id: Some("proj-1".into()),
        path: "src/main.rs".into(),
        line: 12,
        end_line: Some(18),
        excerpt: Some("fn main() {}".into()),
        language: Some("rust".into()),
        diagnostic: Some("unused variable".into()),
        prompt: Some("Explain this warning".into()),
    };
    ide.handoff_selection(&shell, handoff.clone()).unwrap();
    assert_eq!(
        watch.events.try_recv().unwrap(),
        ShellEvent::IdeSelectionHandoff { handoff }
    );
}

#[test]
fn handoff_refuses_when_unavailable() {
    let ide = IdeState::new(false, None);
    let shell = ShellBridge::default();
    let err = ide
        .handoff_selection(
            &shell,
            IdeSelectionHandoff {
                thread_id: None,
                project_id: None,
                path: "src/main.rs".into(),
                line: 1,
                end_line: None,
                excerpt: None,
                language: None,
                diagnostic: None,
                prompt: None,
            },
        )
        .unwrap_err();
    assert!(matches!(err, CoreError::Invalid(msg) if msg == IDE_UNAVAILABLE_REASON));
}
