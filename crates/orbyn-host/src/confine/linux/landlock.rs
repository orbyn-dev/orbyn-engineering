use std::ffi::{CString, OsStr, OsString};
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use super::policy::{Access, LandlockRule};

pub(super) const EXEC_MARKER: &str = "__orbyn_confine_exec";
pub(super) const ARG_DENY_NET: &str = "--deny-net";
pub(super) const ARG_REQ_RW: &str = "--req-rw";
pub(super) const ARG_REQ_RX: &str = "--req-rx";
pub(super) const ARG_REQ_RO: &str = "--req-ro";
pub(super) const ARG_AMB_RW: &str = "--amb-rw";
pub(super) const ARG_AMB_RX: &str = "--amb-rx";
pub(super) const ARG_AMB_RO: &str = "--amb-ro";

// Linux Landlock UAPI constants (`include/uapi/linux/landlock.h`).
const LANDLOCK_CREATE_RULESET_VERSION: u32 = 1 << 0;
const LANDLOCK_RULE_PATH_BENEATH: u32 = 1;

const LANDLOCK_ACCESS_FS_EXECUTE: u64 = 1 << 0;
const LANDLOCK_ACCESS_FS_WRITE_FILE: u64 = 1 << 1;
const LANDLOCK_ACCESS_FS_READ_FILE: u64 = 1 << 2;
const LANDLOCK_ACCESS_FS_READ_DIR: u64 = 1 << 3;
const LANDLOCK_ACCESS_FS_REMOVE_DIR: u64 = 1 << 4;
const LANDLOCK_ACCESS_FS_REMOVE_FILE: u64 = 1 << 5;
const LANDLOCK_ACCESS_FS_MAKE_CHAR: u64 = 1 << 6;
const LANDLOCK_ACCESS_FS_MAKE_DIR: u64 = 1 << 7;
const LANDLOCK_ACCESS_FS_MAKE_REG: u64 = 1 << 8;
const LANDLOCK_ACCESS_FS_MAKE_SOCK: u64 = 1 << 9;
const LANDLOCK_ACCESS_FS_MAKE_FIFO: u64 = 1 << 10;
const LANDLOCK_ACCESS_FS_MAKE_BLOCK: u64 = 1 << 11;
const LANDLOCK_ACCESS_FS_MAKE_SYM: u64 = 1 << 12;
const LANDLOCK_ACCESS_FS_REFER: u64 = 1 << 13;
const LANDLOCK_ACCESS_FS_TRUNCATE: u64 = 1 << 14;
const LANDLOCK_ACCESS_FS_IOCTL_DEV: u64 = 1 << 15;

const LANDLOCK_ACCESS_NET_BIND_TCP: u64 = 1 << 0;
const LANDLOCK_ACCESS_NET_CONNECT_TCP: u64 = 1 << 1;

const LANDLOCK_FILE_ACCESS_MASK: u64 = LANDLOCK_ACCESS_FS_EXECUTE
    | LANDLOCK_ACCESS_FS_WRITE_FILE
    | LANDLOCK_ACCESS_FS_READ_FILE
    | LANDLOCK_ACCESS_FS_TRUNCATE
    | LANDLOCK_ACCESS_FS_IOCTL_DEV;

#[repr(C)]
struct LandlockRulesetAttr {
    handled_access_fs: u64,
    handled_access_net: u64,
}

#[repr(C, packed)]
struct LandlockPathBeneathAttr {
    allowed_access: u64,
    parent_fd: i32,
}

const _: () = assert!(std::mem::size_of::<LandlockPathBeneathAttr>() == 12);

fn handled_access_fs(abi: u32) -> u64 {
    let mut mask = LANDLOCK_ACCESS_FS_EXECUTE
        | LANDLOCK_ACCESS_FS_WRITE_FILE
        | LANDLOCK_ACCESS_FS_READ_FILE
        | LANDLOCK_ACCESS_FS_READ_DIR
        | LANDLOCK_ACCESS_FS_REMOVE_DIR
        | LANDLOCK_ACCESS_FS_REMOVE_FILE
        | LANDLOCK_ACCESS_FS_MAKE_CHAR
        | LANDLOCK_ACCESS_FS_MAKE_DIR
        | LANDLOCK_ACCESS_FS_MAKE_REG
        | LANDLOCK_ACCESS_FS_MAKE_SOCK
        | LANDLOCK_ACCESS_FS_MAKE_FIFO
        | LANDLOCK_ACCESS_FS_MAKE_BLOCK
        | LANDLOCK_ACCESS_FS_MAKE_SYM;
    if abi >= 2 {
        mask |= LANDLOCK_ACCESS_FS_REFER;
    }
    if abi >= 3 {
        mask |= LANDLOCK_ACCESS_FS_TRUNCATE;
    }
    if abi >= 5 {
        mask |= LANDLOCK_ACCESS_FS_IOCTL_DEV;
    }
    mask
}

