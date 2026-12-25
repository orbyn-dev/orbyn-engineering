//! Clean-install and offline skills distribution integration checks.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::support;
use serde_json::{Value, json};
use support::{Options, Service, TempDir, canonical, poll_until, run_git, text_of};

const BUNDLED_REV: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678";
const LEAKS: &[&str] = &[
    "/Users/",
    "orbyn-references",
    "output/",
    "orbyn-engineering-wt",
];

fn assert_no_leaks(label: &str, payload: &str) {
    for needle in LEAKS {
        assert!(!payload.contains(needle), "{label} leaked `{needle}`");
    }
}

fn snap(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let (mut out, mut stack) = (Vec::new(), vec![root.to_path_buf()]);
    while let Some(dir) = stack.pop() {
        for e in fs::read_dir(&dir).unwrap().flatten() {
            let p = e.path();
            if p.ends_with(".git/objects") || p.ends_with(".git/refs/orbyn") {
                continue;
            }
            if e.file_type().unwrap().is_dir() {
                stack.push(p);
            } else {
                out.push((p.clone(), fs::read(&p).unwrap()));
            }
        }
    }
    out.sort();
    out
}

fn git_init_commit(root: &Path, msg: &str) {
    run_git(root, &["init", "-q", "-b", "main"]);
    run_git(root, &["config", "user.email", "dev@example.test"]);
    run_git(root, &["config", "user.name", "Tester"]);
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", msg]);
}

fn push_commit(work: &Path, msg: &str) -> String {
    run_git(work, &["add", "."]);
    run_git(work, &["commit", "-q", "-m", msg]);
    run_git(work, &["push", "-q", "origin", "main"]);
    let out = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(work)
        .output()
        .unwrap();
    assert!(out.status.success());
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn write_skill(root: &Path, name: &str, desc: &str, body: &str) {
    let dir = root.join("skills").join(name);
    fs::create_dir_all(&dir).unwrap();
    let md = format!("---\nname: {name}\ndescription: \"{desc}\"\n---\n\n# {name}\n{body}\n");
    fs::write(dir.join("SKILL.md"), md).unwrap();
}

fn customer_repo(root: &Path) -> (PathBuf, Vec<(PathBuf, Vec<u8>)>) {
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("README.md"), "# Customer App\n").unwrap();
    fs::write(root.join("src/lib.rs"), "pub fn answer() -> u32 { 42 }\n").unwrap();
    git_init_commit(root, "initial");
    let p = canonical(root);
    (p.clone(), snap(&p))
}

fn bundled_library(dir: &Path, revision: &str) -> PathBuf {
    let (src, bundle) = (dir.join("bundle-src"), dir.join("bundle"));
    fs::create_dir_all(&bundle).unwrap();
    let big = src.join("skills/oversized-skill");
    for d in [big.join("references"), big.join("scripts")] {
        fs::create_dir_all(d).unwrap();
    }
    fs::write(src.join("AGENTS.md"), "# Bundled policy\n").unwrap();
    fs::write(src.join(".gitignore"), "/repo/\n").unwrap();
    let mut cat: Vec<Value> = (0..49)
        .map(|i| {
            let name = format!("skill-{i:02}");
            write_skill(&src, &name, "Bundled skill", "ok");
            json!({ "name": name, "category": "Engineering practice" })
        })
        .collect();
    write_skill(&src, "oversized-skill", "135 files", "big-root-ok");
    for i in 1..=133 {
        let p = big.join(format!("references/ref-{i:03}.md"));
        fs::write(p, format!("reference-marker-{i:03}\n")).unwrap();
    }
    fs::write(big.join("scripts/helper.sh"), "#!/bin/sh\necho helper-ok\n").unwrap();
    fs::write(big.join("scripts/check.txt"), "script-check-ok\n").unwrap();
    cat.push(json!({ "name": "oversized-skill", "category": "Engineering practice" }));
    let cat_s = json!({ "skills": cat }).to_string();
    fs::write(src.join("skills/catalog.json"), cat_s).unwrap();
    #[cfg(unix)]
    for host in [".claude", ".agents"] {
        let links = src.join(host).join("skills");
        fs::create_dir_all(&links).unwrap();
        for entry in &cat {
            let name = entry["name"].as_str().unwrap();
            let dst = format!("../../skills/{name}");
            std::os::unix::fs::symlink(dst, links.join(name)).unwrap();
        }
    }
    git_init_commit(&src, "bundle");
    let tar = bundle.join("library.tar");
    let t = tar.to_str().unwrap();
    run_git(&src, &["archive", "--format=tar", "-o", t, "HEAD"]);
    fs::write(bundle.join("REVISION"), format!("{revision}\n")).unwrap();
    fs::remove_dir_all(&src).unwrap();
    bundle
}

