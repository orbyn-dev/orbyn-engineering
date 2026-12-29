//! The folder a route suite serves from, and the service that serves it.
//!
//! Both are guards, and both are guards for the same reason: Windows refuses to remove a
//! file another handle still has open, so a folder removed while the store in it is open
//! stays behind, one folder per test. The store is open for as long as the service serves,
//! which is why the service runs on a runtime of its own: a task left on the test's runtime
//! outlives the test body that dropped this guard, and the folder goes with it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use axum::Router;
use orbyn_core::{Core, CoreConfig};
use serde_json::Value;

use super::router;
use super::tests::registered;
use crate::http::AppState;
use crate::http::access::Access;

/// How many times a removal is retried before the guard reports the folder as left
/// behind. A handle that is about to let go is caught; one held longer is reported.
const REMOVAL_ATTEMPTS: u32 = 5;

/// The pause between removal attempts.
const REMOVAL_PAUSE: Duration = Duration::from_millis(20);

/// A folder for one fixture under the system temp folder, removed when this guard drops.
///
/// The same guard as `orbyn_core::testing::TempDir`, and for the same reason. Its parent is
/// named fresh for every fixture: a name keyed on the pid alone is taken again by the next
/// run with that pid, and a leftover from a killed run collides with it. The name the test
/// asked for stays as the leaf, under a parent nothing else can take.
pub(super) struct TempDir {
    /// The parent named for this fixture only: what a removal takes.
    root: PathBuf,
    /// The folder the test asked for, inside `root`.
    leaf: PathBuf,
}

impl TempDir {
    /// Creates the folder `leaf` under a parent named for this fixture only.
    pub(super) fn new(leaf: &str) -> Self {
        let root = std::env::temp_dir().join(format!("orbynd-test-{}", orbyn_core::util::new_id()));
        std::fs::create_dir_all(&root).unwrap();
        // Temp folders sit behind a symlink on macOS, and the workspace refuses those.
        let root = orbyn_core::util::canonicalize(&root).unwrap();
        let leaf = root.join(leaf);
        std::fs::create_dir_all(&leaf).unwrap();
        Self { root, leaf }
    }

    /// The folder the test asked for.
    pub(super) fn path(&self) -> &Path {
        &self.leaf
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let mut failure = None;
        for attempt in 0..REMOVAL_ATTEMPTS {
            match std::fs::remove_dir_all(&self.root) {
                Ok(()) => return,
                // Another owner of the same path removed it.
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
                Err(error) => {
                    failure = Some(error);
                    if attempt + 1 < REMOVAL_ATTEMPTS {
                        std::thread::sleep(REMOVAL_PAUSE);
                    }
                }
            }
        }
        // Never panic here: a panic while unwinding aborts the whole test binary. Say it
        // instead, so a folder that outlives its test is a visible leak rather than silent
        // growth in the temp folder.
        if let Some(error) = failure {
            use std::io::Write as _;
            let _ = writeln!(
                std::io::stderr(),
                "TempDir left {} behind: {error}",
                self.root.display()
            );
        }
    }
}

/// A service on a loopback port, stopped when this guard drops, and the folder it serves.
///
/// The store the service keeps open in that folder is what stops a removal on Windows, so
/// the runtime stops first and the folder is removed after it, the way the integration
/// fixtures declare their `TempDir` after the service.
pub(super) struct Server {
    port: u16,
    /// Told to the serving task when this guard drops: it ends the accept loop, and
    /// dropping that future takes every connection task with the runtime that runs them.
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
    /// Declared last, so it drops last: removed once the store is closed.
    _folder: TempDir,
}

impl Server {
    /// Serves `app` on a free loopback port until this guard drops, and owns `folder`.
    pub(super) fn start(app: Router, folder: TempDir) -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a free loopback port");
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let thread = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("a test runtime");
            runtime.block_on(async move {
                let listener =
                    tokio::net::TcpListener::from_std(listener).expect("a loopback listener");
                tokio::select! {
                    _ = std::future::IntoFuture::into_future(axum::serve(listener, app)) => {}
                    _ = stopped => {}
                }
            });
        });
        Self {
            port,
            stop: Some(stop),
            thread: Some(thread),
            _folder: folder,
        }
    }

    /// The port the service listens on.
    pub(super) fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // The send fails only once the serving task has returned, which is still stopped.
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        // The folder drops here, after the runtime took the store with it.
    }
}

