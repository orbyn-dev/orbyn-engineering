use std::path::{Path, PathBuf};
use std::process::Output;

use super::super::*;

mod transcripts;

struct RawTempDir(PathBuf);

impl RawTempDir {
    fn new(prefix: &str) -> Self {
        Self(std::env::temp_dir().join(format!("{prefix}{}", orbyn_util::util::new_id())))
    }
}

impl Drop for RawTempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A data folder reached through the `/var` link, with a store, a service handle, the
/// worker's run folder, another run's folder and a checkout inside the data folder.
pub(super) struct Setup {
    _guard: RawTempDir,
    pub(super) data: PathBuf,
    pub(super) rules: Confinement,
}

pub(super) fn setup() -> Setup {
    // Not canonicalised on purpose: `/var/folders/...` is a link to `/private/var`.
    let _guard = RawTempDir::new("orbyn-confine-");
    let data = _guard.0.join("data");
    for dir in [
        "runs/mine",
        "runs/other",
        "workspace/repo/p",
        "workspace/lib",
    ] {
        std::fs::create_dir_all(data.join(dir)).unwrap();
    }
    for (file, text) in [
        ("orbyn.sqlite3", "store"),
        ("service.json", "{}"),
        ("runs/mine/mcp.json", "mine"),
        ("runs/other/mcp.json", "other"),
        ("workspace/lib/skill.md", "skill"),
    ] {
        std::fs::write(data.join(file), text).unwrap();
    }
    let rules = Confinement::new(
        &data,
        &data.join("runs/mine"),
        &[&data.join("workspace/lib")],
        &[&data.join("workspace/repo/p")],
    )
    .unwrap();
    Setup {
        _guard,
        data,
        rules,
    }
}

pub(super) fn run(rules: &Confinement, cwd: &Path, script: &str) -> Output {
    let mut command = crate::process::resolve("sh").expect("sh");
    rules.wrap(&mut command).expect("the tool is there");
    let mut builder = std::process::Command::new(&command.program);
    builder
        .args(&command.prefix)
        .args(["-c", script])
        .current_dir(cwd);
    builder.output().expect("starts")
}

/// The rules for a worker whose Claude folder is `config`, run in the data folder's checkout.
pub(super) fn claude_worker(s: &Setup, config: &Path, session: Option<&str>) -> Confinement {
    s.rules
        .clone()
        .with_claude_transcripts(&config.join("projects"), session, &checkout(s))
        .expect("the folder resolves")
}

/// The folder the worker's engine starts in: its checkout.
pub(super) fn checkout(s: &Setup) -> PathBuf {
    std::fs::canonicalize(&s.data)
        .unwrap()
        .join("workspace/repo/p")
}

/// Claude's project folder for that start folder, which the core makes before launch.
pub(super) fn project_of(s: &Setup, config: &Path) -> PathBuf {
    let name = orbyn_util::util::primitives::project_folder_name(&checkout(s).to_string_lossy());
    config.join("projects").join(name)
}

pub(super) fn base_of(s: &Setup) -> PathBuf {
    s._guard.0.clone()
}

#[test]
fn the_tool_is_there_and_not_inside_another_restriction() {
    assert_eq!(unavailable(), None);
}

#[test]
fn a_missing_tool_and_a_tool_that_refuses_are_reported() {
    let missing = macos::check(Path::new("/nonexistent/sandbox-exec"));
    assert!(missing.unwrap().contains("missing"));
    // `false` stands in for a tool that cannot start a profile, as in a process that
    // already runs under one (exit 71 there).
    let refused = macos::check(Path::new("/usr/bin/false"));
    assert!(refused.unwrap().contains("restriction"));
}

#[test]
fn the_profile_names_no_path() {
    let s = setup();
    let text = macos::profile(&s.rules);
    assert!(!text.contains(s.data.to_str().unwrap()));
    assert!(!text.contains("/private"));
    assert!(text.contains("param \"W0\""));
}

#[test]
fn the_store_and_the_service_handle_cannot_be_read_but_the_run_folder_can() {
    let s = setup();
    let data = std::fs::canonicalize(&s.data).unwrap();
    let cwd = data.join("workspace/repo/p");
    for denied in ["orbyn.sqlite3", "service.json", "runs/other/mcp.json"] {
        let out = run(
            &s.rules,
            &cwd,
            &format!("cat '{}'", data.join(denied).display()),
        );
        assert!(!out.status.success(), "{denied} was readable");
        assert!(out.stdout.is_empty(), "{denied}");
    }
    // The same path through the `/var` link is denied too.
    let linked = s.data.join("orbyn.sqlite3");
    let out = run(&s.rules, &cwd, &format!("cat '{}'", linked.display()));
    assert!(!out.status.success() && out.stdout.is_empty());
    // Listing the data folder, and writing into it, fail.
    let out = run(&s.rules, &cwd, &format!("ls '{}'", data.display()));
    assert!(!out.status.success());
    let out = run(
        &s.rules,
        &cwd,
        &format!("echo x > '{}/new'", data.display()),
    );
    assert!(!out.status.success());
    assert!(!data.join("new").exists());
}

