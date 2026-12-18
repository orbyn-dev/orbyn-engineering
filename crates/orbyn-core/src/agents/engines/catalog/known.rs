//! Engines Orbyn can run with nothing set up. Each is offered only when its program is
//! on this machine, and its own login stays its own: an agent that is not signed in
//! says so when it runs. Muse Code has no ACP mode, so only the engine host starts it.

use orbyn_contracts::{CustomEngine, EngineTier, PermissionMode};

use super::instances::LOCAL_ACP_DRIVER;
use crate::error::{CoreError, Result};

/// One CLI and how to reach it. `args` is its ACP mode; Muse Code has none and runs
/// only on the engine host.
pub struct KnownEngine {
    pub id: &'static str,
    pub name: &'static str,
    /// Tried in order. The first found is what runs.
    pub programs: &'static [&'static str],
    pub args: &'static [&'static str],
    /// Set for this process alone, to keep the agent asking before it acts.
    pub env: &'static [(&'static str, &'static str)],
    /// False for an agent that cannot ask before an edit, which rule 8 must label.
    pub asks: bool,
    /// Packages that install a different CLI under the same program name. A program
    /// whose resolved file lies inside one of these is not this engine.
    pub not_from: &'static [&'static str],
}

pub use super::bundled::is_bundled;

