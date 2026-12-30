use std::path::{Component, Path};
use std::process::Stdio;

use orbyn_contracts::{TimeMachineCheckOutcome as Out, TimeMachineVerifyProfile};
use tokio::sync::watch;
use tokio::time::Instant;

use super::git::bounded;
use crate::crew::verification::{cargo_tests_passed, node_tests_passed};
use crate::error::CoreError;
use crate::host::process::{CappedOutputError, ManagedChild, ResolvedCommand, resolve};
use crate::redaction::Redactor;

const VERIFY_OUTPUT_CAP: usize = 256 * 1024;
const MAX_VERIFY_FILES: usize = 64;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct VerificationResult {
    pub(super) build_status: Out,
    pub(super) test_status: Out,
    pub(super) behaviorally_verified: bool,
    pub(super) unresolved_dependencies: Vec<String>,
    pub(super) verification_commands: Vec<String>,
}

struct Ctx<'a> {
    dir: &'a Path,
    dl: Instant,
    cancel: &'a mut watch::Receiver<bool>,
    cmds: Vec<String>,
    deps: Vec<String>,
}

impl Ctx<'_> {
    fn finish(self, b: Out, t: Out) -> VerificationResult {
        VerificationResult {
            behaviorally_verified: b == Out::Passed && t == Out::Passed,
            build_status: b,
            test_status: t,
            unresolved_dependencies: self.deps,
            verification_commands: self.cmds,
        }
    }

    fn unsup(mut self, why: &str) -> VerificationResult {
        self.deps.push(why.into());
        self.finish(Out::Unsupported, Out::Unsupported)
    }

    fn note(&mut self, label: &str, suffix: &str) {
        let clean = Redactor::locked().dotted(label);
        self.cmds.push(format!("{clean} ({suffix})"));
    }
}

pub(super) async fn run_verification(
    profile: TimeMachineVerifyProfile,
    dir: &Path,
    paths: &[String],
    dl: Instant,
    cancel: &mut watch::Receiver<bool>,
) -> VerificationResult {
    let ctx = Ctx {
        dir,
        dl,
        cancel,
        cmds: vec![],
        deps: vec![],
    };
    match profile {
        TimeMachineVerifyProfile::None => VerificationResult::default(),
        TimeMachineVerifyProfile::NodeTest => run_node_test(ctx, paths).await,
        TimeMachineVerifyProfile::CargoCheckAndTest => run_cargo(ctx).await,
    }
}

async fn run_node_test(mut ctx: Ctx<'_>, paths: &[String]) -> VerificationResult {
    let js: Vec<&str> = paths
        .iter()
        .map(String::as_str)
        .filter(|r| [".mjs", ".js", ".cjs"].iter().any(|e| r.ends_with(e)) && safe_file(ctx.dir, r))
        .take(MAX_VERIFY_FILES)
        .collect();
    let tests: Vec<&str> = js.iter().copied().filter(|r| is_test_file(r)).collect();
    if js.is_empty() {
        return ctx.unsup("no JS/MJS files found in reconstructed checkout");
    }
    let Some(node) = resolve("node") else {
        return ctx.unsup("node binary unavailable on PATH");
    };
    for file in &js {
        let label = format!("node --check {file}");
        let build = run_step(&mut ctx, &node, &["--check", file], &label, &[]).await;
        if build != Out::Passed {
            return ctx.finish(build, Out::NotRun);
        }
    }
    if tests.is_empty() {
        ctx.deps
            .push("no Node test files found in reconstructed checkout".into());
        return ctx.finish(Out::Passed, Out::Unsupported);
    }
    let mut args = vec!["--test", "--test-reporter=tap"];
    args.extend(tests.iter().copied());
    let label = format!("node --test --test-reporter=tap {}", tests.join(" "));
    let test = run_step(&mut ctx, &node, &args, &label, &[]).await;
    ctx.finish(Out::Passed, test)
}

async fn run_cargo(mut ctx: Ctx<'_>) -> VerificationResult {
    if !ctx.dir.join("Cargo.toml").is_file() {
        return ctx.unsup("Cargo.toml not found in reconstructed checkout");
    }
    let Some(cargo) = resolve("cargo") else {
        return ctx.unsup("cargo binary unavailable on PATH");
    };
    let target = ctx.dir.parent().unwrap_or(ctx.dir).join("verify-target");
    let env = [("CARGO_TARGET_DIR", target.as_path())];
    let (ca, cl) = (
        ["check", "--offline", "--all-targets"],
        "cargo check --offline --all-targets",
    );
    let build = run_step(&mut ctx, &cargo, &ca, cl, &env).await;
    if build != Out::Passed {
        return ctx.finish(build, Out::NotRun);
    }
    let test = run_step(
        &mut ctx,
        &cargo,
        &["test", "--offline"],
        "cargo test --offline",
        &env,
    )
    .await;
    ctx.finish(build, test)
}

