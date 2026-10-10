//! Descriptor-only OS calls; names and descriptors stay alive through each call.
use super::*;
fn status(result: i32) -> io::Result<()> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
pub(super) fn user() -> u32 {
    unsafe { libc::geteuid() }
}
pub(super) fn mkdir(parent: &File, name: &CStr) -> io::Result<()> {
    status(unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700) })
}
pub(super) fn unlink(parent: &File, name: &CStr) -> io::Result<()> {
    status(unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), 0) })
}
pub(super) fn rename_new(parent: &File, from: &CStr, to: &CStr) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    let result = unsafe {
        libc::renameatx_np(
            parent.as_raw_fd(),
            from.as_ptr(),
            parent.as_raw_fd(),
            to.as_ptr(),
            libc::RENAME_EXCL,
        )
    };
    #[cfg(target_os = "linux")]
    let result = unsafe {
        libc::renameat2(
            parent.as_raw_fd(),
            from.as_ptr(),
            parent.as_raw_fd(),
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    status(result)
}
#[cfg(target_os = "linux")]
pub(super) fn empty_acl(file: &File) -> io::Result<bool> {
    for name in [c"system.posix_acl_access", c"system.posix_acl_default"] {
        let result =
            unsafe { libc::fgetxattr(file.as_raw_fd(), name.as_ptr(), std::ptr::null_mut(), 0) };
        if result >= 0 {
            return Ok(false);
        }
        let error = io::Error::last_os_error();
        if !matches!(
            error.raw_os_error(),
            Some(libc::ENODATA) | Some(libc::ENOTSUP)
        ) {
            return Err(error);
        }
    }
    Ok(true)
}
#[cfg(target_os = "macos")]
pub(super) fn empty_acl(file: &File) -> io::Result<bool> {
    use std::ffi::c_void;
    unsafe extern "C" {
        fn acl_get_fd_np(fd: i32, kind: u32) -> *mut c_void;
        fn acl_valid(acl: *mut c_void) -> i32;
        fn acl_get_entry(acl: *mut c_void, entry: i32, value: *mut *mut c_void) -> i32;
        fn acl_free(acl: *mut c_void) -> i32;
    }
    // macOS SDK sys/acl.h: ACL_TYPE_EXTENDED=0x100, ACL_FIRST_ENTRY=0.
    let acl = unsafe { acl_get_fd_np(file.as_raw_fd(), 0x100) };
    if acl.is_null() {
        let error = io::Error::last_os_error();
        // Darwin reports ENOENT when this already-open object has no extended ACL.
        return if error.raw_os_error() == Some(libc::ENOENT) {
            Ok(true)
        } else {
            Err(error)
        };
    }
    let result = (|| {
        status(unsafe { acl_valid(acl) })?;
        let mut entry = std::ptr::null_mut();
        if unsafe { acl_get_entry(acl, 0, &mut entry) } == 0 {
            return Ok(false);
        }
        let error = io::Error::last_os_error();
        // A valid empty ACL has no first entry; Darwin reports EINVAL.
        if error.raw_os_error() == Some(libc::EINVAL) {
            Ok(true)
        } else {
            Err(error)
        }
    })();
    let freed = status(unsafe { acl_free(acl) });
    match result {
        Ok(value) => freed.map(|()| value),
        Err(error) => Err(error),
    }
}
