//! Spawning an engine with piped stdio: bounded line framing and a bounded
//! stderr tail used only for diagnostics.

use std::ffi::OsString;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use futures_util::stream::Stream;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{ChildStdin, ChildStdout};
use tokio_util::codec::{FramedRead, LinesCodec, LinesCodecError};

use crate::error::{CoreError, Result};
use crate::host::confine::Confinement;
use crate::host::process::{ManagedChild, ResolvedCommand, engine_command, resolve};
use crate::util::tail;

/// One protocol line. Engines can emit whole file contents in a single frame.
const MAX_LINE_BYTES: usize = 64 * 1024 * 1024;
const STDERR_TAIL_BYTES: usize = 8 * 1024;
const ONE_SHOT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);
const ONE_SHOT_BYTES: usize = 64 * 1024;

pub(crate) struct EngineProcess {
    pub child: ManagedChild,
    pub stdin: ChildStdin,
    pub stdout: ChildStdout,
    pub stderr: StderrTail,
}

/// A grandchild can hold stderr open long after the engine exits, so a final read
/// waits only this long.
const STDERR_DRAIN: std::time::Duration = std::time::Duration::from_millis(500);

#[derive(Clone)]
pub(crate) struct StderrTail {
    buffer: Arc<Mutex<String>>,
    drained: tokio::sync::watch::Sender<bool>,
    overflowed: Arc<AtomicBool>,
}

impl Default for StderrTail {
    fn default() -> Self {
        Self {
            buffer: Arc::default(),
            drained: tokio::sync::watch::channel(false).0,
            overflowed: Arc::default(),
        }
    }
}

impl StderrTail {
    fn start(self, mut stderr: impl AsyncRead + Unpin + Send + 'static) -> Self {
        let tail_buffer = self.buffer.clone();
        let drained = self.drained.clone();
        let overflowed = self.overflowed.clone();
        tokio::spawn(async move {
            let mut chunk = [0u8; 4096];
            let mut total = 0usize;
            while let Ok(read) = stderr.read(&mut chunk).await {
                if read == 0 {
                    break;
                }
                total = total.saturating_add(read);
                if total > ONE_SHOT_BYTES {
                    overflowed.store(true, Ordering::Relaxed);
                }
                let mut buffer = tail_buffer
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                buffer.push_str(&String::from_utf8_lossy(&chunk[..read]));
                if buffer.len() > STDERR_TAIL_BYTES * 2 {
                    *buffer = tail(&buffer, STDERR_TAIL_BYTES);
                }
            }
            drained.send_replace(true);
        });
        self
    }

    /// Waits for the reader to reach the end, because an exit can be observed
    /// before the reason for it has been read.
    pub async fn drained(&self) {
        let mut done = self.drained.subscribe();
        let _ = tokio::time::timeout(STDERR_DRAIN, done.wait_for(|finished| *finished)).await;
    }

    pub fn text(&self) -> String {
        let buffer = self
            .buffer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        tail(&buffer, 1024)
    }
}

pub(crate) fn resolve_engine(program: &str) -> Result<ResolvedCommand> {
    resolve(program).ok_or_else(|| {
        CoreError::EngineUnavailable(format!("{program} was not found on this machine."))
    })
}

#[cfg(test)]
pub(crate) fn spawn_engine(
    command: &ResolvedCommand,
    args: &[OsString],
    cwd: &Path,
) -> Result<EngineProcess> {
    spawn_engine_with(command, args, cwd, &[])
}

/// `spawn_engine` with environment variables set for this process alone.
pub(crate) fn spawn_engine_with(
    command: &ResolvedCommand,
    args: &[OsString],
    cwd: &Path,
    env: &[(&str, &str)],
) -> Result<EngineProcess> {
    spawn_engine_confined(command, args, cwd, env, None)
}

/// `spawn_engine_with`, under a restriction when `confine` is given. It never starts the
/// process unrestricted if the restriction cannot be put in front of it.
pub(crate) fn spawn_engine_confined(
    command: &ResolvedCommand,
    args: &[OsString],
    cwd: &Path,
    env: &[(&str, &str)],
    confine: Option<&Confinement>,
) -> Result<EngineProcess> {
    let mut wrapped;
    let command = match confine {
        Some(confinement) => {
            wrapped = command.clone();
            confinement
                .for_program(&command.program)
                .wrap(&mut wrapped)?;
            &wrapped
        }
        None => command,
    };
    let mut builder = engine_command(command, args, cwd);
    super::forge_env::strip_ambient_forge_env(builder.as_std_mut());
    builder.envs(env.iter().copied());
    if env.iter().any(|(k, _)| *k == "GH_CONFIG_DIR") {
        super::forge_env::strip_ambient_forge_env(builder.as_std_mut());
    }
    if let Some(confinement) = confine {
        // After the run's own variables, so none of them can put a route to the data folder or
        // the command line back.
        confinement.scrub_env(builder.as_std_mut());
    }
    let mut child = ManagedChild::spawn(builder).map_err(|error| {
        CoreError::EngineUnavailable(format!("Could not start engine: {error}"))
    })?;
    let handle = child.child_mut();
    let missing = || CoreError::Internal("child stdio was not piped".into());
    let stdin = handle.stdin.take().ok_or_else(missing)?;
    let stdout = handle.stdout.take().ok_or_else(missing)?;
    let stderr = handle.stderr.take().ok_or_else(missing)?;
    Ok(EngineProcess {
        child,
        stdin,
        stdout,
        stderr: StderrTail::default().start(stderr),
    })
}