async fn run_step(
    ctx: &mut Ctx<'_>,
    bin: &ResolvedCommand,
    args: &[&str],
    label: &str,
    env: &[(&str, &Path)],
) -> Out {
    if *ctx.cancel.borrow() {
        return Out::NotRun;
    }
    let mut cmd = tokio::process::Command::new(&bin.program);
    cmd.args(&bin.prefix)
        .args(args)
        .current_dir(ctx.dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    crate::host::child_env::for_tool(cmd.as_std_mut());
    for (k, v) in env {
        cmd.env(k, v);
    }
    let child = match ManagedChild::spawn(cmd) {
        Ok(c) => c,
        Err(why) => {
            ctx.note(label, &format!("error: {}", why.public_message()));
            return Out::Unsupported;
        }
    };
    let dl = ctx.dl;
    let map_err = |e| match e {
        CappedOutputError::TooLarge => CoreError::Invalid("cap".into()),
        CappedOutputError::Io(io) => CoreError::Io(io),
    };
    let fut = async {
        child
            .output_capped(VERIFY_OUTPUT_CAP, VERIFY_OUTPUT_CAP)
            .await
            .map_err(map_err)
    };
    match bounded(fut, dl, ctx.cancel).await {
        Ok(Ok(d)) => {
            ctx.note(
                label,
                &d.status
                    .code()
                    .map_or_else(|| "signal".into(), |c| format!("exit {c}")),
            );
            if d.status.success() {
                let passed = match args.first().copied() {
                    Some("test") => cargo_tests_passed(&d.stdout),
                    Some("--test") => node_tests_passed(&d.stdout),
                    _ => true,
                };
                if !passed {
                    ctx.deps.push("no passing tests reported".into());
                    return Out::Unsupported;
                }
                return Out::Passed;
            }
            collect_unresolved(ctx.dir, label, &d.stdout, &d.stderr, &mut ctx.deps);
            Out::Failed
        }
        Ok(Err(why)) => {
            ctx.note(label, why);
            Out::TimedOut
        }
        Err(CoreError::Invalid(_)) => {
            ctx.note(label, "signal");
            collect_unresolved(
                ctx.dir,
                label,
                b"",
                b"verification output exceeded cap",
                &mut ctx.deps,
            );
            Out::Failed
        }
        Err(e) => {
            ctx.note(label, &format!("error: {e}"));
            Out::Unsupported
        }
    }
}

fn safe_file(dir: &Path, rel: &str) -> bool {
    let p = Path::new(rel);
    !rel.is_empty()
        && !rel.split('/').any(|s| s == "node_modules")
        && !rel.starts_with('-')
        && !p.is_absolute()
        && !p.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::Prefix(_) | Component::RootDir
            )
        })
        && dir
            .join(p)
            .symlink_metadata()
            .is_ok_and(|meta| meta.is_file())
}

fn is_test_file(rel: &str) -> bool {
    let p = Path::new(rel);
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let in_dir = p
        .components()
        .any(|c| matches!(c.as_os_str().to_str(), Some("test" | "tests" | "__tests__")));
    in_dir || name.contains(".test.") || name.contains(".spec.") || name.starts_with("test_")
}

fn collect_unresolved(
    dir: &Path,
    label: &str,
    stdout: &[u8],
    stderr: &[u8],
    out: &mut Vec<String>,
) {
    let dir_s = dir.to_string_lossy();
    let canon = std::fs::canonicalize(dir)
        .ok()
        .map(|p| p.to_string_lossy().into_owned());
    let (so, se) = (
        String::from_utf8_lossy(stdout),
        String::from_utf8_lossy(stderr),
    );
    let needles = "ERR_MODULE_NOT_FOUND|Cannot find module|does not provide an export named|is not defined|unresolved import|cannot find|error[E04";
    for line in se.lines().chain(so.lines()) {
        if out.len() >= 16 {
            break;
        }
        if needles.split('|').any(|m| line.contains(m)) {
            let mut s = line.trim().to_owned();
            for p in [Some(dir_s.as_ref()), canon.as_deref()]
                .into_iter()
                .flatten()
            {
                s = s
                    .replace(&format!("{p}/"), "")
                    .replace(&format!("{p}\\"), "")
                    .replace(p, "");
            }
            let msg: String = Redactor::locked().dotted(&s).chars().take(240).collect();
            if !msg.is_empty() && !out.contains(&msg) {
                out.push(msg);
            }
        }
    }
    if out.is_empty() {
        let fb = format!("{} failed verification", Redactor::locked().dotted(label));
        out.push(fb);
    }
}