fn bare_upstream(dir: &Path) -> (PathBuf, PathBuf, String) {
    let bare = dir.join("upstream.git");
    fs::create_dir_all(&bare).unwrap();
    run_git(&bare, &["init", "--bare", "-q", "-b", "main"]);
    let work = support::library(&dir.join("upstream-work"));
    fs::create_dir_all(work.join("skills/how/references")).unwrap();
    write_skill(&work, "how", "Trace behavior", "v1-body-marker");
    fs::write(work.join("skills/how/references/guide.md"), "v1-guide\n").unwrap();
    run_git(&work, &["remote", "add", "origin", bare.to_str().unwrap()]);
    (canonical(bare), work.clone(), push_commit(&work, "v1"))
}

#[cfg(unix)]
fn symlink_secret(dir: &Path, dst: &Path, token: &str) {
    let secret = dir.join("outside-secret.txt");
    fs::write(&secret, format!("{token}\n")).unwrap();
    let _ = fs::remove_file(dst);
    std::os::unix::fs::symlink(&secret, dst).unwrap();
}

fn start_clean(dir: &Path, extra: &[(&str, &str)]) -> Service {
    let (home, data) = (dir.join("home"), dir.join("data"));
    let (cfg, local, app) = (home.join("xdg-cfg"), home.join("local"), home.join("app"));
    let (codex, claude) = (home.join("codex"), home.join("claude"));
    for d in [&home, &cfg, &local, &app, &codex, &claude] {
        fs::create_dir_all(d).unwrap();
    }
    let s = |p: &Path| p.to_str().unwrap().to_owned();
    let mut env = vec![
        ("HOME".into(), s(&home)),
        ("USERPROFILE".into(), s(&home)),
        ("LOCALAPPDATA".into(), s(&local)),
        ("APPDATA".into(), s(&app)),
        ("XDG_CONFIG_HOME".into(), s(&cfg)),
        ("XDG_DATA_HOME".into(), s(&local)),
        ("CODEX_HOME".into(), s(&codex)),
        ("CLAUDE_CONFIG_DIR".into(), s(&claude)),
        ("ORBYN_DATA_DIR".into(), s(&data)),
        ("ORBYN_OFFLINE".into(), "1".into()),
    ];
    for (key, fallback) in [
        ("ORBYN_LIBRARY_BUNDLE", s(&dir.join("no-bundle"))),
        ("ORBYN_WORKSPACE_URL", String::new()),
    ] {
        if !extra.iter().any(|&(k, _)| k == key) {
            env.push((key.into(), fallback));
        }
    }
    env.extend(extra.iter().map(|&(k, v)| (k.into(), v.into())));
    Service::start(&data, Options { env, args: vec![] })
}

async fn add_trusted(svc: &Service, path: &Path) -> String {
    let (code, body) = svc.send("/api/projects/add", json!({ "path": path })).await;
    assert_eq!(code, 201, "{body}");
    let p = body.get("project").unwrap_or(&body);
    let id = p["id"].as_str().unwrap().to_owned();
    let url = format!("/api/projects/{id}/trust");
    assert_eq!(svc.send(&url, json!({})).await.0, 200);
    id
}

async fn mcp(svc: &Service, proj: &str, tool: &str, args: Value) -> (String, Vec<Value>) {
    let th = svc.thread(proj, "codex").await;
    let prompt = format!("[mcp-call:{tool}]{args}[/mcp-call]");
    svc.admit(&th, &prompt).await;
    assert_eq!(svc.finished(&th).await, "completed");
    let ev = svc.all_events(&th).await;
    (text_of(&ev), ev)
}

async fn load_ok(svc: &Service, proj: &str, name: &str, file: Option<&str>, want: &str) {
    let mut args = json!({ "name": name });
    if let Some(f) = file {
        args["file"] = json!(f);
    }
    let (txt, _) = mcp(svc, proj, "skill_load", args).await;
    assert!(txt.contains("tool error=false") && txt.contains(want));
    assert_no_leaks("skill_load", &txt);
}

