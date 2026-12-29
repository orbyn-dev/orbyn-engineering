use super::*;

fn rule(key: &str, command: &str, when: Option<&str>) -> KeybindingRule {
    KeybindingRule {
        key: key.into(),
        command: command.into(),
        when: when.map(str::to_owned),
        remove: false,
    }
}

fn merged_rules(own: &[KeybindingRule]) -> Vec<KeybindingRule> {
    merged(own).into_iter().map(|(rule, _)| rule).collect()
}

fn core_with_account() -> (crate::testing::TempDir, Core) {
    use crate::account::settings_record::ZONE;
    use crate::{CoreConfig, testing::TempDir};
    let dir = TempDir::new();
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    let core = Core::open(config).unwrap();
    core.store
        .account_enable(ZONE, &[], false, Some("test-device"))
        .unwrap();
    (dir, core)
}

#[test]
fn saving_equivalent_chord_in_another_context_replaces_and_stages_the_old_rule() {
    use crate::account::settings_record::{ZONE, keybinding_name};
    let (_dir, core) = core_with_account();
    let old = rule("Mod + Y", "example.action", Some("editor"));
    let other = rule("mod+y", "other.action", Some("browser"));
    let other_chord = rule("alt+z", "example.action", Some("terminal"));
    for value in [&old, &other, &other_chord] {
        core.save_keybinding(value).unwrap();
    }
    let replacement = rule("mod+y", "example.action", Some("sidebar"));
    core.save_keybinding(&replacement).unwrap();
    let (own, issues) = read(&core.keybindings_path());
    assert!(issues.is_empty());
    assert_eq!(own.len(), 3, "{own:?}");
    assert!(own.iter().any(|r| r.key == replacement.key
        && r.when == replacement.when
        && r.command == replacement.command));
    assert!(
        own.iter()
            .any(|r| r.key == other.key && r.when == other.when && r.command == other.command)
    );
    assert!(own.iter().any(|r| r.key == other_chord.key
        && r.when == other_chord.when
        && r.command == other_chord.command));
    let record = core.store.account_record(ZONE).unwrap();
    let previous = &record[&keybinding_name(&old.key, old.when.as_deref())].value;
    assert_eq!(previous["remove"], true);
    let current = &record[&keybinding_name(&replacement.key, replacement.when.as_deref())].value;
    assert_eq!(current["remove"], false);
    assert_eq!(current["command"], replacement.command);
    let same_field = rule("MOD + Y", "example.action", Some("sidebar"));
    core.save_keybinding(&same_field).unwrap();
    let record = core.store.account_record(ZONE).unwrap();
    let current = &record[&keybinding_name(&same_field.key, same_field.when.as_deref())].value;
    assert_eq!(current["remove"], false);
    assert_eq!(current["key"], "MOD + Y");
    let removed = KeybindingRule {
        remove: true,
        ..same_field
    };
    core.save_keybinding(&removed).unwrap();
    let record = core.store.account_record(ZONE).unwrap();
    assert_eq!(
        record[&keybinding_name(&removed.key, removed.when.as_deref())].value["remove"],
        true
    );
}

#[test]
fn reset_restores_the_built_in_binding_and_queues_a_removal() {
    use crate::account::settings_record::{ZONE, keybinding_name};
    let (_dir, core) = core_with_account();
    core.save_keybinding(&rule("mod+y", "sidebar.toggle", None))
        .unwrap();
    let custom = core
        .keybindings()
        .rules
        .into_iter()
        .find(|r| r.key == "mod+y" && r.command == "sidebar.toggle")
        .expect("the rebinding is in the view");
    assert_eq!(custom.custom, Some(true));
    assert_eq!(custom.default_keys, Some(vec!["mod+b".to_owned()]));
    assert!(
        !core
            .keybindings()
            .rules
            .iter()
            .any(|r| r.key == "mod+b" && r.command == "sidebar.toggle")
    );

    let view = core.reset_keybinding("sidebar.toggle", None).unwrap();
    let restored = view
        .rules
        .iter()
        .find(|r| r.key == "mod+b" && r.command == "sidebar.toggle")
        .expect("the built-in binding is back");
    assert_eq!(restored.custom, Some(false));
    assert_eq!(restored.default_keys, Some(vec!["mod+b".to_owned()]));
    assert!(!view.rules.iter().any(|r| r.key == "mod+y"));

    let (own, issues) = read(&core.keybindings_path());
    assert!(issues.is_empty());
    assert!(
        !own.iter()
            .any(|r| r.command == "sidebar.toggle" && !r.remove)
    );
    let record = core.store.account_record(ZONE).unwrap();
    let removed = &record[&keybinding_name("mod+y", None)].value;
    assert_eq!(removed["remove"], true);
    assert_eq!(removed["command"], "sidebar.toggle");
}