pub const KNOWN_ENGINES: &[KnownEngine] = &[
    KnownEngine {
        id: "antigravity",
        name: "Antigravity",
        programs: &["agy", "agy_acp_server", "agy_acp_server.par"],
        args: &[],
        env: &[],
        asks: true,
        not_from: &[],
    },
    KnownEngine {
        id: "cline",
        name: "Cline",
        programs: &["cline"],
        args: &["--acp"],
        env: &[],
        asks: true,
        not_from: &[],
    },
    KnownEngine {
        id: "commandcode",
        name: "Command Code",
        programs: &["command-code"],
        args: &["acp"],
        env: &[],
        asks: true,
        not_from: &[],
    },
    KnownEngine {
        id: "copilot",
        name: "GitHub Copilot",
        programs: &["copilot"],
        args: &["--no-auto-update", "--acp", "--stdio"],
        env: &[],
        asks: true,
        not_from: &[],
    },
    KnownEngine {
        id: "cursor",
        name: "Grok Build (Cursor)",
        programs: &["cursor-agent"],
        args: &["acp"],
        env: &[],
        asks: true,
        not_from: &[],
    },
    KnownEngine {
        id: "deepseek",
        name: "DeepSeek",
        // Logical names only: the bundled runtime in agents::deepseek is started
        // through its own Node executable, never through PATH or a global CLI.
        programs: &["dsh"],
        args: &["--profile", "acp"],
        // Safe baseline permission mode for read-only probes, `models_result`, `run_one_shot`,
        // and `sessions::perform` so an ambient `danger-full-access` never leaks.
        env: &[("DSH_PERMISSION_MODE", "workspace-write")],
        // DeepSeek Harness `PermissionPresetService` maps `workspace-write` (`workspace-write` + `ask`)
        // vs `danger-full-access` (`danger-full-access` + `never`); per-run `mode_env` selects the mode.
        asks: true,
        not_from: &[],
    },
    KnownEngine {
        id: "devin",
        name: "Devin",
        programs: &["devin"],
        args: &["acp"],
        env: &[],
        asks: true,
        not_from: &[],
    },
    KnownEngine {
        id: "droid",
        name: "Factory Droid",
        programs: &["droid"],
        args: &["exec", "--output-format", "acp"],
        env: &[],
        // UNVERIFIED command: T3 Code's registry data is fetched at run time, so its source has no Droid line; `exec --output-format acp` is from Factory's and Zed's guides, not in Factory's exec reference. A failed start shows. Its autonomy level is unobserved, so it stays labelled until a run shows it asks.
        asks: false,
        not_from: &[],
    },
    KnownEngine {
        id: "fx",
        name: "fx",
        programs: &["fx"],
        args: &["acp"],
        env: &[],
        // Plain `acp` starts in the mode fx saved, `auto` unless changed, which writes without asking. `--ask` is
        // its ask mode, where a write raised `session/request_permission` (fx 0.0.18). Every run states its
        // mode at launch (`mode_args`), so a saved `full-access` never leaks into a Supervised run.
        asks: true,
        // The `fx` JSON viewer from npm or Homebrew has the same name.
        not_from: &["node_modules/fx", "Cellar/fx"],
    },
    KnownEngine {
        id: "gemini",
        name: "Gemini",
        programs: &["gemini"],
        args: &["--acp"],
        env: &[],
        asks: true,
        not_from: &[],
    },
    KnownEngine {
        id: "glm",
        name: "GLM",
        programs: &["glm-acp-agent"],
        args: &[],
        env: &[],
        // UNVERIFIED command: the registry's `glm-acp-agent` (T3 knows the id, not the command) is the npm package of that name, for the Z.AI GLM Coding Plan. Whether it asks before an edit is unobserved.
        asks: false,
        not_from: &[],
    },
    KnownEngine {
        id: "grok",
        name: "Grok",
        programs: &["grok"],
        // Global flags go before `agent`. Stating the mode outranks a saved `yolo`.
        args: &[
            "--no-auto-update",
            "--permission-mode",
            "default",
            "agent",
            "stdio",
        ],
        env: &[],
        asks: true,
        // An unrelated npm CLI, with no ACP mode, also installs itself as `grok`.
        not_from: &["@vibe-kit/grok-cli"],
    },
    KnownEngine {
        id: "hermes",
        name: "Hermes Agent",
        programs: &["hermes"],
        args: &["acp"],
        env: &[],
        asks: true,
        not_from: &[],
    },
    KnownEngine {
        id: "kilo",
        name: "Kilo Code",
        programs: &["kilo"],
        args: &["acp"],
        env: &[("KILO_DISABLE_AUTOUPDATE", "true")],
        asks: true,
        not_from: &[],
    },
    KnownEngine {
        id: "kimi",
        name: "Kimi Code",
        programs: &["kimi"],
        args: &["acp"],
        env: &[],
        asks: true,
        not_from: &[],
    },
    KnownEngine {
        id: "kiro",
        name: "Kiro",
        programs: &["kiro-cli"],
        args: &["acp", "--agent-engine=v3", "--auth-method=cli"],
        env: &[],
        // Kiro starts a session in autopilot, which acts without asking, until a client turns it off; both Orbyn paths write its supervised value now (the ACP driver at session setup and on a later advert, the host family likewise). Although T3's recorded Kiro transcripts emit `session/request_permission` when `autopilot` is `off`, Kiro has not yet been verified on a real Orbyn install and Orbyn's safety/crew tests (`never_asks_tests.rs`, `unmanaged.rs`) require `asks: false` until verified end-to-end. The arguments are T3 Code's (packages/provider-kiro, commit 9168ca73d). `--auth-method=cli` keeps tokens inside Kiro; V3 is the engine T3 Code speaks.
        asks: false,
        not_from: &[],
    },
    KnownEngine {
        id: "mistral-vibe",
        name: "Mistral Vibe",
        programs: &["vibe-acp"],
        args: &[],
        env: &[],
        // UNVERIFIED command: `vibe-acp` is what Mistral's and Zed's guides name; installed with the `mistral-vibe` package next to `vibe`. Whether it asks before an edit is unobserved.
        asks: false,
        not_from: &[],
    },
    KnownEngine {
        id: "muse",
        name: "Muse Code",
        programs: &["muse"],
        args: &[],
        env: &[],
        asks: true,
        not_from: &[],
    },
    KnownEngine {
        id: "omp",
        name: "Oh My Pi",
        programs: &["omp"],
        args: &["acp"],
        env: &[],
        // UNVERIFIED command: `omp acp` is the subcommand the package ships; guides also show `--mode acp`. If the program rejects it the start fails and says so. Unobserved, so it stays labelled.
        asks: false,
        not_from: &[],
    },
    KnownEngine {
        id: "opencode",
        name: "OpenCode",
        programs: &["opencode"],
        args: &["acp"],
        // Its defaults allow edits. Inline settings outrank the person's own file.
        env: &[("OPENCODE_CONFIG_CONTENT", r#"{"permission":{"*":"ask"}}"#)],
        asks: true,
        not_from: &[],
    },
    KnownEngine {
        id: "pi",
        name: "Pi",
        // Pi speaks its own RPC (`pi --mode rpc`), not ACP, so only the engine host starts it (on by
        // default; `ORBYN_ENGINE_HOST_PI=0` or `=false` opts out). The person's own program; never bundled.
        programs: &["pi"],
        args: &[],
        env: &[],
        // Pi routes extension UI permission/question requests through Orbyn's host bridge.
        asks: true,
        not_from: &[],
    },
];

impl KnownEngine {
    /// The program to run: the first one found, or the first named so that a thread
    /// on an engine since removed fails with its proper name.
    fn program(&self) -> &'static str {
        self.programs
            .iter()
            .copied()
            .find(|program| self.found(program))
            .unwrap_or(self.programs[0])
    }

    pub fn is_installed(&self) -> bool {
        !is_bundled(self.id) && self.programs.iter().any(|program| self.found(program))
    }

    /// Found on this machine, and not another CLI that shares the name.
    fn found(&self, program: &str) -> bool {
        !is_bundled(self.id)
            && crate::host::process::resolve(program)
                .is_some_and(|command| !self.is_other(&command))
    }

    /// The same check against a given PATH, so a test never changes the process's own.
    #[cfg(test)]
    pub(crate) fn found_in(&self, search: &std::ffi::OsStr) -> bool {
        !is_bundled(self.id)
            && self.programs.iter().any(|program| {
                crate::host::process::resolve_in(program, search)
                    .is_some_and(|command| !self.is_other(&command))
            })
    }

    #[cfg(test)]
    pub(crate) fn program_in(&self, search: &std::ffi::OsStr) -> &'static str {
        self.programs
            .iter()
            .copied()
            .find(|program| {
                crate::host::process::resolve_in(program, search)
                    .is_some_and(|command| !self.is_other(&command))
            })
            .unwrap_or(self.programs[0])
    }

    pub(crate) fn is_other(&self, command: &crate::host::process::ResolvedCommand) -> bool {
        let mut files = vec![command.path.clone(), command.program.clone()];
        files.extend(command.prefix.iter().map(std::path::PathBuf::from));
        if let Ok(real) = std::fs::canonicalize(&command.path) {
            files.push(real);
        }
        files.iter().any(|file| inside_any(file, self.not_from))
    }

    /// Where a program of this engine's name was found that is another CLI, when no real
    /// one was: the file the person would otherwise expect Orbyn to start.
    pub fn refused(&self) -> Option<std::path::PathBuf> {
        if self.is_installed() {
            return None;
        }
        self.programs.iter().find_map(|program| {
            crate::host::process::resolve(program)
                .filter(|command| self.is_other(command))
                .map(|command| command.path)
        })
    }

    pub fn as_custom(&self) -> CustomEngine {
        self.as_custom_for(self.program())
    }

    pub(crate) fn as_custom_for(&self, program: &str) -> CustomEngine {
        let args = if self.id == "antigravity" && is_agy_cli(program) {
            vec!["acp".to_owned()]
        } else {
            self.args.iter().map(|arg| (*arg).to_owned()).collect()
        };
        CustomEngine {
            id: self.id.to_owned(),
            name: self.name.to_owned(),
            tier: EngineTier::Acp,
            target: program.to_owned(),
            args,
        }
    }
}