/// A running route-test service on a free loopback port, with its `Core`, temp directory,
/// registered route table, and bearer token.
pub(super) struct Served {
    pub(super) port: u16,
    pub(super) core: Arc<Core>,
    pub(super) dir: PathBuf,
    pub(super) routes: BTreeSet<(String, String)>,
    pub(super) token: String,
    _served: Server,
}

/// Default test access: bearer token `"token"` with the development person override enabled.
pub(super) fn default_access() -> Access {
    Access::new("token", vec![], None).with_dev_person_override(true)
}

/// Access requiring an explicit `x-orbyn-person` header matching `key`.
pub(super) fn person_access(key: &str) -> Access {
    Access::new("token", vec![], None).with_person_key(Some(key))
}

/// Starts a test service from an existing [`AppState`] and [`TempDir`].
pub(super) fn serve_with_state(
    state: AppState,
    folder: TempDir,
    token: impl Into<String>,
) -> Served {
    let dir = folder.path().to_owned();
    let core = state.core.clone();
    let app = router(state);
    let routes = registered(&app);
    let served = Server::start(app, folder);
    let port = served.port();
    Served {
        port,
        core,
        dir,
        routes,
        token: token.into(),
        _served: served,
    }
}

/// Starts a test service from an already-opened [`Core`] and [`TempDir`].
pub(super) fn serve_with_core(
    core: Arc<Core>,
    folder: TempDir,
    access: Access,
    remote: bool,
    token: impl Into<String>,
) -> Served {
    serve_with_state(
        AppState {
            core,
            claude_auth: Arc::new(
                orbyn_core::agents::driver::claude::account::auth::ClaudeAuthManager::new(),
            ),
            access: Arc::new(access),
            remote,
            ui_dir: None,
            images: Arc::new(orbyn_core::browser::remote_images::ImageProxy::default()),
        },
        folder,
        token,
    )
}

/// Starts a test service with a caller-configured [`CoreConfig`].
pub(super) fn serve_configured(
    name: &str,
    remote: bool,
    access: Access,
    token: impl Into<String>,
    configure: impl FnOnce(&Path, &mut CoreConfig),
) -> Served {
    let folder = TempDir::new(name);
    let dir = folder.path().to_owned();
    let mut config = CoreConfig::new(dir.clone(), "http://127.0.0.1:1".into());
    configure(&dir, &mut config);
    let core = Arc::new(Core::open(config).unwrap());
    serve_with_core(core, folder, access, remote, token)
}

/// Starts a test service with default access and the given `remote` flag.
pub(super) fn serve(name: &str, remote: bool) -> Served {
    serve_configured(name, remote, default_access(), "token", |_, _| {})
}

/// Starts a Crew test service (`crew_preview = preview`, `crew_confine_workers = false`)
/// with custom [`Access`].
pub(super) fn serve_crew_with(name: &str, preview: bool, remote: bool, access: Access) -> Served {
    serve_configured(name, remote, access, "token", |_, config| {
        config.crew_preview = preview;
        config.crew_confine_workers = false;
    })
}

/// Starts a Crew test service (`crew_preview = preview`, `crew_confine_workers = false`)
/// with default access.
pub(super) fn serve_crew(name: &str, preview: bool, remote: bool) -> Served {
    serve_crew_with(name, preview, remote, default_access())
}

impl Served {
    pub(super) fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    pub(super) fn dir(&self) -> &Path {
        &self.dir
    }