#[test]
fn resetting_a_rule_equal_to_a_built_in_one_never_stages_a_removal_that_hides_it() {
    use crate::account::settings_record::{ZONE, keybinding_name};
    let (_dir, core) = core_with_account();
    core.save_keybinding(&rule("mod+b", "sidebar.toggle", None))
        .unwrap();
    let view = core.reset_keybinding("sidebar.toggle", None).unwrap();
    let back = view
        .rules
        .iter()
        .find(|r| r.key == "mod+b" && r.command == "sidebar.toggle")
        .expect("the built-in binding shows");
    assert_eq!(back.custom, Some(false));
    let record = core.store.account_record(ZONE).unwrap();
    let staged = &record[&keybinding_name("mod+b", None)].value;
    assert_eq!(
        staged["remove"], false,
        "a removal of mod+b would hide the built-in binding on another device"
    );
}

#[test]
fn reset_keeps_a_hidden_default_hidden() {
    let (_dir, core) = core_with_account();
    let mut hidden = rule("mod+b", "sidebar.toggle", None);
    hidden.remove = true;
    core.save_keybinding(&hidden).unwrap();
    core.save_keybinding(&rule("mod+y", "thread.pin", Some("!terminalFocus")))
        .unwrap();
    let view = core
        .reset_keybinding("thread.pin", Some("!terminalFocus"))
        .unwrap();
    assert!(
        !view
            .rules
            .iter()
            .any(|r| r.key == "mod+b" && r.command == "sidebar.toggle")
    );
    let pinned = view
        .rules
        .iter()
        .find(|r| r.command == "thread.pin")
        .expect("thread.pin is bound");
    assert_eq!(pinned.key, "mod+shift+p");
    assert_eq!(pinned.custom, Some(false));
    assert!(!view.rules.iter().any(|r| r.key == "mod+y"));
}

#[test]
fn reset_of_a_command_with_no_custom_rule_changes_nothing() {
    let (_dir, core) = core_with_account();
    let before = core.keybindings();
    let after = core.reset_keybinding("sidebar.toggle", None).unwrap();
    assert_eq!(after, before);
    assert!(!core.keybindings_path().exists());
}

#[test]
fn a_bound_command_with_no_built_in_has_no_default_keys() {
    let (_dir, core) = core_with_account();
    core.save_keybinding(&rule("mod+y", "my.custom.command", None))
        .unwrap();
    let custom = core
        .keybindings()
        .rules
        .into_iter()
        .find(|r| r.key == "mod+y" && r.command == "my.custom.command")
        .expect("the custom rule is in the view");
    assert_eq!(custom.custom, Some(true));
    assert_eq!(custom.default_keys, Some(Vec::new()));
}

#[test]
fn the_defaults_have_no_conflicts() {
    assert!(
        conflicts(&defaults()).is_empty(),
        "{:?}",
        conflicts(&defaults())
    );
}

#[test]
fn dictate_and_diff_toggle_defaults_are_disjoint() {
    let d = defaults();
    let at = |c| {
        let r = d.iter().find(|r| r.command == c).unwrap();
        (r.key.as_str(), r.when.as_deref())
    };
    assert_eq!(at("composer.dictate"), ("mod+d", Some("!terminalFocus")));
    assert_eq!(
        at("diff.toggle"),
        ("mod+shift+d", Some("!terminalFocus && !dialogOpen"))
    );
    assert_eq!(at("terminal.split"), ("mod+d", Some("terminalFocus")));
    assert_eq!(
        at("terminal.splitVertical"),
        ("mod+shift+d", Some("terminalFocus"))
    );
}