/// True for the Antigravity CLI executable (`agy` or managed `antigravity`),
/// false for the standalone `agy_acp_server` binary.
pub(crate) fn is_agy_cli(program: &str) -> bool {
    let program = program.trim();
    let base = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let base = base.to_ascii_lowercase();
    let stem = base
        .strip_suffix(".exe")
        .or_else(|| base.strip_suffix(".cmd"))
        .unwrap_or(&base);
    matches!(stem, "agy" | "antigravity")
}

/// True when `file` has the components of one of `packages` (an npm scope and name
/// such as `@scope/name`) in a row, on either platform's separators.
fn inside_any(file: &std::path::Path, packages: &[&str]) -> bool {
    let parts: Vec<String> = file
        .components()
        .map(|part| part.as_os_str().to_string_lossy().to_lowercase())
        .collect();
    packages.iter().any(|package| {
        let wanted: Vec<String> = package.split('/').map(str::to_lowercase).collect();
        parts
            .windows(wanted.len())
            .any(|window| window == wanted.as_slice())
    })
}

/// An agent whose effort is a launch flag rather than an ACP option: the thread's effort, when it is
/// one of `levels`, becomes `flag level` on that run's command line.
pub struct EffortLaunch {
    pub flag: &'static str,
    pub levels: &'static [&'static str],
}

