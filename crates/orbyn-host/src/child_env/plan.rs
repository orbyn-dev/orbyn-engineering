use std::borrow::Cow;
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(windows)]
use std::path::Path;

/// Set by Claude Code in everything it starts. A CLI that sees it treats itself as a
/// nested session.
const NESTED_MARKER: &str = "CLAUDECODE";
/// Under the marker, the rest of the host session's variables go too, including ones
/// that switch a child into a reduced mode. These stay: a person sets them.
const CLAUDE_SETTINGS: &[&str] = &[
    "CLAUDE_CONFIG_DIR",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_GIT_BASH_PATH",
];
/// Switches that point Claude at a development login service. Inherited from a Claude
/// app or a session it started, they make `claude -p` load no claude.ai connectors at
/// all, with no message. An engine child never needs them; a person who does sets them
/// in the provider's own environment, which is applied after this plan.
const OAUTH_DEV_SWITCHES: &[&str] = &["USE_LOCAL_OAUTH", "USE_STAGING_OAUTH"];
/// What a Codex session leaves for the commands it runs.
const CODEX_SESSION: &[&str] = &[
    "CODEX_SANDBOX",
    "CODEX_SANDBOX_NETWORK_DISABLED",
    "CODEX_THREAD_ID",
];
/// Set by an AppImage's launcher. They name a mount that a child has no use for.
const APPIMAGE_ONLY: &[&str] = &[
    "APPDIR",
    "APPIMAGE",
    "ARGV0",
    "OWD",
    "PYTHONHOME",
    "GDK_PIXBUF_MODULE_FILE",
];
/// Lists that an AppImage extends with folders inside its mount.
const APPIMAGE_LISTS: &[&str] = &["LD_LIBRARY_PATH", "XDG_DATA_DIRS", "PATH"];

const CLAUDE_CREDENTIALS: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_TOKEN",
];
const CODEX_CREDENTIALS: &[&str] = &["OPENAI_API_KEY", "CODEX_API_KEY"];
const ENDPOINTS: &[&str] = &["ANTHROPIC_BASE_URL", "OPENAI_BASE_URL"];

/// Prefixes that belong to the account: a sign-in, this device's keys, the keychain. Nothing Orbyn
/// starts may carry a name under one of them, and no child may inherit one, whatever it holds
/// (docs/account-threat-model.md, control 2). Names are compared without regard to case on every
/// platform: Windows ignores case, and a child that reads `orbyn_account_x` should not either.
const ACCOUNT_PREFIXES: &[&str] = &["ORBYN_ACCOUNT_", "ORBYN_DEVICE_", "ORBYN_KEYSTORE_"];
/// Names outside those prefixes that would hold account material if anyone ever set them: the
/// vault key, the session and service tokens, the password, the Engine's sign-in setup secret.
const ACCOUNT_NAMES: &[&str] = &[
    "ORBYN_VAULT_KEY",
    "ORBYN_SESSION_TOKEN",
    "ORBYN_SERVICE_TOKEN",
    "ORBYN_PASSWORD",
    "ORBYN_AUTH_SETUP",
];

/// Whether `name` is reserved for account material, and so never reaches a child.
pub fn is_account_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    ACCOUNT_PREFIXES
        .iter()
        .any(|prefix| upper.starts_with(prefix))
        || ACCOUNT_NAMES.contains(&upper.as_str())
}

static PREFER_SAVED_LOGIN: AtomicBool = AtomicBool::new(false);

/// The `prefer_saved_login` preference, kept here because spawning has no store.
pub fn set_prefer_saved_login(prefer: bool) {
    PREFER_SAVED_LOGIN.store(prefer, Ordering::Relaxed);
}

/// The current `prefer_saved_login` value, which changes what an engine inherits.
pub fn prefers_saved_login() -> bool {
    PREFER_SAVED_LOGIN.load(Ordering::Relaxed)
}

/// Changes to apply to an inherited environment.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct EnvPlan {
    pub remove: Vec<OsString>,
    pub set: Vec<(OsString, OsString)>,
}

pub(super) fn name_of(name: &OsStr) -> String {
    name.to_string_lossy().into_owned()
}

/// A name in the form this platform compares it: folded to ASCII upper case on Windows, where
/// a variable name ignores case, and left alone everywhere else, where `PATH` is the only
/// spelling of `PATH`.
fn compared(name: &str) -> Cow<'_, str> {
    if cfg!(windows) {
        Cow::Owned(name.to_ascii_uppercase())
    } else {
        Cow::Borrowed(name)
    }
}

/// Whether an inherited name is `wanted` in the sense this platform means.
fn is_named(name: &OsStr, wanted: &str) -> bool {
    let name = name.to_string_lossy();
    compared(&name) == compared(wanted)
}