async fn load_err(svc: &Service, proj: &str, name: &str, file: &str, secret: &str) {
    let args = json!({ "name": name, "file": file });
    let (txt, ev) = mcp(svc, proj, "skill_load", args).await;
    assert!(txt.contains("tool error=true") && !txt.contains(secret));
    let unavail = ev.iter().any(|e| e["event"]["name"] == "skill.unavailable");
    assert!(unavail, "{file}");
}

async fn apply_upd(svc: &Service) -> (u16, Value) {
    let body = json!({ "apply": true });
    svc.send("/api/workspace/update", body).await
}

async fn ws_rev(svc: &Service) -> String {
    let ws = svc.json("/api/workspace").await;
    ws["library"]["revision"].as_str().unwrap().to_owned()
}

async fn assert_corrupt(svc: &Service, proj: &str, kept: &str) {
    assert!((400..500).contains(&apply_upd(svc).await.0));
    assert_eq!(ws_rev(svc).await, kept);
    load_ok(svc, proj, "how", None, "v2-body-marker").await;
}

#[tokio::test]
async fn clean_offline_bundled_install_serves_50_skills_and_files_past_128_without_leaks() {
    let dir = TempDir::new();
    let bundle = bundled_library(dir.path(), BUNDLED_REV);
    let (customer, before) = customer_repo(&dir.path().join("customer-app"));
    let b = bundle.to_str().unwrap();
    let mut extra = vec![("ORBYN_LIBRARY_BUNDLE", b)];
    if cfg!(unix) {
        extra.push(("PATH", "/usr/bin:/bin"));
    }
    let svc = start_clean(dir.path(), &extra);
    let ws = svc.json("/api/workspace").await;
    assert!(ws["configured"] == true && ws["library"]["snapshot"] == true);
    assert!(ws["library"]["revision"] == BUNDLED_REV && ws["library"]["upstream"].is_null());
    assert_no_leaks("/api/workspace", &ws.to_string());
    let skills = svc.json("/api/skills").await;
    assert_eq!(skills["digest"], BUNDLED_REV);
    assert_eq!(skills["skills"].as_array().unwrap().len(), 50);
    assert_no_leaks("/api/skills", &skills.to_string());
    let proj = add_trusted(&svc, &customer).await;
    let (search, _) = mcp(&svc, &proj, "skill_search", json!({ "query": "oversized" })).await;
    assert!(search.contains("tool error=false") && search.contains("oversized-skill"));
    assert_no_leaks("skill_search", &search);
    for (file, want) in [
        (None, "big-root-ok"),
        (Some("references/ref-127.md"), "reference-marker-127"),
        (Some("references/ref-128.md"), "reference-marker-128"),
        (Some("references/ref-129.md"), "reference-marker-129"),
        (Some("references/ref-132.md"), "reference-marker-132"),
        (Some("scripts/helper.sh"), "helper-ok"),
    ] {
        load_ok(&svc, &proj, "oversized-skill", file, want).await;
    }
    #[cfg(unix)]
    {
        let lib = PathBuf::from(ws["library"]["path"].as_str().unwrap());
        let dst = lib.join("skills/oversized-skill/references/ref-001.md");
        symlink_secret(dir.path(), &dst, "TOP_SECRET_SNAPSHOT_TOKEN");
        let f = "references/ref-001.md";
        load_err(&svc, &proj, "oversized-skill", f, "TOP_SECRET").await;
    }
    assert_eq!(snap(&customer), before);
}