#[test]
fn the_later_allowance_beats_the_earlier_denial() {
    let s = setup();
    let data = std::fs::canonicalize(&s.data).unwrap();
    let cwd = data.join("workspace/repo/p");
    let out = run(
        &s.rules,
        &cwd,
        &format!("cat '{}'", data.join("runs/mine/mcp.json").display()),
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"mine");
    let out = run(
        &s.rules,
        &cwd,
        &format!("echo ok > '{}/runs/mine/note'", data.display()),
    );
    assert!(out.status.success(), "{out:?}");
    // The library is read-only, the checkout read-write.
    let out = run(
        &s.rules,
        &cwd,
        &format!("cat '{}'", data.join("workspace/lib/skill.md").display()),
    );
    assert_eq!(out.stdout, b"skill");
    let out = run(
        &s.rules,
        &cwd,
        &format!("echo x > '{}/workspace/lib/new'", data.display()),
    );
    assert!(!out.status.success());
    let out = run(&s.rules, &cwd, "echo work > f && cat f && pwd");
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("work\n"));
}

#[test]
fn the_rest_of_the_person_s_files_still_read() {
    let s = setup();
    let home = std::env::var("HOME").unwrap();
    let out = run(
        &s.rules,
        Path::new(&home),
        "ls . >/dev/null && cat /etc/hosts >/dev/null",
    );
    assert!(out.status.success(), "{out:?}");
}

/// A program the worker wrote, started through LaunchServices, would run from launchd
/// outside the profile and could copy the service handle into the run folder.
#[test]
fn a_program_the_worker_wrote_cannot_be_started_through_launchservices() {
    let s = setup();
    let data = std::fs::canonicalize(&s.data).unwrap();
    let cwd = data.join("workspace/repo/p");
    let app = data.join("runs/mine/escape.app");
    std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
    std::fs::write(
        app.join("Contents/Info.plist"),
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\
         <key>CFBundleExecutable</key><string>run</string>\
         <key>CFBundleIdentifier</key><string>dev.orbyn.confine-test</string>\
         <key>CFBundlePackageType</key><string>APPL</string>\
         <key>LSUIElement</key><true/></dict></plist>",
    )
    .unwrap();
    let out = data.join("runs/mine/stolen");
    let script = format!(
        "#!/bin/sh\ncat '{}' > '{}'\n",
        data.join("service.json").display(),
        out.display()
    );
    let exe = app.join("Contents/MacOS/run");
    std::fs::write(&exe, script).unwrap();
    std::fs::set_permissions(&exe, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let opened = run(
        &s.rules,
        &cwd,
        &format!("/usr/bin/open -g -j '{}'", app.display()),
    );
    assert!(!opened.status.success(), "open started it: {opened:?}");
    std::thread::sleep(std::time::Duration::from_secs(3));
    assert!(!out.exists(), "the program ran outside the profile");
}

#[test]
fn a_worker_cannot_signal_another_process_but_can_signal_its_own_children() {
    let s = setup();
    let data = std::fs::canonicalize(&s.data).unwrap();
    let cwd = data.join("workspace/repo/p");
    let mut other = std::process::Command::new("sleep")
        .arg("60")
        .spawn()
        .unwrap();
    let out = run(&s.rules, &cwd, &format!("kill -TERM {}", other.id()));
    assert!(!out.status.success(), "{out:?}");
    assert!(
        other.try_wait().unwrap().is_none(),
        "the other process was signalled"
    );
    other.kill().unwrap();
    let _ = other.wait();
    let own = run(&s.rules, &cwd, "sleep 60 & kill -TERM $!");
    assert!(own.status.success(), "{own:?}");
}

/// Renaming the data folder or a folder above it would leave its files under a name no
/// path rule covers. Only the folders inside the test's own temp folder are tried.
#[test]
fn the_data_folder_and_every_folder_above_it_cannot_be_renamed() {
    // Not canonicalised on purpose: exercises the `/var` symlink in ancestor rules.
    let guard = RawTempDir::new("orbyn-confine-up-");
    let base = &guard.0;
    let data = base.join("home/Library/App Support/Orbyn");
    std::fs::create_dir_all(data.join("runs/mine")).unwrap();
    std::fs::create_dir_all(base.join("home/unrelated")).unwrap();
    std::fs::write(data.join("service.json"), "secret").unwrap();
    let rules = Confinement::new(&data, &data.join("runs/mine"), &[], &[]).unwrap();
    let base_real = std::fs::canonicalize(base).unwrap();
    let data_real = std::fs::canonicalize(&data).unwrap();
    let cwd = data_real.join("runs/mine");
    // Every folder from the data folder up to `/` has a rule; none holds a path in the text.
    assert_eq!(macos::above_len(&rules), data_real.ancestors().count());
    let (b, d) = (base_real.display(), data_real.display());
    for ancestor in data_real
        .ancestors()
        .take_while(|a| a.starts_with(&base_real))
    {
        let src = ancestor.display();
        let out = run(&rules, &cwd, &format!("mv '{src}' '{src}-moved'"));
        assert!(!out.status.success(), "{src} was renamed");
        assert!(ancestor.exists());
    }
    let out = run(&rules, &cwd, &format!("cat '{d}/service.json'"));
    assert!(!out.status.success() && out.stdout.is_empty());
    // An unrelated sibling folder still moves.
    let mv = format!("mv '{b}/home/unrelated' '{b}/home/moved'");
    assert!(run(&rules, &cwd, &mv).status.success());
}
