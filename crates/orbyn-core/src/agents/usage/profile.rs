//! Which launch profile owns this process, and the history folder it may read.
//!
//! A person's own profile is not enough to decide the answer: a build can inherit another
//! launcher's environment, and the packaged smoke harness deliberately relocates every
//! profile path beneath its sandbox. Only a launch that declares the profile reads the
//! paths that profile relocated; anything else reads the person's own home (#1105).

use std::path::{Path, PathBuf};

use super::Engine;

/// The launch profile that owns this process. The packaged smoke harness declares
/// [`PROFILE_ENV`] for the app it starts; every other launch is a person's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HistoryProfile {
    Personal,
    Smoke,
}

/// What a launcher sets to declare the profile it starts: `smoke`, and nothing else.
pub(crate) const PROFILE_ENV: &str = "ORBYN_LAUNCH_PROFILE";
/// The sandbox root the smoke harness declares for the profile it hands out.
pub(crate) const SANDBOX_ENV: &str = "ORBYN_SMOKE_SANDBOX";

impl HistoryProfile {
    fn declared(value: Option<&std::ffi::OsStr>) -> Self {
        match value.and_then(std::ffi::OsStr::to_str) {
            Some("smoke") => Self::Smoke,
            _ => Self::Personal,
        }
    }

    fn current() -> Self {
        Self::declared(std::env::var_os(PROFILE_ENV).as_deref())
    }
}

/// The environment one history root is resolved from, so both launch profiles are
/// verifiable without changing this process's own variables.
pub(crate) struct HistoryEnv {
    pub(crate) profile: HistoryProfile,
    pub(crate) sandbox: Option<PathBuf>,
    pub(crate) claude_config_dir: Option<PathBuf>,
    pub(crate) codex_home: Option<PathBuf>,
    pub(crate) pi_agent_dir: Option<PathBuf>,
    pub(crate) antigravity_data_dir: Option<String>,
    pub(crate) pi_session_dir: Option<PathBuf>,
    pub(crate) xdg_data_home: Option<PathBuf>,
    pub(crate) home: Option<PathBuf>,
    pub(crate) account_home: Option<PathBuf>,
}

impl HistoryEnv {
    pub(super) fn from_process() -> Self {
        let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
        Self {
            profile: HistoryProfile::current(),
            sandbox: var(SANDBOX_ENV),
            claude_config_dir: var("CLAUDE_CONFIG_DIR"),
            codex_home: var("CODEX_HOME"),
            pi_agent_dir: var("PI_CODING_AGENT_DIR"),
            antigravity_data_dir: std::env::var("ANTIGRAVITY_DATA_DIR").ok(),
            pi_session_dir: var("PI_CODING_AGENT_SESSION_DIR"),
            xdg_data_home: var("XDG_DATA_HOME"),
            home: crate::util::home_dir(),
            account_home: crate::util::account_home(),
        }
    }

    /// One engine's history folder, resolved for the profile that owns this process.
    fn root(&self, engine: Engine) -> Option<PathBuf> {
        match engine {
            Engine::Claude => self
                .base(self.claude_config_dir.as_deref(), ".claude")
                .map(|root| root.join("projects")),
            Engine::Codex => self
                .base(self.codex_home.as_deref(), ".codex")
                .map(|root| root.join("sessions")),
            // Muse resolves its own home when it starts, and no Muse driver is here to
            // ask. Its recorded logs sit under the XDG data directory
            // (`~/.local/share/muse/sessions/2026/10/11/<session>/session.jsonl`).
            Engine::Muse => self
                .base(self.xdg_data_home.as_deref(), ".local/share")
                .map(|root| root.join("muse").join("sessions")),
            Engine::Pi => self.pi_root(),
            Engine::Opencode => self
                .base(self.xdg_data_home.as_deref(), ".local/share")
                .map(|root| root.join("opencode")),
            Engine::Antigravity => self
                .base(None, ".gemini")
                .map(|root| root.join("antigravity")),
        }
    }

    /// Pi's session folder: `PI_CODING_AGENT_SESSION_DIR`, else `sessionDir` from
    /// `<PI_CODING_AGENT_DIR>/settings.json` when absolute, else `<PI_CODING_AGENT_DIR>/sessions`
    /// (with the agent folder defaulting to `~/.pi/agent`).
    fn pi_root(&self) -> Option<PathBuf> {
        let home = self.own_home();
        if let Some(raw) = self.pi_session_dir.as_deref() {
            let expanded = expand_home_path(raw, home.as_deref());
            if expanded.is_absolute() && self.owns(&expanded) {
                return Some(expanded);
            }
        }
        let agent_dir = self.base(self.pi_agent_dir.as_deref(), ".pi/agent")?;
        if let Some(configured) = pi_settings_session_dir(&agent_dir, home.as_deref())
            && self.owns(&configured)
        {
            return Some(configured);
        }
        Some(agent_dir.join("sessions"))
    }

