use std::sync::Arc;
use std::time::Duration;

use orbyn_computer::{FakeDesktopDriver, NativeApp, NativeWindow, Rect};
use orbyn_contracts::PermissionMode;

use super::{ComputerConfig, ComputerGateway, LocalBackend};
use crate::governance::approvals::{ApprovalGate, RunScope};
use crate::store::{Admission, NewProject, NewThread, Store};
use crate::testing::TempDir;

pub(super) struct FixtureParts {
    pub(super) _dir: TempDir,
    pub(super) store: Arc<Store>,
    pub(super) gate: Arc<ApprovalGate>,
    pub(super) scope: RunScope,
}

pub(super) fn fixture_parts(path: &str, name: &str, title: &str) -> FixtureParts {
    let dir = TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("db"), "e").unwrap());
    let project = store
        .add_project(NewProject {
            path,
            name,
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    store.trust_project(&project.id, "t").unwrap();
    let thread = store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: title.into(),
            engine: "fake".into(),
            model: None,
            cwd: path.into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let run = store
        .admit_run(Admission {
            thread_id: &thread.id,
            prompt: "p",
            actor: "t",
        })
        .unwrap();
    store.mark_starting(&run.id).unwrap();
    store.mark_running(&run.id).unwrap();
    let gate = Arc::new(ApprovalGate::new(store.clone(), Duration::from_secs(5)));
    FixtureParts {
        _dir: dir,
        store,
        gate,
        scope: RunScope {
            run_id: run.id,
            thread_id: thread.id,
            project_id: project.id,
            engine: "fake".into(),
            family: "fake".into(),
            write_scope: None,
            mode: PermissionMode::Supervised,
        },
    }
}

pub(super) struct SafariGateway {
    pub(super) parts: FixtureParts,
    pub(super) driver: Arc<FakeDesktopDriver>,
    pub(super) gateway: ComputerGateway,
}

pub(super) fn safari_gateway(
    path: &str,
    name: &str,
    title: &str,
    pid: u32,
    window_title: &str,
) -> SafariGateway {
    let parts = fixture_parts(path, name, title);
    let driver = Arc::new(FakeDesktopDriver::new());
    driver.add_app(NativeApp {
        id: "com.apple.Safari".into(),
        name: "Safari".into(),
        pid,
        bundle_id: Some("com.apple.Safari".into()),
        icon_png: None,
        is_active: true,
    });
    driver.add_window(NativeWindow {
        id: 42,
        app_id: "com.apple.Safari".into(),
        pid,
        title: window_title.into(),
        bounds: Rect::new(0.0, 0.0, 1200.0, 800.0),
        is_focused: true,
        is_minimized: false,
    });
    let backend = Arc::new(LocalBackend::with_driver(
        ComputerConfig::default(),
        driver.clone(),
    ));
    let gateway = ComputerGateway::new(parts.store.clone(), parts.gate.clone(), backend);
    SafariGateway {
        parts,
        driver,
        gateway,
    }
}
