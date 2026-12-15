use super::*;

/// The call refused the value with exactly this message.
fn invalid<T>(result: Result<T>, message: &str) {
    match result {
        Err(CoreError::Invalid(got)) => {
            assert_eq!(got, message)
        }
        Err(other) => panic!("refused with {other:?}, not {message}"),
        Ok(_) => panic!("accepted what must be refused: {message}"),
    }
}

#[test]
fn scoped_edits_are_explicit_and_null_is_only_a_nullable_value() {
    use orbyn_contracts::{PreferenceEdit, ScopedPreferencesQuery};
    assert!(serde_json::from_value::<PreferenceEdit>(json!({"op":"set"})).is_err());
    assert!(
        serde_json::from_value::<PreferenceEdit>(json!({"op":"inherit","value":null})).is_err()
    );
    assert!(serde_json::from_value::<ScopedPreferencesQuery>(json!({})).is_err());
    assert!(serde_json::from_value::<ScopedPreferencesQuery>(json!({"scope":null})).is_err());
    assert!(check(definition("auto_settle_after_days").unwrap(), &Value::Null).is_ok());
    invalid(
        check(definition("auto_pull").unwrap(), &Value::Null),
        "That is not a valid value for auto_pull.",
    );
}

#[test]
fn a_crew_turn_budget_is_whole_turns_or_none() {
    let budget = definition(CREW_TURN_BUDGET).unwrap();
    assert!(check(budget, &json!(0)).is_ok(), "0 is no crew budget");
    assert!(check(budget, &json!(30)).is_ok());
    invalid(
        check(budget, &json!(1.5)),
        "A crew turn budget is a whole number of turns, or 0 for no budget.",
    );
    invalid(
        check(budget, &json!("30")),
        "That is not a valid value for crew_turn_budget.",
    );
    invalid(
        check(budget, &json!(-1)),
        "That is not a valid value for crew_turn_budget.",
    );
}

#[test]
fn a_crew_disk_floor_defaults_to_five_gigabytes() {
    assert_eq!((definition(CREW_MIN_FREE_GB).unwrap().default)(), json!(5));
}

#[test]
fn a_crew_disk_floor_is_whole_gigabytes_from_one_to_five_hundred() {
    let floor = definition(CREW_MIN_FREE_GB).unwrap();
    for good in [1, 5, 500] {
        assert!(check(floor, &json!(good)).is_ok(), "{good}");
    }
    for bad in [json!(0), json!(501), json!(-1), json!(1.5)] {
        let error = check(floor, &bad).unwrap_err();
        assert!(
            matches!(
                &error,
                CoreError::Invalid(message) if message == "Enter a number from 1 to 500."
            ),
            "{bad}: {error:?}"
        );
    }
}

#[test]
fn a_background_interval_is_at_least_a_minute() {
    for key in BACKGROUND_INTERVALS {
        let interval = definition(key).unwrap();
        invalid(
            check(interval, &json!(0)),
            "The shortest background interval is 1 minute.",
        );
        invalid(
            check(interval, &json!(-5)),
            &format!("That is not a valid value for {key}."),
        );
        assert!(
            check(interval, &json!(1)).is_ok(),
            "{key} refused its own min"
        );
        assert!(
            check(interval, &json!(5)).is_ok(),
            "{key} refused a normal value"
        );
    }
}

#[test]
fn defaults_fit_their_own_rules_and_keys_are_unique() {
    for definition in DEFINITIONS {
        check(definition, &(definition.default)()).unwrap();
        let same = DEFINITIONS
            .iter()
            .filter(|d| d.key == definition.key)
            .count();
        assert_eq!(same, 1, "{}", definition.key);
    }
}

#[test]
fn the_claude_engine_path_defaults_to_sdk_and_takes_only_sdk_or_cli() {
    let path = definition(CLAUDE_ENGINE_PATH).unwrap();
    assert_eq!((path.default)(), json!("sdk"));
    assert!(!path.project, "one choice for the whole computer");
    assert!(check(path, &json!("cli")).is_ok());
    assert!(check(path, &json!("sdk")).is_ok());
    for bad in [json!("auto"), json!(""), json!(true), json!(null)] {
        invalid(
            check(path, &bad),
            "That is not a valid value for claude_engine_path.",
        );
    }
}

