use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::{OnceLock, mpsc};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, OptionalExtension};

use crate::error::{CoreError, Result};
use crate::util::{canonicalize, new_id};

const CRASH_HELPER_ARG: &str = "__orbyn_futures_wal_crash_helper";
const CRASH_HELPER_DB_ENV: &str = "ORBYN_FUTURES_CRASH_HELPER_DB";
const CRASH_NONCE_ENV: &str = "ORBYN_FUTURES_CRASH_NONCE";
const CRASH_NONCE_FILE: &str = ".rehearsal-crash-nonce";
const REHEARSAL_DB_NAME: &str = "rehearsal-upgrade.sqlite3";
const REHEARSAL_DIR_PREFIX: &str = "orbyn-rehearsal-";
const SENTINEL_KEY: &str = "rehearsal.profile_choice";
pub(super) const UNCOMMITTED_KEY: &str = "rehearsal.crash_uncommitted";
static CRASH_HELPER_TEST_EXACT: OnceLock<&'static str> = OnceLock::new();

pub(super) fn parse_crash_helper_args<I>(args: I) -> Option<std::result::Result<PathBuf, ExitCode>>
where
    I: IntoIterator<Item = OsString>,
{
    let mut it = args.into_iter();
    let _exe = it.next()?;
    if it.next()?.as_os_str() != OsStr::new(CRASH_HELPER_ARG) {
        return None;
    }
    let Some(db_arg) = it.next() else {
        return Some(Err(ExitCode::from(2)));
    };
    if db_arg.is_empty() || it.next().is_some() {
        return Some(Err(ExitCode::from(2)));
    }
    Some(Ok(PathBuf::from(db_arg)))
}

/// Entry point invoked at the top of `orbynd` `main()` when spawned as a
/// disposable WAL crash-recovery helper.
pub fn maybe_run_crash_helper_from_args() -> Option<ExitCode> {
    match parse_crash_helper_args(std::env::args_os())? {
        Ok(db_path) => {
            let nonce = std::env::var(CRASH_NONCE_ENV).ok();
            Some(run_crash_helper_with_nonce(&db_path, nonce.as_deref()))
        }
        Err(code) => Some(code),
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn register_crash_helper_test_name(exact_name: &'static str) {
    let _ = CRASH_HELPER_TEST_EXACT.set(exact_name);
}

#[cfg(any(test, feature = "test-support"))]
pub fn run_crash_helper_from_env() {
    let Some(db_path) = std::env::var_os(CRASH_HELPER_DB_ENV) else {
        return;
    };
    let nonce = std::env::var(CRASH_NONCE_ENV).ok();
    if run_crash_helper_with_nonce(Path::new(&db_path), nonce.as_deref()) != ExitCode::SUCCESS {
        std::process::exit(3);
    }
}

pub(super) fn validate_and_open_rehearsal_db(
    db_path: &Path,
    expected_nonce: Option<&str>,
) -> std::result::Result<Connection, ExitCode> {
    let Ok(meta) = std::fs::symlink_metadata(db_path) else {
        return Err(ExitCode::from(2));
    };
    if !meta.file_type().is_file() {
        return Err(ExitCode::from(2));
    }
    let (Ok(canonical_db), Ok(canonical_temp)) =
        (canonicalize(db_path), canonicalize(&std::env::temp_dir()))
    else {
        return Err(ExitCode::from(2));
    };
    if !canonical_db.starts_with(&canonical_temp) {
        return Err(ExitCode::from(2));
    }
    if canonical_db.file_name() != Some(OsStr::new(REHEARSAL_DB_NAME)) {
        return Err(ExitCode::from(2));
    }
    let Some(parent) = canonical_db.parent() else {
        return Err(ExitCode::from(2));
    };
    let Some(parent_name) = parent.file_name().and_then(|n| n.to_str()) else {
        return Err(ExitCode::from(2));
    };
    if !parent_name.starts_with(REHEARSAL_DIR_PREFIX) {
        return Err(ExitCode::from(2));
    }
    let Some(nonce) = expected_nonce.filter(|n| !n.is_empty()) else {
        return Err(ExitCode::from(2));
    };
    let nonce_path = parent.join(CRASH_NONCE_FILE);
    let Ok(nonce_meta) = std::fs::symlink_metadata(&nonce_path) else {
        return Err(ExitCode::from(2));
    };
    if !nonce_meta.file_type().is_file() {
        return Err(ExitCode::from(2));
    }
    let Ok(actual_nonce) = std::fs::read_to_string(&nonce_path) else {
        return Err(ExitCode::from(2));
    };
    if actual_nonce != nonce {
        return Err(ExitCode::from(2));
    }
    let Ok(conn) = Connection::open_with_flags(&canonical_db, OpenFlags::SQLITE_OPEN_READ_WRITE)
    else {
        return Err(ExitCode::from(2));
    };
    let sentinel: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            [SENTINEL_KEY],
            |r| r.get(0),
        )
        .optional()
        .map_err(|_| ExitCode::from(2))?;
    if sentinel.is_none_or(|v| v.is_empty()) {
        return Err(ExitCode::from(2));
    }
    Ok(conn)
}

pub(super) fn run_crash_helper_with_nonce(
    db_path: &Path,
    expected_nonce: Option<&str>,
) -> ExitCode {
    let conn = match validate_and_open_rehearsal_db(db_path, expected_nonce) {
        Ok(conn) => conn,
        Err(code) => return code,
    };
    let mut batch = format!(
        "PRAGMA journal_mode = WAL; PRAGMA busy_timeout = 5000; PRAGMA cache_size = 2; BEGIN IMMEDIATE;
         INSERT INTO settings (key, value) VALUES ('{UNCOMMITTED_KEY}', 'dirty-uncommitted')
           ON CONFLICT(key) DO UPDATE SET value = excluded.value;
         UPDATE profiles SET description = 'uncommitted-crash-dirty';"
    );
    for idx in 0..48 {
        batch.push_str(&format!(
            "\nINSERT INTO settings (key, value) VALUES ('{UNCOMMITTED_KEY}_{idx}', 'dirty-{idx}')
             ON CONFLICT(key) DO UPDATE SET value = excluded.value;"
        ));
    }
    if conn.execute_batch(&batch).is_err() {
        return ExitCode::from(3);
    }
    if writeln!(std::io::stdout(), "READY").is_err() || std::io::stdout().flush().is_err() {
        return ExitCode::from(4);
    }
    // Hold the uncommitted WAL transaction until the parent calls `child.kill()`.
    for _ in 0..300 {
        std::thread::sleep(Duration::from_millis(100));
    }
    ExitCode::from(5)
}

fn write_private_nonce(db_path: &Path) -> Result<(PathBuf, String)> {
    let parent = db_path
        .parent()
        .ok_or_else(|| CoreError::Internal("rehearsal db missing parent".into()))?;
    let nonce_path = parent.join(CRASH_NONCE_FILE);
    let _ = std::fs::remove_file(&nonce_path);
    let nonce = new_id();
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&nonce_path)?;
    file.write_all(nonce.as_bytes())?;
    file.sync_all()?;
    Ok((nonce_path, nonce))
}

