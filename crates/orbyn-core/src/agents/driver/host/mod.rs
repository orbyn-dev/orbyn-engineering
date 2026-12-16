//! The engine host driver: runs an engine SDK in `orbyn-engine-host` and speaks
//! docs/engine-host-protocol.md to it. Used only when the desktop shell sets `ORBYN_ENGINE_HOST`; with it missing the
//! Rust drivers run exactly as before. Claude, ACP, Cursor, and Pi are on by default
//! (`ORBYN_ENGINE_HOST_CLAUDE`, `ORBYN_ENGINE_HOST_ACP`, `ORBYN_ENGINE_HOST_CURSOR`, and
//! `ORBYN_ENGINE_HOST_PI` opt out with `0` or `false`, while `1`, `true`, and an unset or empty flag mean on).
//! Muse runs whenever the host is there: the same `muse` argument, no flag.
//!
//! With the Claude host on, the person's `claude_engine_path` setting (`sdk`, the default, or `cli`) is read at the
//! start of every run: `sdk` runs through the host, `cli` hands the run to the wrapped Rust driver exactly as if the
//! host were not there. Nothing switches on its own: a down host under `sdk` fails the run with the host's reason.
//! Both paths resume the same transcript files, so a thread continues on either.
//!
//! One responsibility per file: `frames` (wire format), `process` (spawn, handshake),
//! `connection` (one live host), `pool` (restarts, state), `state` (pure rules),
//! `options`, `confinement`, `delta`, `outcome` (what a run gets from the host),
//! `run` (one turn), `driver` (the `EngineDriver`).

mod acp;
pub mod cursor;
mod delta;
mod driver;
mod muse_opencode;
mod options;
mod outcome;
mod pi;
mod run;
mod transport;

use pi::{extension as pi_extension, one_shot as pi_one_shot, session as pi_session};
use transport::{confinement, connection, frames, pool, process, state};

#[cfg(test)]
mod opencode_tests;
#[cfg(test)]
mod path_tests;
#[cfg(test)]
mod support;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, Weak};

pub use acp::HostAcpAgent;
pub use connection::{BackgroundEventSink, BackgroundTaskRecord};
pub use driver::{EnginePath, HostDriver, PathSetting, SavedKeyCheck};
pub use frames::{ErrorKind, HostSdk, PROTOCOL};
#[cfg(test)]
pub(crate) use outcome::host_stopped;
pub use outcome::{HOST_STOPPED, HOST_STOPPED_CODE};
pub use pool::{HostRestart, HostStatus, Pool, Refusal, SecretSource};
pub use process::HostSpec;
pub use state::{CrashInfo, CrashKind, ExitRecord, HostState, NotUsed, Timings};

use crate::agents::driver::EngineDriver;
use crate::app::Core;

/// How the service was told to use the host.
#[derive(Clone, Debug)]
pub struct HostConfig {
    /// `ORBYN_ENGINE_HOST`: the host binary the desktop shell found.
    pub program: PathBuf,
    /// `ORBYN_ENGINE_HOST_CLAUDE`: on unless it is `0` or `false`.
    pub claude: bool,
    /// `ORBYN_ENGINE_HOST_CURSOR`: on unless it is `0` or `false`.
    pub cursor: bool,
    /// `ORBYN_ENGINE_HOST_ACP`: on unless it is `0` or `false`.
    pub acp: bool,
    /// `ORBYN_ENGINE_HOST_PI`: on unless it is `0` or `false`.
    pub pi: bool,
    pub timings: Timings,
}

impl HostConfig {
    /// From the service's environment: `None` when `ORBYN_ENGINE_HOST` is absent or empty.
    pub fn from_env(host: Option<std::ffi::OsString>, claude_flag: Option<&str>) -> Option<Self> {
        let program = host.filter(|path| !path.is_empty())?;
        Some(Self {
            program: PathBuf::from(program),
            // On by default: a missing or empty flag means on, and explicit `0` or `false` opts out. The host still gets `1`.
            claude: !matches!(claude_flag, Some("0" | "false")),
            cursor: true,
            acp: true,
            pi: true,
            timings: Timings::default(),
        })
    }

