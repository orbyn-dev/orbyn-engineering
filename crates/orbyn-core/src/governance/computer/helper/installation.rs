//! Publish a signed macOS helper without ever leaving an empty LaunchServices path.
use std::ffi::CString;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::Command;

use super::launcher::HELPER_INFO_PLIST_REL_PATH;

pub(super) fn verify(app: &Path) -> io::Result<()> {
    for (key, expected) in [
        ("CFBundleIdentifier", "com.kinqsradio.orbyn.computer-use"),
        ("CFBundleExecutable", "orbyn-computer-use"),
    ] {
        let mut plist = Command::new("/usr/bin/plutil");
        orbyn_host::child_env::for_tool(&mut plist);
        let field = plist
            .args(["-extract", key, "raw", "-o", "-"])
            .arg(app.join(HELPER_INFO_PLIST_REL_PATH))
            .output()?;
        if !field.status.success()
            || field.stdout.strip_suffix(b"\n").unwrap_or(&field.stdout) != expected.as_bytes()
        {
            return Err(io::Error::other("Unexpected Computer Use bundle identity"));
        }
    }
    let mut signature = Command::new("/usr/bin/codesign");
    orbyn_host::child_env::for_tool(&mut signature);
    if !signature
        .args(["--verify", "--strict"])
        .arg(app)
        .output()?
        .status
        .success()
    {
        return Err(io::Error::other("Invalid Computer Use code signature"));
    }
    Ok(())
}

pub(super) fn publish(temp: &Path, target: &Path, exists: bool) -> io::Result<()> {
    let from = CString::new(temp.as_os_str().as_bytes())?;
    let to = CString::new(target.as_os_str().as_bytes())?;
    let flag = if exists {
        libc::RENAME_SWAP
    } else {
        libc::RENAME_EXCL
    };
    // SAFETY: Both C strings are live and NUL-terminated for this synchronous call.
    if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), flag) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