/// The entry `wanted` names, as the environment spells it. Windows keeps the spelling a
/// variable was set with — the search path arrives as `Path` as often as `PATH` — and treats
/// both as one variable; POSIX treats them as two, so the comparison there is byte for byte.
pub fn lookup<'a>(
    vars: &'a [(OsString, OsString)],
    wanted: &str,
) -> Option<(&'a OsStr, &'a OsStr)> {
    find_entry(vars, wanted).map(|(name, value)| (name.as_os_str(), value.as_os_str()))
}

fn find_entry<'a>(
    vars: &'a [(OsString, OsString)],
    wanted: &str,
) -> Option<&'a (OsString, OsString)> {
    vars.iter().find(|(name, _)| is_named(name, wanted))
}

/// The search path a child gets: the planned one when a rule changed it, otherwise the
/// inherited one, under the name this environment spells it with, ready to widen.
fn search_path<'a>(
    vars: &'a [(OsString, OsString)],
    planned: Option<&'a (OsString, OsString)>,
) -> (OsString, Option<&'a OsStr>) {
    planned.or_else(|| find_entry(vars, "PATH")).map_or_else(
        || (OsString::from("PATH"), None),
        |(name, value)| (name.clone(), Some(value.as_os_str())),
    )
}

/// Whether an inherited `ANTHROPIC_BASE_URL` belongs to the host Claude session rather
/// than to the person: it is nested, and no key or token for a gateway is set beside it.
pub(super) fn drops_host_endpoint(nested: bool, set: impl Fn(&str) -> bool) -> bool {
    nested && !set("ANTHROPIC_AUTH_TOKEN") && !set("ANTHROPIC_API_KEY")
}

/// Works out what to change. `engine` is true for a spawn that runs a coding engine,
/// the only one a login preference applies to.
pub fn plan(vars: &[(OsString, OsString)], engine: bool, prefer_saved: bool) -> EnvPlan {
    let has = |wanted: &str| find_entry(vars, wanted).is_some();
    let nested = has(NESTED_MARKER);
    let app_dir = find_entry(vars, "APPDIR")
        .filter(|_| has("APPIMAGE"))
        .map(|(_, value)| PathBuf::from(value));
    let mut changes = EnvPlan::default();
    for (name, value) in vars {
        // Every rule matches a variable by name, so it matches the way the platform does:
        // without regard to case on Windows, byte for byte everywhere else. The name a
        // variable is removed or set under stays as the environment spells it.
        let spelled = name_of(name);
        let text = compared(&spelled);
        let host_session =
            nested && text.starts_with("CLAUDE") && !CLAUDE_SETTINGS.contains(&text.as_ref());
        let scrubbed_login = engine
            && prefer_saved
            && (CLAUDE_CREDENTIALS.contains(&text.as_ref())
                || CODEX_CREDENTIALS.contains(&text.as_ref())
                || ENDPOINTS.contains(&text.as_ref()));
        // The endpoint under the marker was set by the host session, not by the person,
        // unless a credential for it travels with it: that is a gateway of their own, and
        // dropping the URL would send its token to the default host.
        let host_endpoint =
            engine && text.as_ref() == "ANTHROPIC_BASE_URL" && drops_host_endpoint(nested, has);
        let dev_login = engine && OAUTH_DEV_SWITCHES.contains(&text.as_ref());
        // Account material goes from every child: an engine, a tool, a terminal.
        let account = is_account_name(&text);
        if account
            || host_session
            || host_endpoint
            || dev_login
            || scrubbed_login
            || CODEX_SESSION.contains(&text.as_ref())
        {
            changes.remove.push(name.clone());
            continue;
        }
        let Some(mount) = &app_dir else { continue };
        if APPIMAGE_ONLY.contains(&text.as_ref()) {
            changes.remove.push(name.clone());
        } else if APPIMAGE_LISTS.contains(&text.as_ref()) {
            let kept: Vec<PathBuf> = std::env::split_paths(value)
                .filter(|entry| !entry.starts_with(mount))
                .collect();
            if kept.is_empty() {
                changes.remove.push(name.clone());
            } else if let Ok(joined) = std::env::join_paths(&kept)
                && joined != *value
            {
                changes.set.push((name.clone(), joined));
            }
        }
    }
    changes
}

pub(super) fn apply(command: &mut Command, engine: bool) {
    let vars: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    let changes = plan(&vars, engine, PREFER_SAVED_LOGIN.load(Ordering::Relaxed));
    for name in &changes.remove {
        command.env_remove(name);
    }
    for (name, value) in &changes.set {
        if !is_named(name, "PATH") {
            command.env(name, value);
        }
    }
    let planned = changes.set.iter().find(|(name, _)| is_named(name, "PATH"));
    let (name, base) = search_path(&vars, planned);
    command.env(name, super::widened(base));
}

/// For git, forge CLIs, browsers and anything else that is not an engine.
pub fn for_tool(command: &mut Command) {
    apply(command, false);
}

/// For a coding engine.
pub fn for_engine(command: &mut Command) {
    apply(command, true);
}