    /// All Pi session folders to scan: an explicit `--session-dir` from configured launch args
    /// (when absolute and owned by this profile) plus Pi's own session directory.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn pi_roots(&self, launch_args: &[String]) -> Vec<PathBuf> {
        let home = self.own_home();
        let mut roots = Vec::new();
        if let Some(dir) = pi_launch_session_dir(launch_args, home.as_deref())
            && self.owns(&dir)
        {
            roots.push(dir);
        }
        if let Some(dir) = self.pi_root()
            && !roots.contains(&dir)
        {
            roots.push(dir);
        }
        roots
    }

    /// The folder an engine keeps under its own profile: the variable that names it,
    /// but only while that path is this launch's own, else the person's own home.
    fn base(&self, named: Option<&Path>, under_home: &str) -> Option<PathBuf> {
        if let Some(named) = named.filter(|named| self.owns(named)) {
            return Some(named.to_path_buf());
        }
        self.own_home().map(|home| home.join(under_home))
    }

    /// Whether a relocated path is this launch's own. The smoke profile owns its
    /// sandbox; a personal launch owns nothing inside a sandbox it did not declare, so a
    /// harness profile inherited from a launcher never becomes the person's history.
    pub(super) fn owns(&self, path: &Path) -> bool {
        self.profile == HistoryProfile::Smoke
            || self
                .sandbox
                .as_deref()
                .is_none_or(|sandbox| !path.starts_with(sandbox))
    }

    /// The home this launch reads: the declared sandbox for the smoke profile; for a
    /// person, the home the environment names while it is this launch's own, else the
    /// account's own home from the user database.
    pub(super) fn own_home(&self) -> Option<PathBuf> {
        if self.profile == HistoryProfile::Smoke {
            return self.home.clone();
        }
        match self.home.clone().filter(|home| self.owns(home)) {
            Some(home) => Some(home),
            // The inherited home is the harness's, so nothing in it is this launch's to
            // read. Without an account home the root is unknown rather than the sandbox.
            None => self.account_home.clone(),
        }
    }
}

/// Expands a leading `~` or `~/` against `home`.
fn expand_home_path(path: &Path, home: Option<&Path>) -> PathBuf {
    let Some(raw) = path.to_str() else {
        return path.to_path_buf();
    };
    let trimmed = raw.trim();
    let Some(home) = home else {
        return PathBuf::from(trimmed);
    };
    if trimmed == "~" {
        return home.to_path_buf();
    }
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
    {
        return home.join(rest);
    }
    PathBuf::from(trimmed)
}

/// Reads an absolute `sessionDir` override from `<agent_dir>/settings.json`, matching Pi's lookup.
fn pi_settings_session_dir(agent_dir: &Path, home: Option<&Path>) -> Option<PathBuf> {
    let raw = std::fs::read_to_string(agent_dir.join("settings.json")).ok()?;
    let parsed: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let configured = parsed
        .get("sessionDir")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())?;
    let expanded = expand_home_path(Path::new(configured), home);
    expanded.is_absolute().then_some(expanded)
}

/// Extracts the last `--session-dir` value from configured Pi launch args, expanding `~`.
pub(crate) fn pi_launch_session_dir(args: &[String], home: Option<&Path>) -> Option<PathBuf> {
    let mut found: Option<&str> = None;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if let Some(value) = arg.strip_prefix("--session-dir=") {
            if !value.trim().is_empty() {
                found = Some(value);
            }
            i += 1;
            continue;
        }
        if arg == "--session-dir" {
            if let Some(value) = args.get(i + 1).map(String::as_str)
                && !value.trim().is_empty()
            {
                found = Some(value);
            }
            i += 2;
            continue;
        }
        i += 1;
    }
    let expanded = expand_home_path(Path::new(found?), home);
    expanded.is_absolute().then_some(expanded)
}

pub(crate) fn history_root(engine: Engine) -> Option<PathBuf> {
    HistoryEnv::from_process().root(engine)
}

/// Where Pi keeps its sessions, resolved for the profile that owns this process.
pub(crate) fn pi_history_root() -> Option<PathBuf> {
    HistoryEnv::from_process().pi_root()
}