fn resolve_crash_helper_program(
    db_path: &Path,
) -> Result<(PathBuf, Vec<OsString>, Option<PathBuf>)> {
    let exe = std::env::current_exe()?;
    let helper_args = || {
        vec![
            OsStr::new(CRASH_HELPER_ARG).into(),
            db_path.as_os_str().into(),
        ]
    };
    let in_test_dir = matches!(
        exe.parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str()),
        Some("deps" | "out")
    );
    if !in_test_dir {
        return Ok((exe, helper_args(), None));
    }
    if let Some(exact) =
        CRASH_HELPER_TEST_EXACT.get().copied().or(cfg!(test)
            .then_some("crew::futures::real_rehearsal_tests::wal_crash_helper_subprocess"))
    {
        return Ok((
            exe,
            vec!["--exact".into(), exact.into(), "--nocapture".into()],
            Some(db_path.to_path_buf()),
        ));
    }
    for dir in exe.ancestors().skip(1).take(5) {
        for name in ["orbynd", "orbynd.exe"] {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Ok((candidate, helper_args(), None));
            }
        }
    }
    Err(CoreError::Internal(
        "no crash-helper binary or registered test target available".into(),
    ))
}

pub(super) fn spawn_and_kill_wal_crash_helper(db_path: &Path) -> Result<()> {
    let (nonce_path, nonce) = write_private_nonce(db_path)?;
    let run_res = (|| -> Result<()> {
        let (program, args, env_db) = resolve_crash_helper_program(db_path)?;
        let mut command = Command::new(&program);
        crate::host::child_env::for_tool(&mut command);
        command
            .args(&args)
            .env(CRASH_NONCE_ENV, &nonce)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if let Some(path) = env_db {
            command.env(CRASH_HELPER_DB_ENV, path);
        }
        let mut child = command.spawn()?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| CoreError::Internal("crash helper missing stdout pipe".into()))?;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            let ok = loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break false,
                    Ok(_) if line.trim() == "READY" => break true,
                    Ok(_) => {}
                }
            };
            let _ = tx.send(ok);
        });
        let ready = rx.recv_timeout(Duration::from_secs(10)).unwrap_or(false);
        let _ = child.kill();
        let status = child.wait()?;
        if !ready {
            return Err(CoreError::Internal(
                "crash helper failed to signal READY before kill".into(),
            ));
        }
        if status.success() {
            return Err(CoreError::Internal(
                "crash helper exited cleanly instead of kill".into(),
            ));
        }
        Ok(())
    })();
    let _ = std::fs::remove_file(&nonce_path);
    run_res
}