#[test]
fn the_right_panel_commands_are_bound_in_the_scheme_they_follow() {
    let rules = defaults();
    let one = |command: &str| {
        rules
            .iter()
            .find(|rule| rule.command == command)
            .unwrap_or_else(|| panic!("{command} has no binding"))
    };
    let new = one("rightPanel.new");
    assert_eq!(new.key, "mod+t");
    assert_eq!(
        new.when.as_deref(),
        Some("rightPanelOpen && !terminalFocus")
    );
    // Maximise is the shift variant of the panel toggle (mod+alt+b), as appearance.cycle is of theme.select.
    let maximize = one("rightPanel.maximize");
    assert_eq!(maximize.key, "mod+alt+shift+b");
    assert_eq!(
        maximize.when.as_deref(),
        Some("rightPanelOpen && !terminalFocus")
    );
    assert!(conflicts(&rules).is_empty(), "{:?}", conflicts(&rules));
}

#[test]
fn nine_jumps_are_bound_and_each_can_be_rebound_alone() {
    let rules = defaults();
    for digit in 1..=9 {
        let command = format!("thread.jump.{digit}");
        let found: Vec<_> = rules.iter().filter(|r| r.command == command).collect();
        assert_eq!(found.len(), 1, "{command}");
        assert_eq!(found[0].key, format!("mod+{digit}"));
    }
    let moved = merged_rules(&[rule("alt+3", "thread.jump.3", Some("!terminalFocus"))]);
    assert!(!moved.iter().any(|r| r.key == "mod+3"));
    assert!(moved.iter().any(|r| r.key == "mod+4"));
}

#[test]
fn a_lenient_file_keeps_good_rules_and_names_bad_ones() {
    let text = r#"[
            // mine
            { "key": "mod+x", "command": "a // not a comment" },
            { "key": "", "command": "b" },
            { "nonsense": true },
        ]"#;
    let (rules, issues) = parse(text);
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].command, "a // not a comment");
    assert_eq!(issues.len(), 2);
    assert_eq!(parse("{ nope").1.len(), 1);
}

#[test]
fn repeated_command_in_overlapping_contexts_is_not_a_conflict() {
    let rules = [
        rule("mod+q", "same", None),
        rule("mod+q", "same", Some("")),
        rule("mod+q", "same", Some("!terminalFocus")),
    ];
    assert!(conflicts(&rules).is_empty());
    let mut with_other = rules.to_vec();
    with_other.push(rule("mod+q", "other", Some("!terminalFocus")));
    let clashes = conflicts(&with_other);
    assert_eq!(clashes.len(), 1);
    assert_eq!(clashes[0].commands, ["same", "other"]);
}

#[test]
fn unconditional_context_variants_collide() {
    let rules = [
        rule("mod+q", "one", None),
        rule("mod+q", "two", Some("")),
        rule("mod+q", "three", Some("  ")),
    ];
    let clashes = conflicts(&merged_rules(&rules));
    let clash = clashes
        .iter()
        .find(|clash| clash.key == "mod+q")
        .expect("unconditional rules overlap");
    assert_eq!(clash.when, None);
    assert_eq!(clash.commands, ["one", "two", "three"]);
}

#[test]
fn differently_spelled_keys_conflict_under_the_normalised_key() {
    let rules = [rule("Mod+K", "a.one", None), rule("mod+k ", "a.two", None)];
    let clashes = conflicts(&rules);
    assert_eq!(clashes.len(), 1);
    assert_eq!(clashes[0].key, "mod+k");
    assert_eq!(clashes[0].commands, ["a.one", "a.two"]);
    let mixed = [
        rule("mod+k", "a.one", None),
        rule("MOD+K", "a.two", Some("!terminalFocus")),
    ];
    let clashes = conflicts(&mixed);
    assert_eq!(clashes.len(), 1);
    assert_eq!(clashes[0].key, "mod+k");
    assert_eq!(clashes[0].when.as_deref(), Some("!terminalFocus"));
    assert_eq!(clashes[0].commands, ["a.one", "a.two"]);
}

#[test]
fn rebinding_sidebar_to_palette_key_reports_overlap() {
    let rules = merged_rules(&[rule("mod+k", "sidebar.toggle", None)]);
    let clashes = conflicts(&rules);
    let clash = clashes.iter().find(|clash| clash.key == "mod+k").unwrap();
    assert_eq!(clash.when.as_deref(), Some("!terminalFocus"));
    assert!(
        clash
            .commands
            .iter()
            .any(|command| command == "sidebar.toggle")
    );
    assert!(
        clash
            .commands
            .iter()
            .any(|command| command == "commandPalette.toggle")
    );
}

