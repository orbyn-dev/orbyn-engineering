//! Official non-interactive install commands for missing engines.

/// Engine ids that have an official automated install plan on at least one platform.
pub const INSTALLABLE_IDS: &[&str] = &[
    "claude",
    "codex",
    "antigravity",
    "opencode",
    "kiro",
    "pi",
    "fx",
    "cursor",
    "gemini",
    "deepseek",
];

/// A non-interactive command to install a missing engine on this platform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallPlan {
    pub program: String,
    pub args: Vec<String>,
    pub display_command: String,
    pub lock_key: String,
}

fn posix_shell(id: &str, script: &str) -> InstallPlan {
    InstallPlan {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
        display_command: script.into(),
        lock_key: format!("install:{id}"),
    }
}

fn windows_powershell(id: &str, command: &str) -> InstallPlan {
    InstallPlan {
        program: "powershell.exe".into(),
        args: [
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            command,
        ]
        .into_iter()
        .map(str::to_owned)
        .collect(),
        display_command: command.into(),
        lock_key: format!("install:{id}"),
    }
}

fn npm_global(args: &[&str]) -> InstallPlan {
    InstallPlan {
        program: "npm".into(),
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        display_command: format!("npm {}", args.join(" ")),
        lock_key: "npm".into(),
    }
}

/// Official install command for `id` on the requested OS family (`windows` vs POSIX).
pub fn install_plan_for(id: &str, windows: bool) -> Option<InstallPlan> {
    match (id, windows) {
        ("claude", false) => Some(posix_shell(
            "claude",
            "curl -fsSL https://claude.ai/install.sh | bash",
        )),
        ("claude", true) => Some(windows_powershell(
            "claude",
            "irm https://claude.ai/install.ps1 | iex",
        )),
        ("codex", false) => Some(posix_shell(
            "codex",
            "curl -fsSL https://chatgpt.com/codex/install.sh | CODEX_NON_INTERACTIVE=1 sh",
        )),
        ("codex", true) => Some(windows_powershell(
            "codex",
            "$env:CODEX_NON_INTERACTIVE='1'; irm https://chatgpt.com/codex/install.ps1 | iex",
        )),
        ("antigravity", false) => Some(posix_shell(
            "antigravity",
            "curl -fsSL https://antigravity.google/cli/install.sh | bash",
        )),
        ("antigravity", true) => Some(windows_powershell(
            "antigravity",
            "irm https://antigravity.google/cli/install.ps1 | iex",
        )),
        ("opencode", false) => Some(posix_shell(
            "opencode",
            "curl -fsSL https://opencode.ai/install | bash",
        )),
        ("opencode", true) => Some(npm_global(&["install", "-g", "@opencode/cli"])),
        ("kiro", false) => Some(posix_shell(
            "kiro",
            "curl -fsSL https://cli.kiro.dev/install | bash",
        )),
        ("kiro", true) => Some(windows_powershell(
            "kiro",
            "irm 'https://cli.kiro.dev/install.ps1' | iex",
        )),
        ("pi", _) => Some(npm_global(&[
            "install",
            "-g",
            "--ignore-scripts",
            "@earendil-works/pi-coding-agent",
        ])),
        ("fx", false) => Some(posix_shell(
            "fx",
            "curl -fsSL https://fx.sh/setup.sh | bash",
        )),
        ("cursor", false) => Some(posix_shell(
            "cursor",
            "curl -fsSL https://cursor.com/install | bash",
        )),
        ("gemini", _) => Some(npm_global(&[
            "install",
            "-g",
            "--ignore-scripts",
            "@google/gemini-cli",
        ])),
        ("deepseek", _) => Some(npm_global(&[
            "install",
            "-g",
            "--ignore-scripts",
            "@deepseek-ai/dsh",
        ])),
        _ => None,
    }
}

/// Official install command for `id` on the current platform.
pub fn install_plan(id: &str) -> Option<InstallPlan> {
    install_plan_for(id, cfg!(windows))
}

