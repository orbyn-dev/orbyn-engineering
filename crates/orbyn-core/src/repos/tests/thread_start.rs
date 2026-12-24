use super::*;

#[tokio::test]
async fn a_thread_in_two_repositories_gets_a_folder_with_a_worktree_on_one_branch_in_each() {
    let dir = TempDir::new();
    let (core, project, other_id, main, other) = two_trusted(&dir).await;
    let mut input = start_input(&[(&other_id, "main"), (&project, "main")]);
    input.branch_name = Some("feature/shared".into());
    let thread = core.start_repo_thread(&project, input).await.unwrap();
    let folder = core.task_folder(&thread.id).await.unwrap();
    assert_eq!(folder.branch, "feature/shared");
    assert_eq!(folder.root, thread.cwd);
    assert!(Path::new(&thread.cwd).starts_with(dir.path().join("data/threads")));
    assert!(
        !Path::new(&thread.cwd).join(".git").exists(),
        "the folder is not a repository"
    );
    // The project's own folder is primary and first; each worktree is `<folder>/<name>` on the shared branch.
    assert_eq!(folder.repos[0].repo_id, project);
    assert_eq!(folder.repos.len(), 2);
    for repo in &folder.repos {
        assert_eq!(repo.branch, "feature/shared");
        assert!(
            Path::new(&thread.cwd)
                .join(&repo.name)
                .join("a.txt")
                .exists()
        );
    }
    assert!(
        branches(&main).contains("feature/shared") && branches(&other).contains("feature/shared")
    );
    assert_eq!(folder.max_per_thread, 8);
    // Calls with no repo_id act on the primary worktree; the repo_id picks the other one.
    assert_eq!(
        core.read_file(&thread.id, "a.txt").await.unwrap().content,
        "one\n"
    );
    let second = crate::in_repo(Some(other_id), core.read_file(&thread.id, "a.txt"))
        .await
        .unwrap();
    assert_eq!(second.content, "other\n");
}

#[tokio::test]
async fn each_repository_keeps_the_branch_its_worktree_was_cut_from() {
    let dir = TempDir::new();
    let (core, project, other_id, _main, other) = two_trusted(&dir).await;
    // A second branch in the other repository: each worktree is cut from its own choice, not one shared base.
    run_git(&other, &["branch", "release"]);
    let mut input = start_input(&[(&project, "main"), (&other_id, "release")]);
    input.branch_name = Some("feature/bases".into());
    let thread = core.start_repo_thread(&project, input).await.unwrap();
    let folder = core.task_folder(&thread.id).await.unwrap();
    let base = |repos: &[orbyn_contracts::ThreadRepo], repo_id: &str| {
        repos
            .iter()
            .find(|repo| repo.repo_id == repo_id)
            .and_then(|repo| repo.base_branch.clone())
    };
    let listed = core.thread_repos(&thread.id).await.unwrap();
    assert_eq!(base(&listed, &project).as_deref(), Some("main"));
    assert_eq!(base(&listed, &other_id).as_deref(), Some("release"));
    // The task folder read serves the same per-repository base.
    assert_eq!(base(&folder.repos, &other_id).as_deref(), Some("release"));
    // A repository added later records the branch its worktree was cut from: the one checked out there.
    let made = repo(&dir.path().join("made"));
    run_git(&made, &["checkout", "-q", "-b", "topic"]);
    let row = core
        .add_repo_folder(
            &project,
            AddRepoFolder {
                path: path_text(&made),
            },
        )
        .await
        .unwrap();
    core.trust_repo(&project, &row.id).await.unwrap();
    let joined = core
        .add_thread_repo(
            &thread.id,
            orbyn_contracts::AddThreadRepo {
                repo_id: row.id.clone(),
            },
        )
        .await
        .unwrap();
    assert_eq!(joined.base_branch.as_deref(), Some("topic"));
    let listed = core.thread_repos(&thread.id).await.unwrap();
    assert_eq!(base(&listed, &row.id).as_deref(), Some("topic"));
}