/// Cline's `--thinking [none|low|medium|high|xhigh]`, from its npm README (cline 3.0.76). Without the flag
/// Cline keeps the level the person last chose, so no level here is the default. The real `cline` has not
/// been observed: the launch is proved with the fake agent only.
const CLINE_THINKING: EffortLaunch = EffortLaunch {
    flag: "--thinking",
    levels: &["none", "low", "medium", "high", "xhigh"],
};

/// Arguments an agent takes for the run's permission mode, when it chooses its mode on the command line. They
/// follow the engine's `args`. Stating the mode outranks the one the agent saved for itself.
pub fn mode_args(id: &str, mode: PermissionMode) -> &'static [&'static str] {
    match (id, mode) {
        // `fx acp --permission-mode <ask|auto|full-access>` and its shortcuts (https://fx.sh/docs/using-fx/acp).
        ("fx", PermissionMode::Supervised) => &["--ask"],
        ("fx", PermissionMode::Auto) => &["--auto"],
        ("fx", PermissionMode::FullAccess) => &["--full-access"],
        _ => &[],
    }
}

/// Environment variables an agent takes for the run's permission mode, overriding any ambient setting.
pub fn mode_env(id: &str, mode: PermissionMode) -> &'static [(&'static str, &'static str)] {
    match (id, mode) {
        ("deepseek", PermissionMode::FullAccess) => {
            &[("DSH_PERMISSION_MODE", "danger-full-access")]
        }
        ("deepseek", _) => &[("DSH_PERMISSION_MODE", "workspace-write")],
        _ => &[],
    }
}

pub fn npm_package(_id: &str) -> Option<&'static str> {
    None
}

/// DeepSeek ships with Orbyn; its repair is reinstalling Orbyn, never npm.
pub fn manual_hint(_id: &str) -> Option<&'static str> {
    None
}

pub fn effort_launch(id: &str) -> Option<&'static EffortLaunch> {
    (id == "cline").then_some(&CLINE_THINKING)
}

pub fn known_engine(id: &str) -> Option<&'static KnownEngine> {
    KNOWN_ENGINES
        .iter()
        .find(|engine| engine.id == id || (id == "grok-build" && engine.id == "cursor"))
}

