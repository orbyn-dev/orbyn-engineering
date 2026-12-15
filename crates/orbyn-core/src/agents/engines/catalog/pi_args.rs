//! Launch-argument rules for Pi, matching `engine-host/src/families/pi/launch.mjs`
//! (`checkLaunchArgs` plus refusal of user-supplied extension flags).

use crate::error::{CoreError, Result};

const RESERVED_ARGS: &[&str] = &[
    "--continue",
    "-c",
    "--export",
    "--fork",
    "--help",
    "-h",
    "--list-models",
    "--mode",
    "--no-session",
    "--print",
    "-p",
    "--resume",
    "-r",
    "--session",
    "--session-id",
    "--version",
    "-v",
    "--approve",
    "-a",
    "--api-key",
];

// Orbyn injects its own hash-checked extension via `options::pi`; user-supplied
// extension flags are refused at configuration time rather than reaching the host.
const EXTENSION_FLAGS: &[&str] = &["--extension", "-e"];

const ARGS_WITH_VALUES: &[&str] = &[
    "--append-system-prompt",
    "--exclude-tools",
    "-xt",
    "--model",
    "--models",
    "--name",
    "-n",
    "--prompt-template",
    "--provider",
    "--session-dir",
    "--skill",
    "--system-prompt",
    "--theme",
    "--thinking",
    "--tools",
    "-t",
    "--tui-mode",
    "--use-theme",
];

const ARGS_WITHOUT_VALUES: &[&str] = &[
    "--no-approve",
    "-na",
    "--no-builtin-tools",
    "-nbt",
    "--no-context-files",
    "-nc",
    "--no-extensions",
    "-ne",
    "--no-mcp",
    "--no-prompt-templates",
    "-np",
    "--no-skills",
    "-ns",
    "--no-themes",
    "--no-tools",
    "-nt",
    "--offline",
    "--verbose",
];

fn is_reserved(flag: &str) -> bool {
    RESERVED_ARGS.contains(&flag)
}

fn is_extension(flag: &str) -> bool {
    EXTENSION_FLAGS.contains(&flag)
}

fn takes_value(flag: &str) -> bool {
    ARGS_WITH_VALUES.contains(&flag)
}

fn takes_no_value(flag: &str) -> bool {
    ARGS_WITHOUT_VALUES.contains(&flag)
}

fn record_model_flags(flag: &str, has_provider: &mut bool, has_model: &mut bool) {
    if flag == "--provider" {
        *has_provider = true;
    } else if flag == "--model" {
        *has_model = true;
    }
}

fn extension_refused(flag: &str) -> CoreError {
    CoreError::Invalid(format!(
        "Pi launch argument '{flag}' is controlled by Orbyn; extensions cannot be passed in instance arguments."
    ))
}