/// The variable Windows PowerShell takes its module analysis cache path from.
///
/// Its default is `%LOCALAPPDATA%\Microsoft\Windows\PowerShell\ModuleAnalysisCache`, and a
/// shell that cannot resolve that base writes the cache relative to its working directory:
/// an Orbyn terminal opened in a project checkout then dirties it with an untracked
/// `Microsoft\` folder. A value the person set to an absolute path is left alone.
#[cfg(windows)]
pub(super) const MODULE_ANALYSIS_CACHE: &str = "PSModuleAnalysisCachePath";

/// The cache file a Windows terminal's shell gets, outside any project checkout. Orbyn's own
/// data folder is the base, the same place the service keeps its caches; without one, the
/// user's profile data folder, then the system temp folder, keeps the path absolute.
#[cfg(windows)]
pub(super) fn terminal_module_cache(vars: &[(OsString, OsString)]) -> Option<PathBuf> {
    // Windows environment names ignore case yet keep the spelling they were set with, so a
    // `psmoduleanalysiscachepath` inherited from a parent is the same setting as the name
    // below; the lookup compares them the way Windows does.
    let value = |name: &str| lookup(vars, name).map(|(_, value)| PathBuf::from(value));
    if value(MODULE_ANALYSIS_CACHE).is_some_and(|path| path.is_absolute()) {
        return None;
    }
    let data = value("ORBYN_DATA_DIR")
        .filter(|dir| dir.is_absolute())
        .or_else(|| {
            value("LOCALAPPDATA")
                .map(|dir| dir.join("Orbyn"))
                .filter(|dir| dir.is_absolute())
        })
        .or_else(|| {
            value("USERPROFILE")
                .map(|home| home.join("AppData").join("Local").join("Orbyn"))
                .filter(|dir| dir.is_absolute())
        })
        .unwrap_or_else(|| std::env::temp_dir().join("orbyn"));
    let cache = data.join("powershell").join("ModuleAnalysisCache");
    cache.is_absolute().then_some(cache)
}

/// Names to drop and values to set on a terminal. A shell is the person's own, so
/// the login preference does not reach it; an engine's console (`engine`) is an
/// engine, so it does.
pub fn for_terminal(engine: bool) -> EnvPlan {
    let vars: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    let changes = terminal_plan(
        &vars,
        engine,
        engine && PREFER_SAVED_LOGIN.load(Ordering::Relaxed),
    );
    // The shell does not create the folder it is told to cache in, and a missing parent
    // would leave the cache unwritten; the spawn makes it first.
    #[cfg(windows)]
    if let Some((_, cache)) = changes
        .set
        .iter()
        .find(|(name, _)| name == MODULE_ANALYSIS_CACHE)
        && let Some(parent) = Path::new(cache).parent()
    {
        let _ = std::fs::create_dir_all(parent);
    }
    changes
}

/// The terminal's plan for the given variables, so a test can feed it any set.
pub(super) fn terminal_plan(
    vars: &[(OsString, OsString)],
    engine: bool,
    prefer_saved: bool,
) -> EnvPlan {
    let mut changes = plan(vars, engine, prefer_saved);
    changes.set.retain(|(name, _)| !is_named(name, "PATH"));
    let (name, base) = search_path(vars, None);
    changes.set.push((name, super::widened(base)));
    #[cfg(windows)]
    if let Some(cache) = terminal_module_cache(vars) {
        changes
            .set
            .push((MODULE_ANALYSIS_CACHE.into(), cache.into_os_string()));
    }
    changes
}

/// Which credential variables an engine would inherit, by name, and the origin of
/// any endpoint override. The origin drops a path and any user info, which is where
/// a secret could sit.
pub fn inherited_login(engine: &str) -> (Vec<String>, Option<String>) {
    let (names, endpoint): (&[&str], &str) = match engine {
        "claude" => (CLAUDE_CREDENTIALS, "ANTHROPIC_BASE_URL"),
        "codex" => (CODEX_CREDENTIALS, "OPENAI_BASE_URL"),
        _ => return (Vec::new(), None),
    };
    if PREFER_SAVED_LOGIN.load(Ordering::Relaxed) {
        return (Vec::new(), None);
    }
    let set = |name: &&&str| std::env::var_os(**name).is_some_and(|value| !value.is_empty());
    let found = names.iter().filter(set).map(|name| (*name).to_owned());
    // The origin an engine really inherits: a host session's endpoint is removed from it.
    let dropped = engine == "claude"
        && drops_host_endpoint(std::env::var_os(NESTED_MARKER).is_some(), |name| {
            std::env::var_os(name).is_some()
        });
    let origin = std::env::var(endpoint)
        .ok()
        .filter(|_| !dropped)
        .and_then(|url| url_origin(&url));
    (found.collect(), origin)
}

/// `scheme://host[:port]`, or `None` for anything that does not parse as a URL.
pub fn url_origin(url: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(url).ok()?;
    let host = parsed.host_str()?;
    let port = parsed
        .port()
        .map_or_else(String::new, |port| format!(":{port}"));
    Some(format!("{}://{host}{port}", parsed.scheme()))
}