#[test]
fn automatic_storage_cleanup_is_whole_days_from_one_to_ninety_or_off() {
    let cleanup = definition("storage_cleanup").unwrap();
    for good in [
        json!({}),
        json!({"auto_every_days": 1}),
        json!({"auto_every_days": 90}),
        json!({"auto_every_days": null}),
        json!({"logs_after_days": 7}),
    ] {
        assert!(check(cleanup, &good).is_ok(), "{good}");
    }
    for bad in [
        json!({"auto_every_days": 0}),
        json!({"auto_every_days": 91}),
        json!({"auto_every_days": 1.5}),
        json!({"auto_every_days": "7"}),
        json!({"auto_every_days": -1}),
    ] {
        invalid(
            check(cleanup, &bad),
            "That is not a valid value for storage_cleanup.",
        );
    }
}

#[test]
fn shapes_are_enforced() {
    let submodules = definition("worktree_submodules").unwrap();
    assert!(check(submodules, &json!("skip")).is_ok());
    invalid(
        check(submodules, &json!("sometimes")),
        "That is not a valid value for worktree_submodules.",
    );
    invalid(
        check(definition("auto_pull").unwrap(), &json!("yes")),
        "That is not a valid value for auto_pull.",
    );
    invalid(definition("api_token"), "Unknown setting api_token.");
}

mod scoped_consumer_tests {
    use super::invalid;
    use super::*;
    use crate::{
        Core, CoreConfig,
        store::{NewProject, NewThread},
        testing::TempDir,
    };

    #[test]
    fn an_old_project_override_of_a_device_only_key_no_longer_applies() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        let path = dir.path().join("one");
        std::fs::create_dir_all(&path).unwrap();
        let project = core
            .store
            .add_project(NewProject {
                path: path.to_str().unwrap(),
                name: "one",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.set_preferences(
            None,
            &BTreeMap::from([("default_permission_mode".into(), json!("auto_edits"))]),
        )
        .unwrap();
        core.store
            .change_settings(|_| {
                Ok((
                    (),
                    vec![crate::store::scoped_settings::SettingWrite::Project {
                        project_id: project.id.clone(),
                        key: "default_permission_mode".into(),
                        value: Some(json!("full_access").to_string()),
                    }],
                ))
            })
            .unwrap();
        assert_eq!(
            core.preference("default_permission_mode", Some(&project.id))
                .unwrap(),
            json!("auto_edits")
        );
        let view = core
            .preferences(Some(&project.id))
            .unwrap()
            .into_iter()
            .find(|view| view.key == "default_permission_mode")
            .unwrap();
        assert_eq!(
            (view.source.as_str(), view.project_scoped),
            ("global", false)
        );
        invalid(
            core.set_preferences(
                Some(&project.id),
                &BTreeMap::from([("default_permission_mode".into(), json!("auto"))]),
            ),
            "default_permission_mode is not set per project.",
        );
    }

    #[test]
    fn lifecycle_uses_each_projects_nullable_window_and_keeps_global_defaults_separate() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        let mut projects = Vec::new();
        let mut threads = Vec::new();
        for name in ["one", "two"] {
            let path = dir.path().join(name);
            std::fs::create_dir_all(&path).unwrap();
            let project = core
                .store
                .add_project(NewProject {
                    path: path.to_str().unwrap(),
                    name,
                    is_git: false,
                    managed: false,
                    scratch: false,
                })
                .unwrap();
            threads.push(
                core.store
                    .create_thread(NewThread {
                        project_id: project.id.clone(),
                        title: name.into(),
                        engine: "fixture".into(),
                        model: None,
                        cwd: project.path.clone(),
                        worktree: None,
                        skill_profile: None,
                        parent_thread_id: None,
                        relation: None,
                        scratch: false,
                    })
                    .unwrap(),
            );
            projects.push(project);
        }
        core.store
            .change_settings(|_| {
                Ok((
                    (),
                    vec![crate::store::scoped_settings::SettingWrite::ServerField {
                        field:
                            crate::store::scoped_settings::ServerSettingField::AutoSettleAfterDays,
                        value: Value::Null,
                    }],
                ))
            })
            .unwrap();
        core.set_preferences(
            Some(&projects[0].id),
            &BTreeMap::from([("auto_settle_after_days".into(), json!(1))]),
        )
        .unwrap();
        assert!(
            core.preference("auto_settle_after_days", None)
                .unwrap()
                .is_null()
        );
        let report = core
            .lifecycle_tick(crate::util::unix_now() + 4 * 24 * 60 * 60)
            .unwrap();
        assert_eq!(report.settled, vec![threads[0].id.clone()]);
        core.set_preferences(
            None,
            &BTreeMap::from([("response_streaming_mode".into(), json!("turn"))]),
        )
        .unwrap();
        let scratch_path = dir.path().join("scratch");
        std::fs::create_dir_all(&scratch_path).unwrap();
        let scratch = core
            .store
            .add_project(NewProject {
                path: scratch_path.to_str().unwrap(),
                name: "scratch",
                is_git: false,
                managed: false,
                scratch: true,
            })
            .unwrap();
        assert_eq!(
            core.preference("response_streaming_mode", Some(&scratch.id))
                .unwrap(),
            json!("turn")
        );
        assert!(matches!(
            core.preference("response_streaming_mode", Some("missing")),
            Err(CoreError::NotFound(_))
        ));
        assert!(
            core.store
                .thread(&threads[1].id)
                .unwrap()
                .lifecycle
                .unwrap()
                .settled_at
                .is_none()
        );
    }