/// Validates Pi extra launch arguments against Orbyn's reserved, extension,
/// known-option, and positional-argument rules.
pub(crate) fn check(args: &[String]) -> Result<()> {
    let mut has_provider = false;
    let mut has_model = false;
    let mut i = 0;

    while i < args.len() {
        let arg = args[i].as_str();

        if let Some((flag, _value)) = arg.split_once('=')
            && !flag.is_empty()
        {
            if is_extension(flag) {
                return Err(extension_refused(flag));
            }
            if takes_value(flag) {
                if is_reserved(flag) {
                    return Err(CoreError::Invalid(format!(
                        "Pi launch argument '{flag}' is controlled by Orbyn."
                    )));
                }
                record_model_flags(flag, &mut has_provider, &mut has_model);
                i += 1;
                continue;
            }
        }

        let base = if arg.starts_with("--") {
            arg.split_once('=').map_or(arg, |(prefix, _)| prefix)
        } else {
            arg
        };

        if is_reserved(base) {
            return Err(CoreError::Invalid(format!(
                "Pi launch argument '{base}' is controlled by Orbyn."
            )));
        }
        if is_extension(arg) {
            return Err(extension_refused(arg));
        }
        if arg == "--" {
            return Err(CoreError::Invalid(
                "Pi launch arguments cannot include positional prompts.".into(),
            ));
        }

        if takes_value(arg) {
            if i + 1 >= args.len() {
                return Err(CoreError::Invalid(format!(
                    "Pi launch argument '{arg}' requires a value."
                )));
            }
            record_model_flags(arg, &mut has_provider, &mut has_model);
            i += 2;
            continue;
        }

        if takes_no_value(arg) || (arg.starts_with("--") && arg.contains('=')) {
            i += 1;
            continue;
        }

        if arg.starts_with("--") {
            // An extension-defined `--flag` may consume one following non-flag/non-`@` value.
            let consumes_next = args
                .get(i + 1)
                .is_some_and(|next| !next.starts_with('-') && !next.starts_with('@'));
            i += if consumes_next { 2 } else { 1 };
            continue;
        }

        if arg.starts_with('-') {
            return Err(CoreError::Invalid(format!(
                "Pi launch argument '{arg}' is not supported."
            )));
        }

        return Err(CoreError::Invalid(
            "Pi launch arguments cannot include positional prompts.".into(),
        ));
    }

    if has_provider && !has_model {
        return Err(CoreError::Invalid(
            "Pi launch argument '--provider' requires '--model'.".into(),
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    fn err_message(items: &[&str]) -> String {
        match check(&strings(items)) {
            Err(CoreError::Invalid(msg)) => msg,
            other => panic!("expected Invalid for {items:?}, got {other:?}"),
        }
    }

    #[test]
    fn accepts_empty_and_valid_pi_launch_arguments() {
        let valid: &[&[&str]] = &[
            &[],
            &[
                "--provider",
                "openrouter",
                "--model",
                "deepseek/deepseek-v4",
                "--no-extensions",
                "--thinking=high",
            ],
            &[
                "--provider",
                "p",
                "--model",
                "m",
                "--offline",
                "--ext-flag",
                "v",
                "--bare=1",
            ],
            &["--model", "sonnet", "--provider=anthropic"],
            &["--model=sonnet", "--provider", "anthropic"],
            &["--account", "work"],
            &["--ext-flag", "--offline"],
            &["--ext-flag"],
            &["--offline=true"],
            &["--extension-custom", "value"],
            &[
                "--append-system-prompt",
                "extra",
                "-xt",
                "bash",
                "--models",
                "a,b",
                "-n",
                "session-name",
                "--name=other",
                "--prompt-template",
                "t",
                "--session-dir",
                "/tmp/s",
                "--skill",
                "review",
                "--system-prompt",
                "sys",
                "--theme",
                "dark",
                "--thinking",
                "medium",
                "-t",
                "read,write",
                "--tools=bash",
                "--tui-mode",
                "compact",
                "--use-theme",
                "light",
            ],
            &[
                "--no-approve",
                "-na",
                "--no-builtin-tools",
                "-nbt",
                "--no-context-files",
                "-nc",
                "--no-extensions",
                "-ne",
                "--no-mcp",
                "--no-prompt-templates",
                "-np",
                "--no-skills",
                "-ns",
                "--no-themes",
                "--no-tools",
                "-nt",
                "--offline",
                "--verbose",
            ],
        ];
        for args in valid {
            assert!(check(&strings(args)).is_ok(), "should accept {args:?}");
        }
    }

    #[test]
    fn refuses_all_reserved_arguments_and_equals_forms() {
        for flag in RESERVED_ARGS {
            let msg = err_message(&[flag]);
            assert!(msg.contains("controlled by Orbyn"), "{flag}: {msg}");
            if flag.starts_with("--") {
                let eq = format!("{flag}=value");
                let eq_msg = err_message(&[&eq]);
                assert!(eq_msg.contains("controlled by Orbyn"), "{eq}: {eq_msg}");
            }
        }
        assert!(err_message(&["--mode", "json"]).contains("'--mode'"));
        assert!(err_message(&["--session=abc"]).contains("'--session'"));
        assert!(err_message(&["--api-key", "secret"]).contains("'--api-key'"));
        assert!(err_message(&["--api-key=secret"]).contains("'--api-key'"));
    }

    #[test]
    fn refuses_extension_flags_in_all_forms() {
        for args in [
            vec!["--extension", "/tmp/ext.mjs"],
            vec!["-e", "/tmp/ext.mjs"],
            vec!["--extension=/tmp/ext.mjs"],
            vec!["-e=/tmp/ext.mjs"],
            vec!["--extension"],
            vec!["-e"],
            vec!["--offline", "--extension", "/tmp/ext.mjs"],
        ] {
            let msg = err_message(&args);
            assert!(msg.contains("controlled by Orbyn"), "{args:?}: {msg}");
        }
    }

    #[test]
    fn refuses_value_flags_missing_a_following_value() {
        for flag in ARGS_WITH_VALUES {
            let msg = err_message(&[flag]);
            assert!(msg.contains("requires a value"), "{flag}: {msg}");
        }
    }

    #[test]
    fn requires_model_whenever_provider_is_passed() {
        for args in [
            vec!["--provider", "openrouter"],
            vec!["--provider=openrouter"],
            vec!["--provider", "--model"],
        ] {
            let msg = err_message(&args);
            assert!(msg.contains("requires '--model'"), "{args:?}: {msg}");
        }
        assert!(check(&strings(&["--model", "sonnet"])).is_ok());
    }

    #[test]
    fn refuses_positional_prompts_double_dash_and_unsupported_short_flags() {
        for args in [
            vec!["--"],
            vec!["--", "hello"],
            vec!["hello"],
            vec!["@prompt.md"],
            vec!["=value"],
            vec![""],
            vec!["--offline", "hello"],
            vec!["--ext-flag", "v", "extra"],
            vec!["--ext-flag", "@file.txt"],
        ] {
            let msg = err_message(&args);
            assert!(msg.contains("positional prompts"), "{args:?}: {msg}");
        }

        for args in [
            vec!["-z"],
            vec!["-"],
            vec!["-c=1"],
            vec!["--ext-flag", "-a"],
            vec!["--ext-flag", "--mode", "json"],
        ] {
            assert!(check(&strings(&args)).is_err(), "{args:?} should fail");
        }
        assert!(err_message(&["-z"]).contains("not supported"));
    }

    #[test]
    fn treats_no_mcp_as_boolean_flag_without_consuming_next_argument() {
        assert!(check(&strings(&["--no-mcp"])).is_ok());
        assert!(check(&strings(&["--no-mcp", "--offline"])).is_ok());
        let msg = err_message(&["--no-mcp", "unexpected-positional"]);
        assert!(
            msg.contains("positional prompts"),
            "--no-mcp must not consume the following argument: {msg}"
        );
    }
}