#[tokio::test]
async fn a_repo_thread_is_refused_before_anything_is_made_when_the_choice_is_not_usable() {
    let dir = TempDir::new();
    let (core, project, other_id, main, other) = two_trusted(&dir).await;
    let untrusted_folder = repo(&dir.path().join("third"));
    let third = core
        .add_repo_folder(
            &project,
            AddRepoFolder {
                path: path_text(&untrusted_folder),
            },
        )
        .await
        .unwrap();
    let state = |c: &Core| {
        std::fs::read_dir(c.config.data_dir.join("threads"))
            .map(|d| d.count())
            .unwrap_or(0)
    };
    let refuse = |input: orbyn_contracts::StartThreadInput| {
        let core = core.clone();
        let project = project.clone();
        async move { core.start_repo_thread(&project, input).await.unwrap_err() }
    };
    // Untrusted, one repository, nine repositories, twice the same, a bad branch, a taken branch name.
    assert!(matches!(
        refuse(start_input(&[(&project, "main"), (&third.id, "main")])).await,
        CoreError::RepoUntrusted(_)
    ));
    assert!(matches!(
        refuse(start_input(&[(&project, "main")])).await,
        CoreError::Invalid(_)
    ));
    let many: Vec<(String, &str)> = (0..9).map(|n| (format!("r{n}"), "main")).collect();
    let many: Vec<(&str, &str)> = many.iter().map(|(a, b)| (a.as_str(), *b)).collect();
    assert!(matches!(
        refuse(start_input(&many)).await,
        CoreError::RepoLimit(_)
    ));
    assert!(matches!(
        refuse(start_input(&[(&project, "main"), (&project, "main")])).await,
        CoreError::Invalid(_)
    ));
    assert!(matches!(
        refuse(start_input(&[(&project, "main"), (&other_id, "nope")])).await,
        CoreError::Invalid(_)
    ));
    assert!(matches!(
        refuse(start_input(&[(&project, "-x"), (&other_id, "main")])).await,
        CoreError::Invalid(_)
    ));
    assert!(matches!(
        refuse(start_input(&[(&project, "main"), ("no-such", "main")])).await,
        CoreError::NotFound(_)
    ));
    let mut bad = start_input(&[(&project, "main"), (&other_id, "main")]);
    bad.branch_name = Some("bad..name".into());
    assert!(matches!(refuse(bad).await, CoreError::Invalid(_)));
    let mut taken = start_input(&[(&project, "main"), (&other_id, "main")]);
    taken.branch_name = Some("main".into());
    assert!(matches!(refuse(taken).await, CoreError::Invalid(_)));
    let mut mode = start_input(&[(&project, "main"), (&other_id, "main")]);
    mode.engine = "no-such-engine".into();
    assert!(refuse(mode).await.status() >= 400);
    use orbyn_contracts::PermissionMode::{Auto, Supervised};
    assert!(super::super::threads::check_mode(&[Supervised, Auto], Auto, "e").is_ok());
    assert!(matches!(
        super::super::threads::check_mode(&[Supervised], Auto, "e"),
        Err(CoreError::PermissionModeUnsupported(_))
    ));
    assert_eq!(state(&core), 0, "nothing was created");
    assert!(!branches(&main).contains("orbyn/") && !branches(&other).contains("orbyn/"));
    assert!(
        core.store
            .list_threads(Some(&project), false)
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_failure_part_way_leaves_no_worktree_branch_or_thread() {
    let dir = TempDir::new();
    let (core, project, other_id, main, other) = two_trusted(&dir).await;
    // The second repository's folder is gone, so its worktree cannot be made after the first was.
    std::fs::remove_dir_all(&other).unwrap();
    let error = core
        .start_repo_thread(
            &project,
            start_input(&[(&project, "main"), (&other_id, "main")]),
        )
        .await;
    assert_invalid(error, "is not a branch");
    assert!(!branches(&main).contains("orbyn/"), "{}", branches(&main));
    assert!(
        std::fs::read_dir(dir.path().join("data/threads")).map_or(true, |mut d| d.next().is_none())
    );
    assert!(
        core.store
            .list_threads(Some(&project), false)
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_third_repository_joins_a_thread_on_its_branch_and_the_eighth_is_the_last() {
    let dir = TempDir::new();
    let (core, project, other_id, _main, _other) = two_trusted(&dir).await;
    let thread = core
        .start_repo_thread(
            &project,
            start_input(&[(&project, "main"), (&other_id, "main")]),
        )
        .await
        .unwrap();
    let branch = core.task_folder(&thread.id).await.unwrap().branch;
    let extra = core
        .create_repo(
            &project,
            CreateRepo {
                name: "extra".into(),
            },
        )
        .await
        .unwrap();
    // A new empty repository has no commit, so it has no branch to cut from.
    assert!(matches!(
        core.add_thread_repo(
            &thread.id,
            orbyn_contracts::AddThreadRepo {
                repo_id: extra.id.clone()
            }
        )
        .await,
        Err(CoreError::Git(_))
    ));
    let made = repo(&dir.path().join("made"));
    let row = core
        .add_repo_folder(
            &project,
            AddRepoFolder {
                path: path_text(&made),
            },
        )
        .await
        .unwrap();
    // Untrusted is refused; trusted joins on the thread's branch.
    assert!(matches!(
        core.add_thread_repo(
            &thread.id,
            orbyn_contracts::AddThreadRepo {
                repo_id: row.id.clone()
            }
        )
        .await,
        Err(CoreError::RepoUntrusted(_))
    ));
    core.trust_repo(&project, &row.id).await.unwrap();
    let joined = core
        .add_thread_repo(
            &thread.id,
            orbyn_contracts::AddThreadRepo {
                repo_id: row.id.clone(),
            },
        )
        .await
        .unwrap();
    assert_eq!(joined.branch, branch);
    assert!(branches(&made).contains(&branch));
    assert!(matches!(
        core.add_thread_repo(
            &thread.id,
            orbyn_contracts::AddThreadRepo {
                repo_id: row.id.clone()
            }
        )
        .await,
        Err(CoreError::Invalid(_))
    ));
    assert_eq!(core.task_folder(&thread.id).await.unwrap().repos.len(), 3);
    // An ordinary thread has no task folder and takes no repository.
    let plain = core
        .store
        .create_thread(crate::store::NewThread {
            project_id: project.clone(),
            title: "p".into(),
            engine: "claude".into(),
            model: None,
            cwd: path_text(&dir.path().join("main")),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap()
        .id;
    assert!(matches!(
        core.task_folder(&plain).await,
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        core.add_thread_repo(&plain, orbyn_contracts::AddThreadRepo { repo_id: row.id })
            .await,
        Err(CoreError::NotFound(_))
    ));
}

#[tokio::test]
async fn an_untrusted_primary_folder_cannot_start_a_repo_thread_either() {
    let dir = TempDir::new();
    let core = core(&dir, true).await;
    let (main, other) = two_repos(&dir);
    let project = core.add_project(&path_text(&main)).await.unwrap().id;
    let added = core
        .add_repo_folder(
            &project,
            AddRepoFolder {
                path: path_text(&other),
            },
        )
        .await
        .unwrap();
    core.trust_repo(&project, &added.id).await.unwrap();
    let error = core
        .start_repo_thread(
            &project,
            start_input(&[(&project, "main"), (&added.id, "main")]),
        )
        .await
        .unwrap_err();
    assert!(matches!(error, CoreError::RepoUntrusted(_)), "{error:?}");
    assert!(
        !dir.path().join("data/threads").exists()
            || std::fs::read_dir(dir.path().join("data/threads"))
                .unwrap()
                .next()
                .is_none()
    );
}

#[tokio::test]
async fn code_requires_exact_task_membership_even_when_git_still_lists_the_checkout() {
    let dir = TempDir::new();
    let (core, project, other, _, _) = two_trusted(&dir).await;
    let input = start_input(&[(&project, "main"), (&other, "main")]);
    let thread = core.start_repo_thread(&project, input).await.unwrap();
    for record in core.store.thread_repos(&thread.id).unwrap() {
        let repo = (record.repo_id != project).then(|| record.repo_id.clone());
        let list = crate::in_repo(repo.clone(), core.explorer_worktrees(&project, None, true))
            .await
            .unwrap();
        let root = crate::util::canonicalize(Path::new(&record.worktree_path)).unwrap();
        let row = list
            .worktrees
            .iter()
            .find(|row| Path::new(&row.path) == root)
            .unwrap();
        assert_eq!(row.threads.len(), 1);
        assert_eq!(row.threads[0].id, thread.id);
        let revision = row.checkout_revision.as_deref().unwrap();
        let open = || core.code_checkout(&project, &row.id, repo.clone(), revision);
        let tree = open().await.unwrap().tree("", "", true).await.unwrap();
        assert!(tree.entries.iter().any(|entry| entry.path == "a.txt"));
        assert!(
            crate::in_repo(
                repo.clone(),
                core.explorer_tree(&project, &row.id, "", "", true),
            )
            .await
            .is_err()
        );
        assert!(
            open()
                .await
                .unwrap()
                .read("../outside".into(), false)
                .await
                .is_err()
        );
        if repo.is_some() {
            let stale = open().await.unwrap();
            core.store.thread_repo_delete(&thread.id, &other).unwrap();
            assert!(open().await.is_err());
            assert!(stale.read("a.txt".into(), false).await.is_err());
            let refreshed =
                crate::in_repo(repo.clone(), core.explorer_worktrees(&project, None, true))
                    .await
                    .unwrap();
            let detached = refreshed
                .worktrees
                .iter()
                .find(|item| item.id == row.id)
                .unwrap();
            assert!(detached.threads.is_empty());
        }
    }
}

struct AlphaChiefDriver;

#[async_trait::async_trait]
impl crate::agents::driver::EngineDriver for AlphaChiefDriver {
    fn descriptor(&self) -> crate::agents::driver::EngineDescriptor {
        crate::agents::driver::EngineDescriptor {
            id: "alpha".into(),
            name: "Alpha".into(),
            tier: orbyn_contracts::EngineTier::Acp,
            capabilities: orbyn_contracts::EngineCapabilities {
                streaming: true,
                approvals: true,
                resume: true,
                mcp: true,
                sandbox: true,
                managed: true,
                skill_delivery: Vec::new(),
                permission_modes: orbyn_contracts::PermissionMode::ALL.to_vec(),
                ..Default::default()
            },
        }
    }

    async fn probe(&self) -> crate::agents::driver::EngineProbe {
        Default::default()
    }

    async fn models(&self) -> crate::error::Result<Option<crate::agents::driver::ModelCatalog>> {
        let opt_val = |id: &str, label: &str, default| orbyn_contracts::ModelOptionValue {
            id: id.into(),
            label: label.into(),
            default,
            description: None,
        };
        let options = vec![
            orbyn_contracts::ModelOption {
                id: "effort".into(),
                label: "Effort".into(),
                values: vec![
                    opt_val("low", "Low", false),
                    opt_val("xhigh", "Extra high", true),
                ],
            },
            orbyn_contracts::ModelOption {
                id: "service_tier".into(),
                label: "Service tier".into(),
                values: vec![
                    opt_val("default", "Default", true),
                    opt_val("priority", "Priority", false),
                ],
            },
        ];
        let model = |id: &str, is_default| orbyn_contracts::ModelInfo {
            id: id.into(),
            label: id.into(),
            description: None,
            is_default,
            custom: false,
            options: options.clone(),
            input_modalities: Vec::new(),
            context_window: None,
            supports_tools: None,
            upgrade: None,
        };
        Ok(Some(crate::agents::driver::ModelCatalog::engine(vec![
            model("alpha-big", true),
            model("alpha-small", false),
        ])))
    }

    async fn start_run(
        &self,
        _: crate::agents::driver::RunSpec,
        _: tokio::sync::mpsc::Sender<crate::agents::driver::EngineEvent>,
    ) -> crate::error::Result<crate::agents::driver::RunHandle> {
        Err(CoreError::Invalid("unexpected run start".into()))
    }
}

#[tokio::test]
async fn start_repo_thread_honors_explicit_effort_options_and_engine_override_against_chief() {
    let dir = TempDir::new();
    let root = library(&dir.path().join("library"));
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.multi_repo = true;
    config.crew_preview = true;
    let core = Arc::new(Core::open(config).unwrap());
    core.engines.register(Arc::new(AlphaChiefDriver));
    core.workspace
        .setup(WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();

    let (main, other) = two_repos(&dir);
    let project = core.add_project(&path_text(&main)).await.unwrap().id;
    core.store.trust_project(&project, "user").unwrap();
    let added = core
        .add_repo_folder(
            &project,
            AddRepoFolder {
                path: path_text(&other),
            },
        )
        .await
        .unwrap();
    core.trust_repo(&project, &added.id).await.unwrap();

    let chief = orbyn_contracts::CrewBotConfig {
        id: "chief".into(),
        name: "Chief of Staff".into(),
        role: orbyn_contracts::CrewBotRole::Custom,
        face_shape: orbyn_contracts::BotFaceShape::Squircle,
        face_style: Default::default(),
        face_color: "#4F8EF7".into(),
        provider: "alpha".into(),
        model: "alpha-big".into(),
        effort: orbyn_contracts::BotEffort::ExtraHigh,
        worktree_isolated: false,
        enabled: true,
        skill_profile: None,
    };
    let profile = orbyn_contracts::ProjectCrewProfile {
        project_id: project.clone(),
        state: orbyn_contracts::ProjectCrewProfileState::Ready,
        stale_reasons: Vec::new(),
        default_thread_mode: Some(orbyn_contracts::CrewThreadMode::Team),
        chief_comms_mode: None,
        work_mode: orbyn_contracts::CrewWorkMode::Isolated,
        roster: vec![chief],
        max_parallel_bots: 4,
        turn_budget: 20,
        chief_wake_ceiling: None,
        execution_policy: None,
        cleanup_worktrees: true,
        max_depth: 1,
        checks: Vec::new(),
        detected_stack: Vec::new(),
        updated_at: None,
        bot_sunglasses: Default::default(),
    };
    core.store
        .save_project_crew_profile(&profile, "test")
        .unwrap();
    core.save_crew_bot_selection(
        Some(&project),
        "chief",
        Some(&orbyn_contracts::SelectionRecord {
            version: orbyn_contracts::SELECTION_RECORD_VERSION,
            provider: "alpha".into(),
            model: "alpha-big".into(),
            effort: Some(orbyn_contracts::SelectionValue {
                id: "xhigh".into(),
                label: None,
            }),
            options: [("service_tier".to_owned(), "priority".to_owned())]
                .into_iter()
                .collect(),
            identity: None,
            legacy_original: None,
        }),
    )
    .unwrap();

    // 1. Same engine with explicit model, effort, and options overrides Chief defaults.
    let mut overridden = start_input(&[(&project, "main"), (&added.id, "main")]);
    overridden.engine = "alpha".into();
    overridden.model = Some("alpha-small".into());
    overridden.effort = Some("low".into());
    overridden
        .options
        .insert("service_tier".into(), "default".into());
    overridden.branch_name = Some("feature/override-chief".into());
    let thread = core.start_repo_thread(&project, overridden).await.unwrap();
    assert_eq!(thread.engine, "alpha");
    assert_eq!(thread.model.as_deref(), Some("alpha-small"));
    assert_eq!(thread.effort.as_deref(), Some("low"));
    assert_eq!(
        thread.options.get("service_tier").map(String::as_str),
        Some("default")
    );

    // 2. Different engine ("claude") bypasses the Alpha Chief's model, effort, and options.
    let mut other_engine = start_input(&[(&project, "main"), (&added.id, "main")]);
    other_engine.branch_name = Some("feature/other-engine".into());
    let claude_thread = core
        .start_repo_thread(&project, other_engine)
        .await
        .unwrap();
    assert_eq!(claude_thread.engine, "claude");
    assert_ne!(claude_thread.model.as_deref(), Some("alpha-big"));
    assert_ne!(claude_thread.effort.as_deref(), Some("xhigh"));
    assert!(!claude_thread.options.contains_key("service_tier"));
}