/// Human-readable install command shown to the user and recorded in outcomes.
pub fn install_command(id: &str) -> Option<String> {
    install_plan(id).map(|plan| plan.display_command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posix_install_plans_match_official_commands() {
        let cases = [
            (
                "claude",
                "/bin/sh",
                "curl -fsSL https://claude.ai/install.sh | bash",
            ),
            (
                "codex",
                "/bin/sh",
                "curl -fsSL https://chatgpt.com/codex/install.sh | CODEX_NON_INTERACTIVE=1 sh",
            ),
            (
                "antigravity",
                "/bin/sh",
                "curl -fsSL https://antigravity.google/cli/install.sh | bash",
            ),
            (
                "opencode",
                "/bin/sh",
                "curl -fsSL https://opencode.ai/install | bash",
            ),
            (
                "kiro",
                "/bin/sh",
                "curl -fsSL https://cli.kiro.dev/install | bash",
            ),
            (
                "pi",
                "npm",
                "npm install -g --ignore-scripts @earendil-works/pi-coding-agent",
            ),
            ("fx", "/bin/sh", "curl -fsSL https://fx.sh/setup.sh | bash"),
            (
                "cursor",
                "/bin/sh",
                "curl -fsSL https://cursor.com/install | bash",
            ),
            (
                "gemini",
                "npm",
                "npm install -g --ignore-scripts @google/gemini-cli",
            ),
            (
                "deepseek",
                "npm",
                "npm install -g --ignore-scripts @deepseek-ai/dsh",
            ),
        ];
        for (id, program, display) in cases {
            let plan =
                install_plan_for(id, false).unwrap_or_else(|| panic!("missing plan for {id}"));
            assert_eq!(plan.program, program, "{id}");
            assert_eq!(plan.display_command, display, "{id}");
            if program == "/bin/sh" {
                assert_eq!(plan.args, ["-c", display], "{id}");
            }
        }
    }

    #[test]
    fn windows_install_plans_match_official_commands() {
        let powershell = [
            ("claude", "irm https://claude.ai/install.ps1 | iex"),
            (
                "codex",
                "$env:CODEX_NON_INTERACTIVE='1'; irm https://chatgpt.com/codex/install.ps1 | iex",
            ),
            (
                "antigravity",
                "irm https://antigravity.google/cli/install.ps1 | iex",
            ),
            ("kiro", "irm 'https://cli.kiro.dev/install.ps1' | iex"),
        ];
        for (id, display) in powershell {
            let plan = install_plan_for(id, true)
                .unwrap_or_else(|| panic!("missing Windows plan for {id}"));
            assert_eq!(plan.program, "powershell.exe", "{id}");
            assert_eq!(plan.display_command, display, "{id}");
            assert_eq!(
                plan.args,
                [
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-Command",
                    display,
                ],
                "{id}"
            );
        }

        let opencode = install_plan_for("opencode", true).unwrap();
        assert_eq!(opencode.program, "npm");
        assert_eq!(opencode.args, ["install", "-g", "@opencode/cli"]);
        assert_eq!(opencode.display_command, "npm install -g @opencode/cli");

        let pi = install_plan_for("pi", true).unwrap();
        assert_eq!(pi.program, "npm");
        assert_eq!(
            pi.args,
            [
                "install",
                "-g",
                "--ignore-scripts",
                "@earendil-works/pi-coding-agent"
            ]
        );
        assert_eq!(
            pi.display_command,
            "npm install -g --ignore-scripts @earendil-works/pi-coding-agent"
        );

        let gemini = install_plan_for("gemini", true).unwrap();
        assert_eq!(gemini.program, "npm");
        assert_eq!(
            gemini.args,
            ["install", "-g", "--ignore-scripts", "@google/gemini-cli"]
        );
        assert_eq!(
            gemini.display_command,
            "npm install -g --ignore-scripts @google/gemini-cli"
        );

        let deepseek = install_plan_for("deepseek", true).unwrap();
        assert_eq!(deepseek.program, "npm");
        assert_eq!(
            deepseek.args,
            ["install", "-g", "--ignore-scripts", "@deepseek-ai/dsh"]
        );
        assert_eq!(
            deepseek.display_command,
            "npm install -g --ignore-scripts @deepseek-ai/dsh"
        );

        assert!(install_plan_for("fx", true).is_none());
        assert!(install_plan_for("cursor", true).is_none());
    }

    #[test]
    fn deepseek_has_external_install_plan() {
        for windows in [false, true] {
            let plan = install_plan_for("deepseek", windows).expect("deepseek install plan");
            assert_eq!(plan.program, "npm");
            assert_eq!(
                plan.display_command,
                "npm install -g --ignore-scripts @deepseek-ai/dsh"
            );
        }
        assert!(INSTALLABLE_IDS.contains(&"deepseek"));
        assert!(install_command("deepseek").is_some());
    }

    #[test]
    fn unsupported_engines_have_no_install_plan() {
        for windows in [false, true] {
            for id in ["grok", "muse", "cline", "unknown"] {
                assert!(
                    install_plan_for(id, windows).is_none(),
                    "{id} windows={windows}"
                );
            }
        }
    }
}