/// A lowercase id from a name: runs of anything but letters and digits become one `-`.
pub fn slug(name: &str) -> String {
    let text: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    text.split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

/// Fills in a missing id from the name, then refuses an engine that is incomplete,
/// uses a reserved id, claims a built-in tier or has an AG-UI target that is not a URL.
pub fn prepare_custom_engine(engine: &mut CustomEngine) -> Result<()> {
    if engine.id.is_empty() {
        engine.id = slug(&engine.name);
    }
    if engine.id.is_empty() || engine.name.trim().is_empty() || engine.target.trim().is_empty() {
        return Err(CoreError::Invalid(
            "Name the engine and give its command or URL.".into(),
        ));
    }
    if engine.id == LOCAL_ACP_DRIVER {
        return Err(CoreError::Invalid(
            "That engine id is reserved for local ACP instances.".into(),
        ));
    }
    if matches!(engine.id.as_str(), "claude" | "codex")
        || is_bundled(&engine.id)
        || engine.tier == EngineTier::Native
    {
        return Err(CoreError::Invalid("That engine is built in.".into()));
    }
    if engine.id == "pi" {
        super::pi_args::check(&engine.args)?;
    }
    if engine.tier == EngineTier::Agui
        && !(engine.target.starts_with("http://") || engine.target.starts_with("https://"))
    {
        return Err(CoreError::Invalid(
            "An AG-UI engine needs an http or https URL.".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_none_takes_a_built_in_name() {
        for engine in KNOWN_ENGINES {
            let same = KNOWN_ENGINES.iter().filter(|e| e.id == engine.id).count();
            assert_eq!(same, 1, "{}", engine.id);
            assert!(!matches!(engine.id, "claude" | "codex"));
            assert!(!engine.programs.is_empty());
        }
    }

    #[test]
    fn each_launch_is_only_what_the_table_says() {
        let copilot = known_engine("copilot").unwrap().as_custom();
        assert_eq!(copilot.tier, EngineTier::Acp);
        assert_eq!(copilot.args, ["--no-auto-update", "--acp", "--stdio"]);
        assert_eq!(known_engine("cursor").unwrap().programs, ["cursor-agent"]);
        assert!(known_engine("nothing").is_none());
    }

    #[test]
    fn a_muse_program_on_path_is_the_muse_engine() {
        let dir = crate::testing::TempDir::new();
        let program = dir
            .path()
            .join(if cfg!(windows) { "muse.exe" } else { "muse" });
        std::fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let search = std::env::join_paths([dir.path()]).unwrap();
        let muse = known_engine("muse").unwrap();
        assert_eq!(muse.programs, ["muse"]);
        assert!(muse.args.is_empty(), "the host family runs `muse serve`");
        assert!(muse.asks);
        assert!(muse.found_in(&search));
    }

    #[test]
    fn the_acp_agents_added_for_the_host_launch_as_their_own_docs_say() {
        let launch = |id: &str| {
            let engine = known_engine(id).unwrap();
            (engine.programs.to_vec(), engine.args.to_vec())
        };
        assert_eq!(
            launch("kiro"),
            (
                vec!["kiro-cli"],
                vec!["acp", "--agent-engine=v3", "--auth-method=cli"]
            )
        );
        assert_eq!(
            launch("droid"),
            (vec!["droid"], vec!["exec", "--output-format", "acp"])
        );
        assert_eq!(launch("omp"), (vec!["omp"], vec!["acp"]));
        assert_eq!(
            launch("mistral-vibe"),
            (vec!["vibe-acp"], Vec::<&str>::new())
        );
        assert_eq!(launch("glm"), (vec!["glm-acp-agent"], Vec::<&str>::new()));
        assert_eq!(launch("kimi"), (vec!["kimi"], vec!["acp"]));
        for id in ["kiro", "droid", "omp", "mistral-vibe", "glm", "kimi"] {
            assert_eq!(known_engine(id).unwrap().as_custom().tier, EngineTier::Acp);
        }
    }

    #[test]
    fn a_same_named_cli_from_another_package_is_not_the_engine() {
        let other = std::path::Path::new("lib")
            .join("node_modules")
            .join("@vibe-kit")
            .join("grok-cli")
            .join("dist")
            .join("index.js");
        let grok = known_engine("grok").unwrap();
        assert!(inside_any(&other, grok.not_from));
        let real = std::path::Path::new("bin").join("grok");
        assert!(!inside_any(&real, grok.not_from));
        let near = std::path::Path::new("node_modules")
            .join("@vibe-kit")
            .join("grok-cli-fork");
        assert!(!inside_any(&near, grok.not_from));
        let unix =
            std::path::Path::new("/usr/local/lib/node_modules/@vibe-kit/grok-cli/dist/index.js");
        assert!(inside_any(unix, grok.not_from));
        let fx = known_engine("fx").unwrap();
        let viewer = std::path::Path::new("/opt/homebrew/Cellar/fx/39.1.0/bin/fx");
        assert!(inside_any(viewer, fx.not_from));
        let npm = std::path::Path::new("C:\\npm\\node_modules\\fx\\index.js");
        assert_eq!(inside_any(npm, fx.not_from), cfg!(windows));
        let agent = std::path::Path::new("/Users/me/.fx/bin/fx");
        assert!(!inside_any(agent, fx.not_from));
    }

    #[test]
    fn fx_asks_and_states_its_mode_at_launch() {
        let fx = known_engine("fx").unwrap();
        assert!(fx.asks, "fx acp --ask raised session/request_permission");
        assert_eq!(fx.args, ["acp"]);
        assert_eq!(mode_args("fx", PermissionMode::Supervised), ["--ask"]);
        assert_eq!(mode_args("fx", PermissionMode::Auto), ["--auto"]);
        assert_eq!(
            mode_args("fx", PermissionMode::FullAccess),
            ["--full-access"]
        );
        assert!(mode_args("fx", PermissionMode::AutoEdits).is_empty());
        assert!(mode_args("kimi", PermissionMode::Supervised).is_empty());
    }

    #[test]
    fn only_the_engines_that_may_not_ask_are_marked() {
        let silent: Vec<_> = KNOWN_ENGINES
            .iter()
            .filter(|e| !e.asks)
            .map(|e| e.id)
            .collect();
        assert_eq!(silent, ["droid", "glm", "kiro", "mistral-vibe", "omp"]);
    }

    #[test]
    fn deepseek_asks_and_states_its_permission_mode_env_at_launch() {
        let deepseek = known_engine("deepseek").unwrap();
        assert!(deepseek.asks);
        assert_eq!(deepseek.programs, ["dsh"]);
        assert_eq!(deepseek.args, ["--profile", "acp"]);
        assert_eq!(deepseek.env, [("DSH_PERMISSION_MODE", "workspace-write")]);
        for mode in [
            PermissionMode::Supervised,
            PermissionMode::AutoEdits,
            PermissionMode::Auto,
            PermissionMode::NoApprovals,
        ] {
            assert_eq!(
                mode_env("deepseek", mode),
                [("DSH_PERMISSION_MODE", "workspace-write")],
                "{mode:?}"
            );
        }
        assert_eq!(
            mode_env("deepseek", PermissionMode::FullAccess),
            [("DSH_PERMISSION_MODE", "danger-full-access")]
        );
        assert!(mode_env("fx", PermissionMode::FullAccess).is_empty());
        // No npm package, installer or manual npm hint: DeepSeek ships inside Orbyn.
        assert!(npm_package("deepseek").is_none());
        assert!(npm_package("fx").is_none());
        assert!(manual_hint("deepseek").is_none());
        assert!(manual_hint("fx").is_none());
    }

    #[test]
    fn antigravity_uses_acp_subcommand_for_agy_cli_and_empty_args_for_server() {
        let agy_engine = known_engine("antigravity").unwrap();
        assert_eq!(
            agy_engine.programs,
            ["agy", "agy_acp_server", "agy_acp_server.par"]
        );
        assert!(agy_engine.asks);

        for cli in ["agy", "AGY.EXE", "agy.cmd", "C:\\Antigravity\\agy.exe"] {
            let custom = agy_engine.as_custom_for(cli);
            assert_eq!(custom.target, cli);
            assert_eq!(custom.args, ["acp"], "{cli}");
        }
        for server in ["agy_acp_server", "agy_acp_server.par"] {
            let custom = agy_engine.as_custom_for(server);
            assert_eq!(custom.target, server);
            assert!(custom.args.is_empty(), "{server}");
        }

        let dir = crate::testing::TempDir::new();
        let server_bin = dir.path().join(if cfg!(windows) {
            "agy_acp_server.exe"
        } else {
            "agy_acp_server"
        });
        std::fs::copy(std::env::current_exe().unwrap(), &server_bin).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&server_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let search = std::env::join_paths([dir.path()]).unwrap();
        let selected = agy_engine.program_in(&search);
        assert_eq!(selected, "agy_acp_server");
        assert!(agy_engine.as_custom_for(selected).args.is_empty());

        let agy_bin = dir
            .path()
            .join(if cfg!(windows) { "agy.exe" } else { "agy" });
        std::fs::copy(std::env::current_exe().unwrap(), &agy_bin).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&agy_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let selected = agy_engine.program_in(&search);
        assert_eq!(selected, "agy");
        assert_eq!(agy_engine.as_custom_for(selected).args, ["acp"]);
    }

    #[test]
    fn grok_keeps_its_distinct_name_and_exclusion() {
        let grok = known_engine("grok").unwrap();
        assert_eq!(grok.name, "Grok");
        assert_eq!(grok.not_from, ["@vibe-kit/grok-cli"]);
        let cursor = known_engine("cursor").unwrap();
        assert_eq!(cursor.name, "Grok Build (Cursor)");
        assert_eq!(known_engine("grok-build").unwrap().id, "cursor");
        assert_ne!(cursor.name, grok.name);
    }
}

#[cfg(test)]
mod custom_engine_tests {
    use super::*;

    fn engine(id: &str, name: &str, tier: EngineTier, target: &str) -> CustomEngine {
        CustomEngine {
            id: id.into(),
            name: name.into(),
            tier,
            target: target.into(),
            args: Vec::new(),
        }
    }

    fn message(result: Result<()>) -> String {
        match result {
            Err(CoreError::Invalid(message)) => message,
            other => panic!("expected an invalid-input error, got {other:?}"),
        }
    }

    #[test]
    fn slug_joins_words_and_drops_edges() {
        assert_eq!(slug("My  Agent_2!"), "my-agent-2");
        assert_eq!(slug("--Already-slugged--"), "already-slugged");
        assert_eq!(slug("!!!"), "");
    }

    #[test]
    fn a_missing_id_comes_from_the_name() {
        let mut named = engine("", "Open Code", EngineTier::Acp, "opencode acp");
        prepare_custom_engine(&mut named).unwrap();
        assert_eq!(named.id, "open-code");
        let mut kept = engine("mine", "Open Code", EngineTier::Acp, "opencode acp");
        prepare_custom_engine(&mut kept).unwrap();
        assert_eq!(kept.id, "mine");
    }

    #[test]
    fn an_incomplete_engine_is_refused() {
        for (id, name, target) in [("", "!!!", "x"), ("a", "  ", "x"), ("a", "A", " ")] {
            let mut incomplete = engine(id, name, EngineTier::Acp, target);
            assert_eq!(
                message(prepare_custom_engine(&mut incomplete)),
                "Name the engine and give its command or URL."
            );
        }
    }

    #[test]
    fn reserved_and_built_in_ids_are_refused() {
        let mut reserved = engine(LOCAL_ACP_DRIVER, "A", EngineTier::Acp, "x");
        assert_eq!(
            message(prepare_custom_engine(&mut reserved)),
            "That engine id is reserved for local ACP instances."
        );
        for id in ["claude", "codex", "deepseek"] {
            let mut built_in = engine(id, "A", EngineTier::Acp, "x");
            assert_eq!(
                message(prepare_custom_engine(&mut built_in)),
                "That engine is built in."
            );
        }
        let mut native = engine("mine", "A", EngineTier::Native, "x");
        assert_eq!(
            message(prepare_custom_engine(&mut native)),
            "That engine is built in."
        );
    }

    #[test]
    fn an_agui_engine_needs_a_url() {
        let mut bad = engine("a", "A", EngineTier::Agui, "agent --serve");
        assert_eq!(
            message(prepare_custom_engine(&mut bad)),
            "An AG-UI engine needs an http or https URL."
        );
        for target in ["http://localhost:1", "https://example.test/agent"] {
            let mut good = engine("a", "A", EngineTier::Agui, target);
            prepare_custom_engine(&mut good).unwrap();
        }
    }

    #[test]
    fn a_custom_pi_engine_validates_launch_arguments() {
        let mut bad = engine("pi", "Pi", EngineTier::Acp, "pi");
        bad.args = vec!["--mode".into(), "json".into()];
        assert!(message(prepare_custom_engine(&mut bad)).contains("controlled by Orbyn"));

        let mut ext = engine("pi", "Pi", EngineTier::Acp, "pi");
        ext.args = vec!["-e".into(), "/tmp/ext.mjs".into()];
        assert!(message(prepare_custom_engine(&mut ext)).contains("controlled by Orbyn"));

        let mut good = engine("pi", "Pi", EngineTier::Acp, "pi");
        good.args = vec!["--account".into(), "work".into(), "--no-extensions".into()];
        prepare_custom_engine(&mut good).unwrap();
    }
}
