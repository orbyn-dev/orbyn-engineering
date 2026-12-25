//! Re-exports the pure `engineering.settings` record primitives owned by `crate::util::primitives`.

pub use crate::util::primitives::settings_record::*;

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use orbyn_contracts::KeybindingRule;
    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn there_are_eleven_unique_synced_keys_all_in_the_catalog() {
        let unique: BTreeSet<_> = SYNCED_KEYS.iter().collect();
        assert_eq!(unique.len(), 11);
        let catalog: BTreeSet<_> = crate::settings::preferences::catalog_keys().collect();
        assert_eq!(catalog.len(), 76);
        assert!(SYNCED_KEYS.iter().all(|key| catalog.contains(key)));
        // The four that escalate, and the stamp, are never staged.
        for never in [
            "default_permission_mode",
            "default_project_scripts",
            "enable_agent_browser_access",
            "enable_agent_device_access",
            // A source-control host is switched off on this computer only.
            "disabled_source_control_hosts",
            "default_theme_set_at",
            // Cost and reach: another device could pick a costlier engine, model or
            // effort, or widen where agents work.
            "default_engine",
            "default_model_options",
            "default_model",
            "fallback_model",
            "text_generation_model",
            "text_generation_models",
            "default_effort",
            "default_thread_env_mode",
            // A peer could turn model calls back on.
            "auto_thread_titles",
            "branch_naming_mode",
            // When the crew digest sends is this device's: another device must not move it.
            "crew_digest",
            // A spending limit belongs to this device: another device must not set it.
            "crew_turn_budget",
            // Free disk is a property of this device.
            "crew_min_free_gb",
            // Terminal-attention detection is a device setting, never synced.
            "terminal_attention_enabled",
            "terminal_attention_quiet_seconds",
            // Service-owned provider defaults, executable overrides and per-account model
            // favourites stay local.
            "provider_account_defaults",
            "provider_role_defaults",
            "provider_executable_overrides",
            "provider_model_favorites",
        ] {
            assert!(
                stage_preference(never, None, Some(&json!("x"))).is_empty(),
                "{never}"
            );
        }
    }

    #[test]
    fn an_element_name_is_16_hash_characters_inside_the_alphabet() {
        for id in [
            "gpt-5",
            "a model id with spaces and ünïcode and /slashes/ that is far longer than sixty-four characters in total",
            "",
        ] {
            let name = element_name("favorite_models", id);
            assert!(valid_field_name(&name), "{name}");
            assert_eq!(name.len(), "favorite_models:".len() + 16);
        }
        assert_eq!(
            element_name("favorite_models", "a"),
            element_name("favorite_models", "a")
        );
        assert_ne!(
            element_name("favorite_models", "a"),
            element_name("favorite_models", "b")
        );
        assert_ne!(
            element_name("favorite_models", "a"),
            element_name("hidden_models", "a")
        );
        // A known vector: the RFC 4648 base32 of SHA-256("a"), lowercased, cut to 16.
        assert_eq!(hash16("a"), "zklycewkdo64v6wc");
    }

    #[test]
    fn a_set_stages_one_field_per_added_element_and_a_tombstone_per_removed_one() {
        let old = json!(["a", "b"]);
        let new = json!(["b", "c"]);
        let staged = stage_preference("favorite_models", Some(&old), Some(&new));
        assert_eq!(staged.len(), 2);
        assert!(staged.contains(&Staged::Field {
            name: element_name("favorite_models", "c"),
            value: json!({ "id": "c" }),
        }));
        assert!(staged.contains(&Staged::Field {
            name: element_name("favorite_models", "a"),
            value: json!({ "id": "a", "removed": true }),
        }));
        // Nothing changed, nothing staged.
        assert!(stage_preference("favorite_models", Some(&new), Some(&new)).is_empty());
        // Resetting to the default removes every element.
        assert_eq!(stage_preference("hidden_models", Some(&old), None).len(), 2);
    }

    #[test]
    fn two_devices_adding_different_models_keep_both() {
        use super::super::merge::{Field, Record, Stamp, merge_records};
        let element = |name: String, device: &str| {
            let Staged::Field { name, value } =
                stage_preference("favorite_models", None, Some(&json!([name]))).remove(0)
            else {
                unreachable!()
            };
            (
                name,
                Field {
                    value,
                    stamp: Stamp {
                        wall_ms: 1,
                        counter: 0,
                        device: device.into(),
                    },
                },
            )
        };
        let a: Record = [element("m1".into(), "a")].into();
        let b: Record = [element("m2".into(), "b")].into();
        assert_eq!(merge_records(&a, &b).record.len(), 2);
    }

    #[test]
    fn a_plain_key_stages_its_value_and_null_when_reset() {
        assert_eq!(
            stage_preference("preview_appearance", None, Some(&json!("dark"))),
            vec![Staged::Field {
                name: "preview_appearance".into(),
                value: json!("dark")
            }]
        );
        assert_eq!(
            stage_preference("preview_appearance", Some(&json!("dark")), None),
            vec![Staged::Field {
                name: "preview_appearance".into(),
                value: Value::Null
            }]
        );
    }

    #[test]
    fn limits_keep_a_setting_local() {
        let big = json!("x".repeat(MAX_VALUE_BYTES + 1));
        assert_eq!(
            stage_preference("branch_name_instructions", None, Some(&big)),
            vec![Staged::Skipped {
                name: "branch_name_instructions".into()
            }]
        );
        let many: Vec<String> = (0..=MAX_LIST).map(|n| format!("m{n}")).collect();
        assert!(matches!(
            stage_preference("favorite_models", None, Some(&json!(many)))[..],
            [Staged::Skipped { .. }]
        ));
        assert!(matches!(
            stage_preference("model_order", None, Some(&json!(many)))[..],
            [Staged::Skipped { .. }]
        ));
    }

    #[test]
    fn a_key_is_normalised_before_it_is_hashed() {
        let name = |key: &str| keybinding_name(key, Some("!terminalFocus"));
        assert_eq!(name("Mod+Y"), name("mod+y"));
        assert_eq!(name(" mod + y "), name("mod+y"));
        assert_ne!(name("mod+y"), name("mod+u"));
        assert_ne!(name("mod+y"), keybinding_name("mod+y", None));
    }

    #[test]
    fn a_keybinding_has_one_field_per_key_and_when_and_names_its_own_hash() {
        let rule = KeybindingRule {
            key: "mod+y".into(),
            command: "sidebar.toggle".into(),
            when: Some("!terminalFocus".into()),
            remove: false,
        };
        let Staged::Field { name, value } = stage_keybinding(&rule) else {
            panic!()
        };
        assert_eq!(keybinding_of(&name, &value), Some(rule.clone()));
        let other_when = KeybindingRule {
            when: None,
            ..rule.clone()
        };
        assert_ne!(
            name,
            match stage_keybinding(&other_when) {
                Staged::Field { name, .. } => name,
                Staged::Skipped { name } => name,
            }
        );
        // A value filed under someone else's name is refused.
        assert_eq!(keybinding_of("keybindings:aaaaaaaaaaaaaaaa", &value), None);
    }
}