    /// Also reads `ORBYN_ENGINE_HOST_CURSOR`: on by default; explicit `0` or `false` opts out.
    #[must_use]
    pub fn with_cursor(mut self, cursor_flag: Option<&str>) -> Self {
        self.cursor = !matches!(cursor_flag, Some("0" | "false"));
        self
    }

    /// Also reads `ORBYN_ENGINE_HOST_PI`: on by default; explicit `0` or `false` opts out.
    #[must_use]
    pub fn with_pi(mut self, pi_flag: Option<&str>) -> Self {
        self.pi = !matches!(pi_flag, Some("0" | "false"));
        self
    }

    /// Also reads `ORBYN_ENGINE_HOST_ACP`: on by default; explicit `0` or `false` opts out.
    #[must_use]
    pub fn with_acp(mut self, acp_flag: Option<&str>) -> Self {
        self.acp = !matches!(acp_flag, Some("0" | "false"));
        self
    }
}

/// Intel Macs keep the Rust drivers: the single executable crashes there.
fn platform_supported() -> bool {
    !cfg!(all(target_os = "macos", target_arch = "x86_64"))
}

/// Where the hub finds the core that owns the person's keys. The core is shared after the engines
/// are built, so it is bound once, later; until then no key is handed out.
pub type CoreCell = Arc<OnceLock<Weak<Core>>>;

/// Non-secret presence check for whether `family` has a saved API key in the OS keychain
/// (or, for Cursor, an unexpired Option B browser auth file under `<data_dir>/cursor-auth`).
fn saved_key_check(
    core: CoreCell,
    family: &'static str,
    check_browser_fallback: bool,
    instance_id: Option<String>,
) -> SavedKeyCheck {
    Arc::new(move || {
        let Some(core) = core.get().and_then(Weak::upgrade) else {
            return false;
        };
        if core.engine_credentials_status(family).is_ok_and(|status| {
            status.present && status.state == orbyn_contracts::EngineCredentialsState::Saved
        }) {
            return true;
        }
        check_browser_fallback
            && family == "cursor"
            && cursor::has_saved_browser_auth(
                &core.config.data_dir.join("cursor-auth"),
                instance_id.as_deref(),
            )
    })
}
/// The secret source of a family: every spawn asks the core, which honours the person's per-engine
/// opt-in (`Core::engine_spawn_secret`). It is the only place a spawn's key comes from. A core that is
/// not bound, an engine the allowlist does not name, an opt-in that is off and a keychain that refuses
/// all mean no key, never a fallback.
pub fn secrets_from(core: CoreCell, family: &str) -> SecretSource {
    let family = family.to_owned();
    Arc::new(move || {
        let core = core.get()?.upgrade()?;
        core.engine_spawn_secret(&family).ok().flatten()
    })
}

/// Why the person's stop or restart reached no host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlError {
    /// No family of this name.
    UnknownFamily,
    Refused(Refusal),
}

enum Slot {
    Pool(Arc<Pool>),
    NotUsed(&'static str, NotUsed),
}

/// Every family's host state, one pool per family.
pub struct HostHub {
    slots: Vec<Slot>,
    core: CoreCell,
    cursor_auth_dir: Option<PathBuf>,
}

impl HostHub {
    pub fn new(config: &HostConfig) -> Self {
        Self::new_with_cursor_auth_dir(config, None)
    }