    pub(super) async fn call_raw(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        token: Option<&str>,
        person_key: Option<&str>,
        nonce: Option<&str>,
    ) -> (u16, Value, String) {
        let mut request = reqwest::Client::new().request(method.parse().unwrap(), self.url(path));
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        if let Some(key) = person_key {
            request = request.header("x-orbyn-person", key);
        }
        if let Some(nonce) = nonce {
            request = request.header("x-orbyn-confirm", nonce);
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        let parsed = serde_json::from_str(&text).unwrap_or(Value::Null);
        (status, parsed, text)
    }

    pub(super) async fn call_as(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        token: Option<&str>,
        person_key: Option<&str>,
    ) -> (u16, Value) {
        let (status, parsed, _) = self
            .call_raw(method, path, body, token, person_key, None)
            .await;
        (status, parsed)
    }

    pub(super) async fn call_with_nonce(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        nonce: Option<&str>,
    ) -> (u16, Value) {
        let (status, parsed, _) = self
            .call_raw(method, path, body, Some(&self.token), None, nonce)
            .await;
        (status, parsed)
    }

    pub(super) async fn call(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        self.call_as(method, path, body, Some(&self.token), None)
            .await
    }

    pub(super) async fn get(&self, path: &str) -> (u16, Value) {
        self.call("GET", path, None).await
    }

    pub(super) async fn post(&self, path: &str) -> (u16, Value) {
        self.call("POST", path, None).await
    }

    pub(super) async fn post_json(&self, path: &str, body: Value) -> (u16, Value) {
        self.call("POST", path, Some(body)).await
    }

    pub(super) async fn post_person(&self, path: &str, person_key: Option<&str>) -> (u16, Value) {
        self.call_as("POST", path, None, Some(&self.token), person_key)
            .await
    }

    pub(super) async fn post_json_person(
        &self,
        path: &str,
        body: Value,
        person_key: Option<&str>,
    ) -> (u16, Value) {
        self.call_as("POST", path, Some(body), Some(&self.token), person_key)
            .await
    }

    pub(super) async fn call_person(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        person: bool,
    ) -> (u16, Value) {
        self.call_as(
            method,
            path,
            body,
            Some(&self.token),
            person.then_some("person-key"),
        )
        .await
    }
}

pub(super) struct ProviderServed {
    pub(super) inner: Served,
    pub(super) provider_home: PathBuf,
    person_key: &'static str,
}

impl std::ops::Deref for ProviderServed {
    type Target = Served;
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

pub(super) fn serve_provider(
    prefix: &str,
    remote: bool,
    stub_programs: bool,
    create_provider_home: bool,
) -> ProviderServed {
    const KEY: &str = "the-key";
    let folder = TempDir::new(prefix);
    let dir = folder.path().to_owned();
    let provider_home = dir.join("provider-home");
    if create_provider_home {
        std::fs::create_dir_all(&provider_home).unwrap();
    }
    let mut config = CoreConfig::new(dir, "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.known_engine_ids = Some(Vec::new());
    if stub_programs {
        config.engines.claude_program = folder
            .path()
            .join("no-claude")
            .to_string_lossy()
            .into_owned();
        config.engines.codex_program = folder
            .path()
            .join("no-codex")
            .to_string_lossy()
            .into_owned();
    }
    if create_provider_home {
        config.provider_home = Some(provider_home.clone());
    }
    let memory = Arc::new(orbyn_core::credentials::MemoryBackend::default());
    let core = Arc::new(Core::open(config).unwrap().with_credentials(
        orbyn_core::credentials::Credentials::new(memory, orbyn_core::credentials::DEV_SERVICE),
    ));
    let inner = serve_with_core(core, folder, person_access(KEY), remote, "token");
    ProviderServed {
        inner,
        provider_home,
        person_key: KEY,
    }
}

impl ProviderServed {
    pub(super) async fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        person: bool,
    ) -> (u16, Value, String) {
        self.inner
            .call_raw(
                method,
                path,
                body,
                Some("token"),
                person.then_some(self.person_key),
                None,
            )
            .await
    }

    pub(super) fn codex_config(&self) -> PathBuf {
        self.provider_home.join(".codex").join("config.toml")
    }
}
