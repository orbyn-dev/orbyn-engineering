//! Pass a protected, single-user DACL at creation, before writing any bytes.
//! Check existing objects through the actual handle, including the lock.
use super::Open;
use std::fs::File;
use std::io::{self, ErrorKind};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{
    GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE, LocalFree,
};
use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_FILE_OBJECT};
use windows_sys::Win32::Security::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

fn ok(result: i32) -> io::Result<()> {
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn wide(path: &Path) -> io::Result<Vec<u16>> {
    let mut s: Vec<_> = path.as_os_str().encode_wide().collect();
    if s.contains(&0) {
        return Err(ErrorKind::InvalidInput.into());
    }
    s.push(0);
    Ok(s)
}

fn private(path: &Path, mode: Option<Open>, create_dir: bool) -> io::Result<File> {
    let path = wide(path)?;
    let mut token = null_mut();
    // SAFETY: token and user buffers are aligned, sized, and kept alive for
    // every use of the SID. The token handle is transferred once on success.
    let mut user = [0usize; 32];
    let sid = unsafe {
        ok(OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY,
            &mut token,
        ))?;
        let token = OwnedHandle::from_raw_handle(token);
        let ptr = user.as_mut_ptr().cast();
        ok(GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            ptr,
            size_of_val(&user) as u32,
            &mut 0,
        ))?;
        (*ptr.cast::<TOKEN_USER>()).User.Sid
    };
    let mut acl = [0u32; 32];
    let mut descriptor = SECURITY_DESCRIPTOR::default();
    // SAFETY: ACL and descriptor are aligned and live through CreateFileW.
    // Windows bounds-checks the ACL when inserting the variable-length SID.
    let file = unsafe {
        let dacl = acl.as_mut_ptr().cast();
        ok(InitializeAcl(dacl, size_of_val(&acl) as u32, ACL_REVISION))?;
        ok(AddAccessAllowedAce(
            dacl,
            ACL_REVISION,
            FILE_ALL_ACCESS,
            sid,
        ))?;
        let sd = (&raw mut descriptor).cast();
        ok(InitializeSecurityDescriptor(sd, 1))?;
        ok(SetSecurityDescriptorOwner(sd, sid, 0))?;
        ok(SetSecurityDescriptorDacl(sd, 1, dacl, 0))?;
        ok(SetSecurityDescriptorControl(
            sd,
            SE_DACL_PROTECTED,
            SE_DACL_PROTECTED,
        ))?;
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };
        if create_dir && CreateDirectoryW(path.as_ptr(), &sa) == 0 {
            let err = io::Error::last_os_error();
            if err.kind() != ErrorKind::AlreadyExists {
                return Err(err);
            }
        }
        // Deny renaming the open directory and the stable lock. Readers
        // permit deletion so publication can replace the old file.
        let (access, disposition, flags, share) = match &mode {
            None => (0, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, 0),
            Some(Open::Read) => (0, OPEN_EXISTING, 0, FILE_SHARE_DELETE),
            Some(Open::Lock) => (GENERIC_WRITE, OPEN_ALWAYS, 0, 0),
            Some(Open::Stage) => (GENERIC_WRITE, CREATE_NEW, 0, 0),
        };
        let handle = CreateFileW(
            path.as_ptr(),
            GENERIC_READ | access,
            FILE_SHARE_READ | FILE_SHARE_WRITE | share,
            &sa,
            disposition,
            FILE_FLAG_OPEN_REPARSE_POINT | flags,
            null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        File::from_raw_handle(handle)
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: valid owned handle and initialized output buffer.
    unsafe {
        ok(GetFileInformationByHandle(file.as_raw_handle(), &mut info))?;
    }
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0) != mode.is_none()
        || (mode.is_some() && info.nNumberOfLinks != 1)
        || !owner_only(&file, sid)
    {
        return Err(ErrorKind::PermissionDenied.into());
    }
    Ok(file)
}

fn owner_only(file: &File, sid: PSID) -> bool {
    let (mut owner, mut acl, mut sd, mut ace) = (null_mut(), null_mut(), null_mut(), null_mut());
    // SAFETY: GetSecurityInfo allocates a self-contained security descriptor.
    // Only inspect a valid allow ACE; free its containing descriptor once.
    unsafe {
        if GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut acl,
            null_mut(),
            &mut sd,
        ) != 0
        {
            return false;
        }
        let mut control = 0;
        let valid = !owner.is_null()
            && EqualSid(owner, sid) != 0
            && GetSecurityDescriptorControl(sd, &mut control, &mut 0) != 0
            && control & SE_DACL_PROTECTED != 0
            && !acl.is_null()
            && (*acl).AceCount == 1
            && GetAce(acl, 0, &mut ace) != 0
            && (*ace.cast::<ACE_HEADER>()).AceType == 0
            && (*ace.cast::<ACE_HEADER>()).AceFlags == 0
            && (*ace.cast::<ACCESS_ALLOWED_ACE>()).Mask == FILE_ALL_ACCESS
            && EqualSid(
                (&raw mut (*ace.cast::<ACCESS_ALLOWED_ACE>()).SidStart).cast(),
                sid,
            ) != 0;
        LocalFree(sd);
        valid
    }
}

pub(super) fn directory(path: &Path, create: bool) -> io::Result<File> {
    private(path, None, create)
}

pub(super) fn open(_dir: &File, path: &Path, mode: Open) -> io::Result<File> {
    private(path, Some(mode), false)
}

pub(super) fn publish(_dir: &File, stage: &Path, path: &Path) -> io::Result<()> {
    let (from, to) = (wide(stage)?, wide(path)?);
    // SAFETY: both paths are terminated and stay alive throughout the call.
    unsafe {
        ok(MoveFileExW(
            from.as_ptr(),
            to.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        ))
    }
}

pub(super) fn discard(_dir: &File, path: &Path) {
    let _ = std::fs::remove_file(path);
}

// MoveFileExW already requested MOVEFILE_WRITE_THROUGH.
pub(super) fn sync(_dir: &File) -> io::Result<()> {
    Ok(())
}