/// Hands a run's process tree to the Crew group when the run is a crew worker's, so the turn's end can kill everything
/// the turn started before the checks run (#436, box 4). A run of a person's own thread is left alone: its background
/// processes are its own, as a terminal tab's are.
pub(crate) fn track_worker_tree(spec: &super::RunSpec, process: &EngineProcess) {
    crate::crew::worker_process::track(
        &spec.thread_id,
        &spec.run_id,
        spec.crew_task.is_some(),
        process.child.tree(),
    );
}

/// Runs a CLI once from a fresh neutral folder with the prompt on stdin.
/// Drivers must separately suppress user-level hooks, tools and MCP servers.
#[cfg(test)]
pub(crate) async fn one_shot_cli(program: &str, args: &[&str], prompt: &str) -> Result<String> {
    let dir = super::ProbeDir::new()?;
    one_shot_at(program, args, prompt, dir.path(), &[]).await
}

/// The caller owns this private directory through process completion. Per-call
/// configuration stays here, while engine login remains owned by the CLI.
pub(crate) async fn one_shot_at(
    program: &str,
    args: &[&str],
    prompt: &str,
    cwd: &Path,
    env: &[(&str, &str)],
) -> Result<String> {
    let command = resolve_engine(program)?;
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    let mut process = spawn_engine_with(&command, &args, cwd, env)?;
    let stdout = process.stdout;
    let mut stdin = process.stdin;
    let child = &mut process.child;
    let work = async {
        stdin.write_all(prompt.as_bytes()).await?;
        drop(stdin);
        let mut output = Vec::new();
        stdout
            .take((ONE_SHOT_BYTES + 1) as u64)
            .read_to_end(&mut output)
            .await?;
        if output.len() > ONE_SHOT_BYTES {
            return Err(std::io::Error::other("The engine returned too much text."));
        }
        let status = child.wait().await?;
        Ok::<_, std::io::Error>((status, output))
    };
    let (status, output) = tokio::time::timeout(ONE_SHOT_TIMEOUT, work)
        .await
        .map_err(|_| CoreError::EngineUnavailable("The engine did not answer in time.".into()))??;
    process.stderr.drained().await;
    if process.stderr.overflowed.load(Ordering::Relaxed) {
        return Err(CoreError::EngineUnavailable(
            "The engine returned too much diagnostic output.".into(),
        ));
    }
    if !status.success() {
        return Err(CoreError::EngineUnavailable(
            exit_message(Some(status), &process.stderr).await,
        ));
    }
    String::from_utf8(output)
        .map_err(|_| CoreError::EngineUnavailable("The engine returned invalid text.".into()))
}

pub(crate) fn lines(
    stdout: ChildStdout,
) -> impl Stream<Item = Result<String, LinesCodecError>> + Unpin {
    FramedRead::new(stdout, LinesCodec::new_with_max_length(MAX_LINE_BYTES))
}

/// Failure text for an engine that ended without finishing its protocol.
pub(crate) async fn exit_message(
    status: Option<std::process::ExitStatus>,
    stderr: &StderrTail,
) -> String {
    stderr.drained().await;
    let code = status.map_or_else(
        || "an unknown status".to_owned(),
        |status| {
            status
                .code()
                .map_or("a signal".to_owned(), |c| format!("code {c}"))
        },
    );
    let detail = super::diagnostics::outward(&stderr.text());
    if detail.is_empty() {
        format!("The engine exited with {code} before finishing.")
    } else {
        format!("The engine exited with {code}: {detail}")
    }
}

#[cfg(test)]
mod one_shot_tests {
    use super::*;

    // A portable executable double: the test binary itself, with one exact
    // ignored entrypoint. It never starts a real provider or reads its config.
    #[test]
    #[ignore = "subprocess fixture only"]
    fn synthetic_child() {
        use std::io::{Read, Write};
        let mut prompt = String::new();
        std::io::stdin().read_to_string(&mut prompt).unwrap();
        if prompt == "stdout-overflow" {
            std::io::stdout()
                .write_all(&vec![b'x'; ONE_SHOT_BYTES + 10])
                .unwrap();
        } else if prompt == "stderr-overflow" {
            std::io::stderr()
                .write_all(&vec![b'x'; ONE_SHOT_BYTES + 10])
                .unwrap();
        } else {
            println!("PRIVATE_CWD={}", std::env::current_dir().unwrap().display());
        }
        std::process::exit(0);
    }

    #[tokio::test]
    async fn one_shot_owns_a_fresh_cwd_and_rejects_output_overflow() {
        let executable = std::env::current_exe().unwrap();
        let program = executable.to_str().unwrap();
        let args = [
            "--exact",
            "agents::driver::pipes::one_shot_tests::synthetic_child",
            "--ignored",
            "--nocapture",
        ];
        let output = one_shot_cli(program, &args, "cwd").await.unwrap();
        let cwd = output
            .lines()
            .find_map(|line| line.strip_prefix("PRIVATE_CWD="))
            .unwrap();
        assert!(
            !Path::new(cwd).exists(),
            "the request directory must retire with the call"
        );
        assert!(
            one_shot_cli(program, &args, "stdout-overflow")
                .await
                .is_err()
        );
        assert!(
            one_shot_cli(program, &args, "stderr-overflow")
                .await
                .is_err()
        );
    }
}

#[cfg(test)]
#[path = "confine_tests.rs"]
mod confine_tests;