    pub fn new_with_cursor_auth_dir(config: &HostConfig, cursor_auth_dir: Option<&Path>) -> Self {
        let core = CoreCell::default();
        let claude = if !platform_supported() {
            Slot::NotUsed("claude", NotUsed::UnsupportedPlatform)
        } else if !config.claude {
            Slot::NotUsed("claude", NotUsed::FlagOff)
        } else {
            Slot::Pool(Pool::new(
                "claude",
                HostSpec {
                    program: config.program.clone(),
                    args: vec!["claude".into()],
                    env: vec![("ORBYN_ENGINE_HOST_CLAUDE".into(), "1".into())],
                    instance: "claude-default".into(),
                },
                config.timings.clone(),
                Some(secrets_from(core.clone(), "claude")),
            ))
        };
        // Off still gets a slot, as Claude does: the status route reports the family as
        // not used instead of hiding it. The host starts only when the flag is on.
        let acp = if !platform_supported() {
            Slot::NotUsed("acp", NotUsed::UnsupportedPlatform)
        } else if !config.acp {
            Slot::NotUsed("acp", NotUsed::FlagOff)
        } else {
            Slot::Pool(Pool::new(
                "acp",
                HostSpec {
                    program: config.program.clone(),
                    args: vec!["acp".into()],
                    env: vec![("ORBYN_ENGINE_HOST_ACP".into(), "1".into())],
                    instance: "acp-default".into(),
                },
                config.timings.clone(),
                // ACP agents sign in through their own CLI. No engine key is
                // allowlisted under this family, so there is no spawn secret to ask for.
                None,
            ))
        };
        // Muse needs no flag and no key: its family is always in the host, and the person's own
        // `muse login` is the only sign-in Orbyn uses.
        let muse = if !platform_supported() {
            Slot::NotUsed("muse", NotUsed::UnsupportedPlatform)
        } else {
            Slot::Pool(Pool::new(
                "muse",
                HostSpec {
                    program: config.program.clone(),
                    args: vec!["muse".into()],
                    env: Vec::new(),
                    instance: "muse-default".into(),
                },
                config.timings.clone(),
                None,
            ))
        };
        let cursor = if !platform_supported() {
            Slot::NotUsed("cursor", NotUsed::UnsupportedPlatform)
        } else if !config.cursor {
            Slot::NotUsed("cursor", NotUsed::FlagOff)
        } else {
            let mut env = vec![("ORBYN_ENGINE_HOST_CURSOR".into(), "1".into())];
            if let Some(dir) = cursor_auth_dir {
                env.push((
                    "ORBYN_CURSOR_AUTH_DIR".into(),
                    dir.to_string_lossy().into_owned(),
                ));
            }
            Slot::Pool(Pool::new(
                "cursor",
                HostSpec {
                    program: config.program.clone(),
                    args: vec!["cursor".into()],
                    env,
                    instance: "cursor-default".into(),
                },
                config.timings.clone(),
                // The key is `CURSOR_API_KEY` in the host's spawn environment, from the core and no other place.
                Some(secrets_from(core.clone(), "cursor")),
            ))
        };
        let pi = if !platform_supported() {
            Slot::NotUsed("pi", NotUsed::UnsupportedPlatform)
        } else if !config.pi {
            Slot::NotUsed("pi", NotUsed::FlagOff)
        } else {
            Slot::Pool(Pool::new(
                "pi",
                HostSpec {
                    program: config.program.clone(),
                    args: vec!["pi".into()],
                    env: vec![("ORBYN_ENGINE_HOST_PI".into(), "1".into())],
                    instance: "pi-default".into(),
                },
                config.timings.clone(),
                // Pi signs in through its own configuration and the environment the core allows; no engine key
                // is allowlisted under this family, so there is no spawn secret to ask for.
                None,
            ))
        };
        // OpenCode runs its own local server by default; a connection with a declared server
        // URL attaches through this native family instead. Like Muse it needs no flag: the
        // family exists whenever the host does, and only a run naming a server URL uses it.
        let opencode = if !platform_supported() {
            Slot::NotUsed("opencode", NotUsed::UnsupportedPlatform)
        } else {
            Slot::Pool(Pool::new(
                "opencode",
                HostSpec {
                    program: config.program.clone(),
                    args: vec!["opencode".into()],
                    env: Vec::new(),
                    instance: "opencode-default".into(),
                },
                config.timings.clone(),
                None,
            ))
        };
        let slots = vec![claude, acp, cursor, pi, muse, opencode];
        Self {
            slots,
            core,
            cursor_auth_dir: cursor_auth_dir.map(Path::to_path_buf),
        }
    }