fn access_mask(access: Access, abi: u32, is_dir: bool) -> u64 {
    let handled = handled_access_fs(abi);
    let raw = match access {
        Access::Deny => 0,
        Access::ReadOnly => LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_READ_DIR,
        Access::ReadExec => {
            LANDLOCK_ACCESS_FS_EXECUTE | LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_READ_DIR
        }
        Access::ReadWrite => handled,
    };
    let mut allowed = raw & handled;
    if !is_dir {
        allowed &= LANDLOCK_FILE_ACCESS_MASK;
    }
    allowed
}

/// Probes the running Linux kernel for the supported Landlock ABI version (1..=N), or `None`
/// if Landlock is disabled or unsupported.
pub fn landlock_abi() -> Option<u32> {
    static ABI: OnceLock<Option<u32>> = OnceLock::new();
    *ABI.get_or_init(probe_landlock_abi)
}

fn probe_landlock_abi() -> Option<u32> {
    // SAFETY: `landlock_create_ruleset(NULL, 0, LANDLOCK_CREATE_RULESET_VERSION)` is a read-only
    // kernel version query that takes no pointers and returns either the ABI version >= 1 or -1.
    let ret = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<u8>(),
            0usize,
            libc::c_ulong::from(LANDLOCK_CREATE_RULESET_VERSION),
        )
    };
    u32::try_from(ret).ok().filter(|&v| v >= 1)
}

/// Entry point invoked at the very top of `orbynd` / `orbyn-confine` `main()` before any Tokio
/// threads are spawned.
///
/// When argv starts with `[_, "__orbyn_confine_exec", ...]`, parses the Landlock policy, applies
/// `PR_SET_NO_NEW_PRIVS` and `landlock_restrict_self`, and replaces the current process with the
/// wrapped command via `execvp`. Never returns on `EXEC_MARKER` (on any error, exits non-zero
/// rather than running unconfined).
pub fn maybe_exec_confined_from_args() {
    let mut args = std::env::args_os();
    let _self_exe = args.next();
    if args.next().as_deref() != Some(OsStr::new(EXEC_MARKER)) {
        return;
    }
    if let Err(message) = run_confined_exec(args) {
        eprintln!("orbyn-confine: {message}");
        std::process::exit(126);
    }
}

fn run_confined_exec(mut args: impl Iterator<Item = OsString>) -> std::result::Result<(), String> {
    let mut deny_net = false;
    let mut rules: Vec<LandlockRule> = Vec::new();
    let mut target_program: Option<OsString> = None;

    while let Some(arg) = args.next() {
        if arg == OsStr::new("--") {
            target_program = args.next();
            break;
        }
        if arg == OsStr::new(ARG_DENY_NET) {
            deny_net = true;
            continue;
        }
        let (required, access) = if arg == OsStr::new(ARG_REQ_RW) {
            (true, Access::ReadWrite)
        } else if arg == OsStr::new(ARG_REQ_RX) {
            (true, Access::ReadExec)
        } else if arg == OsStr::new(ARG_REQ_RO) {
            (true, Access::ReadOnly)
        } else if arg == OsStr::new(ARG_AMB_RW) {
            (false, Access::ReadWrite)
        } else if arg == OsStr::new(ARG_AMB_RX) {
            (false, Access::ReadExec)
        } else if arg == OsStr::new(ARG_AMB_RO) {
            (false, Access::ReadOnly)
        } else {
            return Err(format!(
                "unexpected confinement flag: {}",
                arg.to_string_lossy()
            ));
        };
        let path = args
            .next()
            .ok_or_else(|| "missing path after confinement flag".to_owned())?;
        rules.push(LandlockRule {
            path: PathBuf::from(path),
            access,
            required,
        });
    }

    let program = target_program.ok_or_else(|| "missing target command after --".to_owned())?;
    let target_args: Vec<OsString> = args.collect();

    apply_landlock_self(deny_net, &rules)?;

    exec_confined_target(&program, &target_args)
}

fn os_str_to_cstring(value: &OsStr, label: &str) -> std::result::Result<CString, String> {
    CString::new(value.as_bytes()).map_err(|_| format!("{label} contains interior NUL byte"))
}