#[tokio::test]
async fn unbundled_offline_upstream_corrupt_updates_escapes_and_rollback_restart() {
    let dir = TempDir::new();
    let (customer, before) = customer_repo(&dir.path().join("customer-app"));
    let (bare, work, v1) = bare_upstream(dir.path());
    let launches = dir.path().join("launches");
    let lf = launches.to_str().unwrap();
    let svc = start_clean(dir.path(), &[("ORBYN_FAKE_LAUNCH_FILE", lf)]);
    assert_eq!(ws_rev(&svc).await, "unbundled");
    let empty = svc.json("/api/skills").await;
    assert!(empty["skills"].as_array().unwrap().is_empty());
    assert_eq!(snap(&customer), before);
    let proj = add_trusted(&svc, &customer).await;
    let setup = json!({ "url": bare });
    let (code, conn) = svc.send("/api/workspace/setup", setup).await;
    assert_eq!(code, 200, "{conn}");
    assert!(conn["library"]["snapshot"].is_null() && conn["library"]["revision"] == v1);
    let lib = PathBuf::from(conn["library"]["path"].as_str().unwrap());
    let _ = &lib;
    load_ok(&svc, &proj, "how", None, "v1-body-marker").await;
    for (traversal, secret) in [
        ("../../AGENTS.md", "shared policy"),
        ("../how/SKILL.md", "v1-body-marker"),
    ] {
        load_err(&svc, &proj, "how", traversal, secret).await;
    }
    #[cfg(unix)]
    {
        let esc = lib.join("skills/how/references/escape.md");
        symlink_secret(dir.path(), &esc, "TOP_SECRET_OUTSIDE_TOKEN");
        load_err(&svc, &proj, "how", "references/escape.md", "TOP_SECRET").await;
        fs::remove_file(&esc).unwrap();
    }
    let guide = work.join("skills/how/references/guide.md");
    let file = Some("references/guide.md");
    write_skill(
        &work,
        "how",
        "Trace behavior",
        "v2-body-marker [Guide](references/guide.md)",
    );
    fs::write(&guide, "v2-guide\n").unwrap();
    let v2 = push_commit(&work, "v2");
    assert_eq!(apply_upd(&svc).await.1["revision"], v2);
    load_ok(&svc, &proj, "how", file, "v2-guide").await;

    // Only the linked file disappears. Restart before any read can repair the failed publication.
    fs::remove_file(&guide).unwrap();
    push_commit(&work, "missing-required-guide");
    let (status, error) = apply_upd(&svc).await;
    assert_eq!(status, 400, "{error}");
    assert_eq!(error["code"], "invalid_input");
    assert!(
        error["message"]
            .as_str()
            .is_some_and(|s| s.contains("missing asset skills/how/references/guide.md")),
        "{error}"
    );
    let svc = svc.restart();
    load_ok(&svc, &proj, "how", file, "v2-guide").await;
    assert_eq!(ws_rev(&svc).await, v2);
    assert_eq!(svc.json("/api/skills").await["digest"], v2);
    fs::write(&guide, "v2-guide\n").unwrap();

    let valid_cat = fs::read_to_string(work.join("skills/catalog.json")).unwrap();
    fs::write(work.join("skills/catalog.json"), r#"{"skills":["#).unwrap();
    push_commit(&work, "corrupt-catalog");
    assert_corrupt(&svc, &proj, &v2).await;
    fs::write(work.join("skills/catalog.json"), &valid_cat).unwrap();
    #[cfg(unix)]
    {
        let esc = work.join("skills/how/escape.md");
        std::os::unix::fs::symlink("../../../outside.txt", &esc).unwrap();
        push_commit(&work, "corrupt-symlink");
        assert_corrupt(&svc, &proj, &v2).await;
        fs::remove_file(&esc).unwrap();
    }
    write_skill(&work, "how", "Trace behavior", "v3-active-marker");
    let v3 = push_commit(&work, "v3");
    let turns = || {
        svc.launches()
            .iter()
            .filter(|r| r["mode"] == "codex-turn")
            .count()
    };
    let t0 = turns();
    let hang = svc.thread(&proj, "codex").await;
    let run = svc.admit(&hang, "[hang]").await;
    let wait = poll_until(Duration::from_secs(30), || async {
        (turns() > t0).then_some(())
    });
    wait.await.expect("hanging turn should start");
    let (busy, body) = apply_upd(&svc).await;
    assert_eq!((busy, body["code"].as_str()), (409, Some("runs_active")));
    let cancel = format!("/api/runs/{run}/cancel");
    svc.send(&cancel, json!({})).await;
    svc.finished(&hang).await;
    assert_eq!(apply_upd(&svc).await.1["revision"], v3);
    let rb = svc.send("/api/workspace/rollback", json!({})).await.1;
    assert_eq!(rb["revision"], v2);
    let svc = svc.restart();
    assert_eq!(ws_rev(&svc).await, v2);
    assert_eq!(svc.json("/api/skills").await["digest"], v2);
    load_ok(&svc, &proj, "how", None, "v2-body-marker").await;
    assert_eq!(snap(&customer), before);
}