    /// Hands the hub the core that owns the person's keys. Called once, when the core is shared.
    pub fn bind(&self, core: &Arc<Core>) {
        let _ = self.core.set(Arc::downgrade(core));
        let weak = Arc::downgrade(core);
        let sink: BackgroundEventSink = Arc::new(move |thread_id, event| {
            let Some(core) = weak.upgrade() else {
                return;
            };
            let _ = core.store.append_thread_event(thread_id, &event);
            core.crew_channel_observe_event(thread_id, &event);
        });
        for slot in &self.slots {
            if let Slot::Pool(pool) = slot {
                pool.set_background_sink(sink.clone());
            }
        }
    }

    /// Stops an open background task belonging to `thread_id` on whichever host owns it.
    pub async fn stop_background_task(&self, thread_id: &str, task_id: &str) -> bool {
        for slot in &self.slots {
            if let Slot::Pool(pool) = slot
                && pool.stop_background_task(thread_id, task_id).await
            {
                return true;
            }
        }
        false
    }

    /// `inner` run through the host, when its family uses it; otherwise `inner` unchanged.
    pub fn wrap(
        &self,
        family: &str,
        inner: Arc<dyn EngineDriver>,
        program: String,
    ) -> Arc<dyn EngineDriver> {
        self.wrap_with(family, inner, program, driver::always_sdk())
    }

    /// Like [`Self::wrap`], with the setting that picks the SDK or the CLI path at the start of each run.
    pub fn wrap_with(
        &self,
        family: &str,
        inner: Arc<dyn EngineDriver>,
        program: String,
        path: PathSetting,
    ) -> Arc<dyn EngineDriver> {
        self.wrap_with_args(family, inner, program, Vec::new(), path)
    }

    /// Like [`Self::wrap`], with the launch arguments the person configured for the program; the
    /// families that take them (Pi) send them at `open`.
    pub fn wrap_args(
        &self,
        family: &str,
        inner: Arc<dyn EngineDriver>,
        program: String,
        args: Vec<String>,
    ) -> Arc<dyn EngineDriver> {
        self.wrap_with_args(family, inner, program, args, driver::always_sdk())
    }

    /// Wraps a Cursor driver or named Cursor instance through the host when Cursor runs on the host.
    pub fn wrap_cursor(
        &self,
        inner: Arc<dyn EngineDriver>,
        program: String,
        instance_id: Option<String>,
    ) -> Arc<dyn EngineDriver> {
        self.wrap_with_instance(
            "cursor",
            inner,
            program,
            Vec::new(),
            driver::always_sdk(),
            instance_id,
        )
    }

    fn wrap_with_args(
        &self,
        family: &str,
        inner: Arc<dyn EngineDriver>,
        program: String,
        args: Vec<String>,
        path: PathSetting,
    ) -> Arc<dyn EngineDriver> {
        self.wrap_with_instance(family, inner, program, args, path, None)
    }

    fn wrap_with_instance(
        &self,
        family: &str,
        inner: Arc<dyn EngineDriver>,
        program: String,
        args: Vec<String>,
        path: PathSetting,
        instance_id: Option<String>,
    ) -> Arc<dyn EngineDriver> {
        for slot in &self.slots {
            if let Slot::Pool(pool) = slot
                && pool.family == family
            {
                pool.mark_wrapped();
                let mut driver = HostDriver::new(inner, pool.clone(), program)
                    .with_args(args)
                    .with_path(path);
                if family == "cursor" {
                    let check_browser_fallback = self.cursor_auth_dir.is_none();
                    driver = driver.with_instance_id(instance_id.clone()).with_saved_key(
                        saved_key_check(
                            self.core.clone(),
                            "cursor",
                            check_browser_fallback,
                            instance_id,
                        ),
                    );
                    if let Some(dir) = &self.cursor_auth_dir {
                        driver = driver.with_cursor_auth_dir(dir.clone());
                    }
                }
                return Arc::new(driver);
            }
        }
        inner
    }

    /// `inner` run through the host as the ACP family, when the flag is on; otherwise
    /// `inner` unchanged. The agent is what `open.options.agent` will name.
    pub fn wrap_acp(
        &self,
        inner: Arc<dyn EngineDriver>,
        agent: HostAcpAgent,
    ) -> Arc<dyn EngineDriver> {
        for slot in &self.slots {
            if let Slot::Pool(pool) = slot
                && pool.family == "acp"
            {
                return Arc::new(HostDriver::for_acp(inner, pool.clone(), agent));
            }
        }
        inner
    }