fn exec_confined_target(
    program: &OsStr,
    target_args: &[OsString],
) -> std::result::Result<(), String> {
    let c_program = os_str_to_cstring(program, "target program")?;
    let mut c_args: Vec<CString> = Vec::with_capacity(1 + target_args.len());
    c_args.push(c_program.clone());
    for arg in target_args {
        c_args.push(os_str_to_cstring(arg, "target argument")?);
    }
    let mut argv: Vec<*const libc::c_char> = Vec::with_capacity(c_args.len() + 1);
    for arg in &c_args {
        argv.push(arg.as_ptr());
    }
    argv.push(std::ptr::null());

    // SAFETY: `c_program` and all entries in `c_args` are NUL-terminated and live across `execvp`,
    // and `argv` is NULL-terminated; environment was already scrubbed by the parent before exec.
    unsafe {
        libc::execvp(c_program.as_ptr(), argv.as_ptr());
    }
    let error = std::io::Error::last_os_error();
    Err(format!(
        "failed to exec {}: {error}",
        Path::new(program).display()
    ))
}

fn apply_landlock_self(deny_net: bool, rules: &[LandlockRule]) -> std::result::Result<(), String> {
    let abi =
        probe_landlock_abi().ok_or_else(|| "Landlock is unavailable on this kernel".to_owned())?;
    if deny_net && abi < 4 {
        return Err(format!(
            "Landlock ABI v{abi} does not support network restriction"
        ));
    }
    let attr = LandlockRulesetAttr {
        handled_access_fs: handled_access_fs(abi),
        handled_access_net: if deny_net {
            LANDLOCK_ACCESS_NET_BIND_TCP | LANDLOCK_ACCESS_NET_CONNECT_TCP
        } else {
            0
        },
    };
    let attr_size = if abi >= 4 {
        std::mem::size_of::<LandlockRulesetAttr>()
    } else {
        std::mem::size_of::<u64>()
    };
    // SAFETY: `attr` is initialized and `attr_size` matches the kernel ABI struct size.
    let raw_ruleset = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            &raw const attr,
            attr_size,
            0usize,
        )
    };
    if raw_ruleset < 0 {
        return Err(format!(
            "landlock_create_ruleset failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    // SAFETY: `raw_ruleset >= 0` is a newly created valid file descriptor.
    let ruleset = unsafe { OwnedFd::from_raw_fd(raw_ruleset as i32) };

    for rule in rules {
        add_landlock_path_rule(ruleset.as_fd(), rule, abi)?;
    }

    // SAFETY: `PR_SET_NO_NEW_PRIVS` takes integer arguments and sets the calling thread attribute.
    if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
        return Err(format!(
            "prctl(PR_SET_NO_NEW_PRIVS) failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    // SAFETY: `ruleset` is a valid Landlock ruleset fd and flags is 0.
    if unsafe {
        libc::syscall(
            libc::SYS_landlock_restrict_self,
            ruleset.as_raw_fd(),
            0usize,
        )
    } != 0
    {
        return Err(format!(
            "landlock_restrict_self failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

fn add_landlock_path_rule(
    ruleset: BorrowedFd<'_>,
    rule: &LandlockRule,
    abi: u32,
) -> std::result::Result<(), String> {
    let mut raw_bytes = rule.path.as_os_str().as_bytes();
    while raw_bytes.len() > 1 && raw_bytes.ends_with(b"/") {
        raw_bytes = &raw_bytes[..raw_bytes.len() - 1];
    }
    let c_path = CString::new(raw_bytes)
        .map_err(|_| format!("invalid path with NUL byte: {}", rule.path.display()))?;
    let flags = libc::O_PATH | libc::O_CLOEXEC | libc::O_NOFOLLOW;
    // SAFETY: `c_path` is a valid NUL-terminated string.
    let raw_fd = unsafe { libc::open(c_path.as_ptr(), flags) };
    if raw_fd < 0 {
        let error = std::io::Error::last_os_error();
        let errno = error.raw_os_error();
        if !rule.required
            && matches!(
                errno,
                Some(libc::ENOENT | libc::EACCES | libc::ELOOP | libc::ENOTDIR | libc::EPERM)
            )
        {
            return Ok(());
        }
        return Err(format!(
            "open({}, O_PATH) failed: {error}",
            rule.path.display()
        ));
    }
    // SAFETY: `raw_fd >= 0` is a newly opened valid file descriptor.
    let path_fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };
    // SAFETY: `stat` is plain POD zero-initialized before `fstat`.
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `path_fd` is a valid fd and `stat` is valid writable memory.
    if unsafe { libc::fstat(path_fd.as_raw_fd(), &raw mut stat) } != 0 {
        return Err(format!(
            "fstat({}) failed: {}",
            rule.path.display(),
            std::io::Error::last_os_error()
        ));
    }
    let file_type = stat.st_mode & libc::S_IFMT;
    if file_type == libc::S_IFLNK {
        if !rule.required {
            return Ok(());
        }
        return Err(format!(
            "required rule path {} is a symlink",
            rule.path.display()
        ));
    }
    let is_dir = file_type == libc::S_IFDIR;
    let allowed_access = access_mask(rule.access, abi, is_dir);
    if allowed_access == 0 {
        return Ok(());
    }
    let attr = LandlockPathBeneathAttr {
        allowed_access,
        parent_fd: path_fd.as_raw_fd(),
    };
    // SAFETY: `ruleset` and `attr.parent_fd` are valid fds and `attr` is initialized.
    let ret = unsafe {
        libc::syscall(
            libc::SYS_landlock_add_rule,
            ruleset.as_raw_fd(),
            libc::c_ulong::from(LANDLOCK_RULE_PATH_BENEATH),
            &raw const attr,
            0usize,
        )
    };
    if ret != 0 {
        let error = std::io::Error::last_os_error();
        if !rule.required
            && matches!(
                error.raw_os_error(),
                Some(libc::ENOENT | libc::EINVAL | libc::EBADF)
            )
        {
            return Ok(());
        }
        return Err(format!(
            "landlock_add_rule({}) failed: {error}",
            rule.path.display()
        ));
    }
    Ok(())
}

trait OwnedFdExt {
    fn as_fd(&self) -> BorrowedFd<'_>;
}

impl OwnedFdExt for OwnedFd {
    fn as_fd(&self) -> BorrowedFd<'_> {
        std::os::fd::AsFd::as_fd(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_util::testing::TempDir;

    fn test_ruleset_fd() -> (OwnedFd, u32, bool) {
        if let Some(abi) = probe_landlock_abi() {
            let attr = LandlockRulesetAttr {
                handled_access_fs: handled_access_fs(abi),
                handled_access_net: 0,
            };
            let size = if abi >= 4 {
                std::mem::size_of::<LandlockRulesetAttr>()
            } else {
                std::mem::size_of::<u64>()
            };
            // SAFETY: `attr` is initialized and `size` matches the kernel ABI struct size.
            let raw = unsafe {
                libc::syscall(
                    libc::SYS_landlock_create_ruleset,
                    &raw const attr,
                    size,
                    0usize,
                )
            };
            assert!(raw >= 0, "landlock_create_ruleset failed");
            // SAFETY: `raw >= 0` is a newly created valid file descriptor.
            return (unsafe { OwnedFd::from_raw_fd(raw as i32) }, abi, true);
        }
        (std::fs::File::open("/dev/null").unwrap().into(), 1, false)
    }

    #[test]
    fn add_landlock_path_rule_rejects_required_symlink_and_skips_optional_symlink() {
        let dir = TempDir::new();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let target_dir = root.join("target");
        std::fs::create_dir_all(&target_dir).unwrap();
        let symlink_path = root.join("link");
        std::os::unix::fs::symlink(&target_dir, &symlink_path).unwrap();

        let (ruleset, abi, has_landlock) = test_ruleset_fd();
        let rule = |path, required| LandlockRule {
            path,
            access: Access::ReadOnly,
            required,
        };
        let err = add_landlock_path_rule(ruleset.as_fd(), &rule(symlink_path.clone(), true), abi)
            .expect_err("required symlink rule must fail closed");
        assert!(err.contains("is a symlink"), "{err}");
        let link_with_slash = PathBuf::from(format!("{}/", symlink_path.display()));
        let err = add_landlock_path_rule(ruleset.as_fd(), &rule(link_with_slash, true), abi)
            .expect_err("required trailing-slash symlink rule must fail closed");
        assert!(err.contains("is a symlink"), "{err}");
        add_landlock_path_rule(ruleset.as_fd(), &rule(symlink_path, false), abi)
            .expect("optional symlink rule should be skipped");
        if has_landlock {
            add_landlock_path_rule(ruleset.as_fd(), &rule(target_dir, true), abi)
                .expect("required directory rule should succeed");
        }
    }
}
