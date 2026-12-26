use std::process::Command;

/// Keep workstation settings out of service starts and restarts. A case can
/// deliberately opt back in through its defaults or explicit environment.
pub fn configure(command: &mut Command, defaults: &[(&str, &str)], env: &[(String, String)]) {
    for name in [
        "BROWSER",
        "ORBYN_KERNEL_READS",
        "ORBYN_KERNEL_CONTEXT",
        "ORBYN_KERNEL_DRIVERS",
        "ORBYN_KERNEL_PROVIDERS",
        "CLAUDECODE",
        "ORBYN_CLAUDE_TASK_TOOLS",
        "CLAUDE_CODE_ENABLE_TODO_TOOLS",
        "GIT_AUTHOR_NAME",
        "GIT_AUTHOR_EMAIL",
        "GIT_COMMITTER_NAME",
        "GIT_COMMITTER_EMAIL",
    ] {
        command.env_remove(name);
    }
    if !env.iter().any(|(key, _)| key == "ORBYN_TEST_FAST_SQLITE") {
        command.env("ORBYN_TEST_FAST_SQLITE", "1");
    }
    for (key, value) in defaults {
        command.env(key, value);
    }
    for (key, value) in env {
        command.env(key, value);
    }
}