    /// `inner` run through the host's native OpenCode family. The run's `open` options carry
    /// `serverUrl` when the connection declares one, attaching to that running server;
    /// without one the host starts OpenCode's own local server.
    pub fn wrap_opencode(
        &self,
        inner: Arc<dyn EngineDriver>,
        program: String,
        env: crate::agents::driver::InstanceEnv,
    ) -> Arc<dyn EngineDriver> {
        for slot in &self.slots {
            if let Slot::Pool(pool) = slot
                && pool.family == "opencode"
            {
                pool.mark_wrapped();
                return Arc::new(
                    HostDriver::new(inner, pool.clone(), program).with_instance_env(env),
                );
            }
        }
        inner
    }

    pub async fn statuses(&self) -> Vec<HostStatus> {
        let mut statuses = Vec::new();
        for slot in &self.slots {
            statuses.push(match slot {
                Slot::Pool(pool) => pool.status().await,
                Slot::NotUsed(family, why) => HostStatus {
                    family: (*family).to_owned(),
                    state: HostState::NotUsed(*why),
                    host_version: None,
                    restart_count: 0,
                    last_crash: None,
                    threads: Vec::new(),
                    last_error: None,
                    since: None,
                    sdk: None,
                    capabilities: None,
                    pooled: false,
                    restart: None,
                    stops_in_window: None,
                    has_driver: false,
                    sdk_missing: false,
                },
            });
        }
        statuses
    }

    /// The person asked again after a family gave up.
    pub async fn retry(&self, family: &str) {
        for slot in &self.slots {
            if let Slot::Pool(pool) = slot
                && pool.family == family
            {
                pool.retry().await;
            }
        }
    }

    /// The pool of `family`, or why the person's stop or restart cannot reach one.
    fn pool_of(&self, family: &str) -> Result<&Arc<Pool>, ControlError> {
        for slot in &self.slots {
            match slot {
                Slot::Pool(pool) if pool.family == family => return Ok(pool),
                Slot::NotUsed(name, _) if *name == family => {
                    return Err(ControlError::Refused(Refusal::NotUsed));
                }
                _ => {}
            }
        }
        Err(ControlError::UnknownFamily)
    }

    /// Whether `family` is one of the hub's (running on the host or not).
    pub fn knows(&self, family: &str) -> bool {
        !matches!(self.pool_of(family), Err(ControlError::UnknownFamily))
    }

    /// Whether the hub would wrap `family`'s runs, rather than report a slot that is off.
    pub fn runs_on_host(&self, family: &str) -> bool {
        self.slots
            .iter()
            .any(|slot| matches!(slot, Slot::Pool(pool) if pool.family == family))
    }

    /// The Cursor host pool, when enabled on this platform.
    pub fn cursor_pool(&self) -> Option<&Arc<Pool>> {
        self.pool_of("cursor").ok()
    }

    /// The person stopped a family's host (see [`Pool::stop`]).
    pub async fn stop(
        &self,
        family: &str,
        stop_background: bool,
    ) -> Result<HostStatus, ControlError> {
        let pool = self.pool_of(family)?;
        pool.stop(stop_background)
            .await
            .map_err(ControlError::Refused)?;
        Ok(pool.status().await)
    }

    /// The person restarted a family's host (see [`Pool::restart_now`]).
    pub async fn restart(
        &self,
        family: &str,
        stop_background: bool,
    ) -> Result<HostStatus, ControlError> {
        let pool = self.pool_of(family)?;
        pool.restart_now(stop_background)
            .await
            .map_err(ControlError::Refused)?;
        Ok(pool.status().await)
    }

    /// The app is exiting: every host's stdin closes and it is killed after the grace.
    pub async fn shutdown(&self) {
        for slot in &self.slots {
            if let Slot::Pool(pool) = slot {
                pool.shutdown().await;
            }
        }
    }
}