    #[cfg(debug_assertions)]
    #[test]
    fn only_the_exact_value_one_turns_the_debug_override_on() {
        assert!(override_on(Some("1")));
        for value in [
            None,
            Some(""),
            Some("0"),
            Some("true"),
            Some("1 "),
            Some("yes"),
        ] {
            assert!(!override_on(value), "{value:?}");
        }
    }

    #[test]
    fn agent_device_access_cannot_be_turned_on_in_a_shipped_build() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        // The safe default is off, and turning it on is refused with a plain reason.
        assert_eq!(
            core.preference("enable_agent_device_access", None).unwrap(),
            json!(false)
        );
        let error = core
            .set_preferences(
                None,
                &BTreeMap::from([("enable_agent_device_access".into(), json!(true))]),
            )
            .unwrap_err();
        assert!(matches!(
            &error,
            CoreError::Invalid(message) if message.contains("keeps it off")
        ));
        assert_eq!(
            core.preference("enable_agent_device_access", None).unwrap(),
            json!(false)
        );
        // A project-scoped write is refused the same way and leaves no override behind.
        let path = dir.path().join("one");
        std::fs::create_dir_all(&path).unwrap();
        let project = core
            .store
            .add_project(NewProject {
                path: path.to_str().unwrap(),
                name: "one",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let error = core
            .set_preferences(
                Some(&project.id),
                &BTreeMap::from([("enable_agent_device_access".into(), json!(true))]),
            )
            .unwrap_err();
        assert!(matches!(
            &error,
            CoreError::Invalid(message) if message.contains("keeps it off")
        ));
        let view = core
            .preferences(Some(&project.id))
            .unwrap()
            .into_iter()
            .find(|view| view.key == "enable_agent_device_access")
            .unwrap();
        assert_eq!(
            (view.value, view.source.as_str(), view.project_scoped),
            (json!(false), "default", true)
        );
        // A write that leaves it off still works, and other settings are unaffected.
        core.set_preferences(
            None,
            &BTreeMap::from([
                ("enable_agent_device_access".into(), json!(false)),
                ("auto_pull".into(), json!(true)),
            ]),
        )
        .unwrap();
        assert_eq!(core.preference("auto_pull", None).unwrap(), json!(true));
    }

    #[test]
    fn disabled_source_control_hosts_is_a_global_list_of_known_forges() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        let key = "disabled_source_control_hosts";
        let setting = definition(key).unwrap();
        assert_eq!((setting.default)(), json!([]));
        assert!(!setting.project, "one list for the whole computer");
        assert_eq!(core.preference(key, None).unwrap(), json!([]));
        core.set_preferences(
            None,
            &BTreeMap::from([(key.to_owned(), json!(["github", "gitlab"]))]),
        )
        .unwrap();
        assert_eq!(
            core.preference(key, None).unwrap(),
            json!(["github", "gitlab"])
        );
        invalid(
            core.set_preferences(
                None,
                &BTreeMap::from([(key.to_owned(), json!(["github", "unknown"]))]),
            ),
            "Unknown source-control host unknown.",
        );
        invalid(
            core.set_preferences(
                None,
                &BTreeMap::from([(key.to_owned(), json!(["github", "github"]))]),
            ),
            "The source-control host github is listed twice.",
        );
        invalid(
            core.set_preferences(None, &BTreeMap::from([(key.to_owned(), json!([1]))])),
            "Every source-control host is a forge id, like github.",
        );
        assert_eq!(
            core.preference(key, None).unwrap(),
            json!(["github", "gitlab"])
        );
    }