/// The home this launch reads history under, for naming a folder the way the person writes it.
pub(crate) fn history_home() -> Option<PathBuf> {
    HistoryEnv::from_process().own_home()
}

/// A folder as shown to the person: `~/.claude/projects` under their home, the absolute path
/// anywhere else (a relocated config folder, a missing home).
pub(crate) fn display_path(path: &Path, home: Option<&Path>) -> String {
    // A relative override (`CLAUDE_CONFIG_DIR=history`) is read from the working folder; name it by where it is.
    let absolute;
    let path = if path.is_relative() {
        match std::env::current_dir() {
            Ok(cwd) => {
                absolute = cwd.join(path);
                absolute.as_path()
            }
            Err(_) => path,
        }
    } else {
        path
    };
    let Some(rest) = home.and_then(|home| path.strip_prefix(home).ok()) else {
        return path.to_string_lossy().into_owned();
    };
    let mut shown = String::from("~");
    for part in rest.components() {
        shown.push('/');
        shown.push_str(&part.as_os_str().to_string_lossy());
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An environment a smoke launcher handed out, inherited by another launch: every
    /// profile path sits inside the sandbox and the real account is elsewhere.
    fn inherited_smoke_env() -> HistoryEnv {
        let sandbox = PathBuf::from("/smoke/root");
        let home = sandbox.join("home");
        HistoryEnv {
            profile: HistoryProfile::Personal,
            sandbox: Some(sandbox),
            claude_config_dir: Some(home.join(".claude")),
            codex_home: Some(home.join(".codex")),
            pi_agent_dir: Some(home.join(".pi").join("agent")),
            antigravity_data_dir: None,
            pi_session_dir: None,
            xdg_data_home: Some(home.join(".local").join("share")),
            home: Some(home),
            account_home: Some(PathBuf::from("/people/ana")),
        }
    }

    /// A folder that is absolute on this host. A POSIX literal like `/people/ana` carries no drive,
    /// so Windows reads it as relative and [`display_path`] resolves it against the working folder.
    fn absolute(parts: &[&str]) -> PathBuf {
        let mut path = PathBuf::from(if cfg!(windows) { r"C:\" } else { "/" });
        for part in parts {
            path.push(part);
        }
        path
    }

    fn engines() -> [(&'static str, Engine); 6] {
        [
            ("Claude", Engine::Claude),
            ("Codex", Engine::Codex),
            ("Muse", Engine::Muse),
            ("Pi", Engine::Pi),
            ("Opencode", Engine::Opencode),
            ("Antigravity", Engine::Antigravity),
        ]
    }

    #[test]
    fn only_a_declared_smoke_launch_is_the_smoke_profile() {
        use std::ffi::OsStr;
        assert_eq!(HistoryProfile::declared(None), HistoryProfile::Personal);
        assert_eq!(
            HistoryProfile::declared(Some(OsStr::new("personal"))),
            HistoryProfile::Personal
        );
        assert_eq!(
            HistoryProfile::declared(Some(OsStr::new("smoke"))),
            HistoryProfile::Smoke
        );
    }

    #[test]
    fn a_personal_launch_reads_the_accounts_own_history_not_an_inherited_smoke_profile() {
        let env = inherited_smoke_env();
        assert_eq!(
            env.root(Engine::Claude),
            Some(PathBuf::from("/people/ana/.claude/projects"))
        );
        assert_eq!(
            env.root(Engine::Codex),
            Some(PathBuf::from("/people/ana/.codex/sessions"))
        );
        assert_eq!(
            env.root(Engine::Muse),
            Some(PathBuf::from("/people/ana/.local/share/muse/sessions"))
        );
        assert_eq!(
            env.root(Engine::Pi),
            Some(PathBuf::from("/people/ana/.pi/agent/sessions"))
        );
        // The negative case: no engine reads a path the harness owns.
        let sandbox = env.sandbox.clone().expect("the smoke's sandbox");
        for (name, engine) in engines() {
            let root = env.root(engine).expect("a root");
            assert!(!root.starts_with(&sandbox), "{name} got {root:?}");
        }
    }

    #[test]
    fn a_declared_smoke_launch_keeps_reading_its_own_sandbox_history() {
        let mut env = inherited_smoke_env();
        env.profile = HistoryProfile::Smoke;
        assert_eq!(
            env.root(Engine::Claude),
            Some(PathBuf::from("/smoke/root/home/.claude/projects"))
        );
        assert_eq!(
            env.root(Engine::Codex),
            Some(PathBuf::from("/smoke/root/home/.codex/sessions"))
        );
        assert_eq!(
            env.root(Engine::Muse),
            Some(PathBuf::from("/smoke/root/home/.local/share/muse/sessions"))
        );
        assert_eq!(
            env.root(Engine::Pi),
            Some(PathBuf::from("/smoke/root/home/.pi/agent/sessions"))
        );
        // The same environment resolves to a different path per profile.
        let personal = inherited_smoke_env();
        for (name, engine) in engines() {
            assert_ne!(env.root(engine), personal.root(engine), "{name}");
        }
    }

    #[test]
    fn pi_sessions_follow_the_same_profile_rules_as_the_other_engines() {
        let env = inherited_smoke_env();
        assert_eq!(
            env.pi_root(),
            Some(PathBuf::from("/people/ana/.pi/agent/sessions"))
        );
        let mut smoke = inherited_smoke_env();
        smoke.profile = HistoryProfile::Smoke;
        assert_eq!(
            smoke.pi_root(),
            Some(PathBuf::from("/smoke/root/home/.pi/agent/sessions"))
        );
        let mut own = inherited_smoke_env();
        own.sandbox = None;
        own.pi_agent_dir = Some(PathBuf::from("/people/ana/pi-elsewhere"));
        assert_eq!(
            own.pi_root(),
            Some(PathBuf::from("/people/ana/pi-elsewhere/sessions"))
        );
    }

    #[test]
    fn pi_session_dir_env_settings_json_and_launch_args_resolve_in_order() {
        let dir = crate::testing::TempDir::new();
        let home = dir.path().join("home");
        let agent_dir = home.join(".pi").join("agent");
        std::fs::create_dir_all(&agent_dir).unwrap();

        let base_env = || HistoryEnv {
            profile: HistoryProfile::Personal,
            sandbox: None,
            claude_config_dir: None,
            codex_home: None,
            pi_agent_dir: None,
            pi_session_dir: None,
            xdg_data_home: None,
            home: Some(home.clone()),
            account_home: None,
            antigravity_data_dir: None,
        };

        // Default falls back to ~/.pi/agent/sessions.
        assert_eq!(base_env().pi_root(), Some(agent_dir.join("sessions")));

        // Relative sessionDir in settings.json is ignored.
        std::fs::write(
            agent_dir.join("settings.json"),
            r#"{"sessionDir":"relative/sessions"}"#,
        )
        .unwrap();
        assert_eq!(base_env().pi_root(), Some(agent_dir.join("sessions")));

        // Absolute or ~-prefixed sessionDir in settings.json is used.
        std::fs::write(
            agent_dir.join("settings.json"),
            r#"{"sessionDir":"~/custom-pi-sessions"}"#,
        )
        .unwrap();
        assert_eq!(base_env().pi_root(), Some(home.join("custom-pi-sessions")));

        // Relative PI_CODING_AGENT_SESSION_DIR is ignored (falls back to settings.json / default).
        let mut with_rel_env = base_env();
        with_rel_env.pi_session_dir = Some(PathBuf::from("relative/env-sessions"));
        assert_eq!(
            with_rel_env.pi_root(),
            Some(home.join("custom-pi-sessions"))
        );

        // Absolute or ~-prefixed PI_CODING_AGENT_SESSION_DIR takes precedence over settings.json.
        let mut with_env = base_env();
        with_env.pi_session_dir = Some(PathBuf::from("~/env-pi-sessions"));
        assert_eq!(with_env.pi_root(), Some(home.join("env-pi-sessions")));

        // --session-dir in configured launch args is included alongside Pi's own root.
        let launch_args = vec![
            "--offline".to_owned(),
            "--session-dir".to_owned(),
            "~/launch-sessions".to_owned(),
        ];
        assert_eq!(
            with_env.pi_roots(&launch_args),
            vec![home.join("launch-sessions"), home.join("env-pi-sessions")]
        );
        let eq_args = vec!["--session-dir=~/eq-sessions".to_owned()];
        assert_eq!(
            pi_launch_session_dir(&eq_args, Some(&home)),
            Some(home.join("eq-sessions"))
        );
    }

    #[test]
    fn a_personal_launch_keeps_a_deliberate_config_override() {
        // Without a declared sandbox, a person's own relocation stays authoritative.
        let mut env = inherited_smoke_env();
        env.sandbox = None;
        assert_eq!(
            env.root(Engine::Codex),
            Some(PathBuf::from("/smoke/root/home/.codex/sessions"))
        );
        assert_eq!(
            env.root(Engine::Claude),
            Some(PathBuf::from("/smoke/root/home/.claude/projects"))
        );
    }

    #[test]
    fn a_personal_launch_reports_no_history_rather_than_the_sandbox_it_inherited() {
        // The account home could not be resolved: the inherited sandbox is still refused.
        let mut env = inherited_smoke_env();
        env.account_home = None;
        for (name, engine) in engines() {
            assert_eq!(env.root(engine), None, "{name}");
        }
    }

    #[test]
    fn a_folder_under_home_shows_with_a_tilde() {
        let home = absolute(&["people", "ana"]);
        let under = home.join(".claude").join("projects");
        assert_eq!(display_path(&under, Some(&home)), "~/.claude/projects");
        assert_eq!(display_path(&home, Some(&home)), "~");
    }

    #[test]
    fn a_folder_outside_home_or_without_a_home_stays_absolute() {
        let home = absolute(&["people", "ana"]);
        let elsewhere = absolute(&["opt", "claude", "projects"]);
        // A folder outside home is shown as the host spells its absolute path.
        assert_eq!(
            display_path(&elsewhere, Some(&home)),
            elsewhere.to_string_lossy().into_owned()
        );
        // A sibling that only shares a name prefix is not under home.
        let sibling = absolute(&["people", "ana2", ".claude", "projects"]);
        assert_eq!(
            display_path(&sibling, Some(&home)),
            sibling.to_string_lossy().into_owned()
        );
        assert_eq!(
            display_path(&elsewhere, None),
            elsewhere.to_string_lossy().into_owned()
        );
    }

    #[test]
    fn a_relative_folder_is_shown_from_the_working_folder() {
        let shown = display_path(Path::new("history/projects"), None);
        let expected = std::env::current_dir().unwrap().join("history/projects");
        assert_eq!(shown, expected.to_string_lossy());
    }

    /// `%USERPROFILE%\.pi\agent` is Pi's default agent folder on Windows. The literal in
    /// `pi_root` is `.pi/agent`, whose forward slash Windows reads as a separator, so it is
    /// the same folder as the backslash spelling.
    #[cfg(windows)]
    #[test]
    fn a_windows_home_puts_pis_sessions_under_the_user_profile() {
        let mut env = inherited_smoke_env();
        env.sandbox = None;
        env.home = Some(PathBuf::from(r"C:\Users\ana"));
        env.account_home = None;
        env.pi_agent_dir = None;
        assert_eq!(
            env.pi_root(),
            Some(PathBuf::from(r"C:\Users\ana\.pi\agent\sessions"))
        );
        assert_eq!(
            env.pi_root(),
            env.own_home()
                .map(|home| home.join(".pi").join("agent").join("sessions"))
        );
    }

    /// A Windows `PI_CODING_AGENT_DIR` names the agent folder outright, on any drive, and
    /// either separator writes the same path.
    #[cfg(windows)]
    #[test]
    fn a_windows_named_agent_folder_is_read_as_given() {
        let mut env = inherited_smoke_env();
        env.sandbox = None;
        env.account_home = None;
        env.pi_agent_dir = Some(PathBuf::from(r"D:\pi-agent"));
        assert_eq!(env.pi_root(), Some(PathBuf::from(r"D:\pi-agent\sessions")));
        env.pi_agent_dir = Some(PathBuf::from("C:/Users/ana/pi agent"));
        assert_eq!(
            env.pi_root(),
            Some(PathBuf::from(r"C:\Users\ana\pi agent\sessions"))
        );
    }

    /// The sandbox check compares path components on Windows: a directory inside the
    /// sandbox is refused, while a sibling that only starts with the same text
    /// (`C:\smoke\rootkit`) is elsewhere.
    #[cfg(windows)]
    #[test]
    fn a_windows_sandbox_is_matched_by_component_not_by_text() {
        let sandbox = PathBuf::from(r"C:\smoke\root");
        let mut env = inherited_smoke_env();
        env.profile = HistoryProfile::Personal;
        env.sandbox = Some(sandbox.clone());
        env.home = Some(sandbox.join("home"));
        env.account_home = Some(PathBuf::from(r"C:\Users\ana"));
        env.pi_agent_dir = Some(sandbox.join("home").join(".pi").join("agent"));
        assert_eq!(
            env.pi_root(),
            Some(PathBuf::from(r"C:\Users\ana\.pi\agent\sessions"))
        );
        env.pi_agent_dir = Some(PathBuf::from(r"C:\smoke\rootkit\pi"));
        assert_eq!(
            env.pi_root(),
            Some(PathBuf::from(r"C:\smoke\rootkit\pi\sessions"))
        );
    }
}