#[test]
fn the_file_rebinds_removes_and_reports_conflicts() {
    let rules = merged_rules(&[rule("mod+y", "sidebar.toggle", None)]);
    assert!(
        rules
            .iter()
            .any(|r| r.key == "mod+y" && r.command == "sidebar.toggle")
    );
    assert!(!rules.iter().any(|r| r.key == "mod+b"));
    let gone = KeybindingRule {
        remove: true,
        ..rule("mod+j", "terminal.toggle", None)
    };
    assert!(
        !merged_rules(&[gone])
            .iter()
            .any(|r| r.command == "terminal.toggle")
    );
    let clash = [rule("mod+q", "one", None), rule("mod+q", "two", Some("x"))];
    assert_eq!(conflicts(&merged_rules(&clash))[0].commands, ["one", "two"]);
    let disjoint = [
        rule("mod+q", "one", Some("terminalFocus")),
        rule("mod+q", "two", Some("!terminalFocus")),
    ];
    assert!(conflicts(&merged_rules(&disjoint)).is_empty());
    let blank = [
        rule("mod+q", "one", Some("  ")),
        rule("mod+q", "two", Some("!terminalFocus")),
    ];
    assert_eq!(conflicts(&merged_rules(&blank))[0].commands, ["one", "two"]);
    let same = [rule("a", "one", None), rule("a", "two", None)];
    assert_eq!(conflicts(&same)[0].commands, ["one", "two"]);
}

#[test]
fn removing_all_default_keys_of_a_multi_default_command_keeps_every_removal_marker() {
    let (_dir, core) = core_with_account();
    let when = Some("composerFocus && draftRoute");
    core.save_keybinding(&rule("mod+shift+enter", "composer.sendBackground", when))
        .unwrap();
    for key in ["mod+enter", "mod+alt+enter"] {
        core.save_keybinding(&KeybindingRule {
            remove: true,
            ..rule(key, "composer.sendBackground", when)
        })
        .unwrap();
    }
    let view = core.keybindings();
    assert!(
        !view
            .rules
            .iter()
            .any(|r| r.command == "composer.sendBackground" && r.when.as_deref() == when),
        "expected all defaults for composer.sendBackground to be unbound"
    );
}

#[test]
fn merged_normalizes_keys_and_respects_when_on_remove() {
    // 1. Differently-spelled key (`Mod + B`) removes and displaces built-in `mod+b`.
    let removed = KeybindingRule {
        remove: true,
        ..rule("Mod + B", "sidebar.toggle", None)
    };
    assert!(
        !merged_rules(&[removed])
            .iter()
            .any(|r| r.command == "sidebar.toggle"),
        "normalized key must match built-in default on remove"
    );
    let displaced = merged_rules(&[rule("MOD + B", "my.other.command", None)]);
    assert!(
        !displaced.iter().any(|r| r.command == "sidebar.toggle"),
        "normalized key must displace existing binding in the same context"
    );
    assert!(displaced.iter().any(|r| r.command == "my.other.command"));

    // 2. Removing a binding in one `when` context leaves another `when` context intact.
    let kept = merged_rules(&[
        rule("mod+y", "custom.cmd", Some("editor")),
        rule("mod+y", "custom.cmd", Some("sidebar")),
        KeybindingRule {
            remove: true,
            ..rule("Mod+Y", "custom.cmd", Some("editor"))
        },
    ]);
    assert!(
        !kept
            .iter()
            .any(|r| r.command == "custom.cmd" && r.when.as_deref() == Some("editor"))
    );
    assert!(
        kept.iter()
            .any(|r| r.command == "custom.cmd" && r.when.as_deref() == Some("sidebar")),
        "remove rule must only remove the matching `when` context"
    );
}

#[test]
fn unreadable_keybindings_file_reports_issue_and_refuses_clobber() {
    let dir = crate::testing::TempDir::new();
    let path = dir.path().join("keybindings.json");
    let raw = vec![0xFF, 0xFE, 0x00, 0x80];
    std::fs::write(&path, &raw).unwrap();
    let (rules, issues) = read(&path);
    assert!(rules.is_empty());
    assert!(!issues.is_empty(), "non-UTF-8 file must report an issue");

    let writer = std::sync::Mutex::new(());
    let err = write_synced_rules(&path, &writer, &[rule("mod+k", "custom.cmd", None)]).unwrap_err();
    assert!(matches!(err, CoreError::Invalid(_)), "{err:?}");
    assert_eq!(
        std::fs::read(&path).unwrap(),
        raw,
        "unreadable keybindings file must not be overwritten"
    );
}