    #[test]
    fn a_stored_agent_device_access_grant_resolves_off() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        let path = dir.path().join("one");
        std::fs::create_dir_all(&path).unwrap();
        let project = core
            .store
            .add_project(NewProject {
                path: path.to_str().unwrap(),
                name: "one",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        // A grant written before this guard, at either scope, never resolves as granted.
        core.store
            .change_settings(|_| {
                Ok((
                    (),
                    vec![
                        crate::store::scoped_settings::SettingWrite::Global {
                            key: "pref:enable_agent_device_access".into(),
                            value: Some("true".into()),
                        },
                        crate::store::scoped_settings::SettingWrite::Project {
                            project_id: project.id.clone(),
                            key: "enable_agent_device_access".into(),
                            value: Some("true".into()),
                        },
                    ],
                ))
            })
            .unwrap();
        assert_eq!(
            core.preference("enable_agent_device_access", None).unwrap(),
            json!(false)
        );
        assert_eq!(
            core.preference("enable_agent_device_access", Some(&project.id))
                .unwrap(),
            json!(false)
        );
    }

    #[test]
    fn a_crew_disk_floor_cannot_be_cleared_and_a_change_is_audited() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        let error = core
            .set_preferences(
                None,
                &BTreeMap::from([(CREW_MIN_FREE_GB.to_owned(), Value::Null)]),
            )
            .unwrap_err();
        assert!(matches!(
            &error,
            CoreError::Invalid(message) if message == "Enter a number from 1 to 500."
        ));
        assert_eq!(core.preference(CREW_MIN_FREE_GB, None).unwrap(), json!(5));
        core.set_preferences(
            None,
            &BTreeMap::from([(CREW_MIN_FREE_GB.to_owned(), json!(7))]),
        )
        .unwrap();
        assert_eq!(core.preference(CREW_MIN_FREE_GB, None).unwrap(), json!(7));
        let audit = core.store.list_audit(None, 20).unwrap();
        let row = audit
            .iter()
            .find(|row| row.action == "crew.disk_floor.set")
            .expect("the floor change is audited");
        assert_eq!(
            (row.actor.as_str(), row.target.as_str(), row.source.as_str()),
            ("user", "crew_min_free_gb", "user")
        );
        assert_eq!(row.detail, json!({"gb": 7}));
    }

    #[test]
    fn a_refused_batch_leaves_no_floor_change_in_the_audit_log() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        // One valid floor and one key the catalog does not know: the batch is refused whole.
        let error = core.set_preferences(
            None,
            &BTreeMap::from([
                (CREW_MIN_FREE_GB.to_owned(), json!(7)),
                ("no_such_preference".to_owned(), json!(1)),
            ]),
        );
        invalid(error, "Unknown setting no_such_preference.");
        assert_eq!(core.preference(CREW_MIN_FREE_GB, None).unwrap(), json!(5));
        let audit = core.store.list_audit(None, 20).unwrap();
        assert!(
            audit.iter().all(|row| row.action != "crew.disk_floor.set"),
            "a refused batch must not be audited as a change"
        );
    }
}
