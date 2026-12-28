//! The Windows calls behind private files. The only unsafe Windows code about files.

use std::{
    ffi::OsString,
    fs::File,
    io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Component, Path, Prefix},
    ptr::null_mut,
};

use windows_sys::Win32::{
    Foundation::{LocalFree, GENERIC_WRITE, INVALID_HANDLE_VALUE},
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            GetSecurityInfo, SDDL_REVISION_1, SE_FILE_OBJECT,
        },
        EqualSid, GetTokenInformation, IsWellKnownSid, TokenUser, WinBuiltinAdministratorsSid,
        OWNER_SECURITY_INFORMATION, PSID, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    },
    Storage::FileSystem::{
        CreateFileW, GetFileInformationByHandle, QueryDosDeviceW, BY_HANDLE_FILE_INFORMATION,
        CREATE_NEW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

/// Memory that Windows allocated for us.
struct Local(*mut core::ffi::c_void);

impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: only built from pointers that must be released with LocalFree.
        unsafe { LocalFree(self.0) };
    }
}

fn wide(text: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

fn succeeded(result: i32) -> io::Result<()> {
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Calls `f` with the identity of the user running the app.
fn with_user<T>(f: impl FnOnce(PSID) -> io::Result<T>) -> io::Result<T> {
    // A TOKEN_USER followed by its SID, which takes 68 bytes at most. u64 aligns it.
    let mut buffer = [0u64; 16];
    // SAFETY: the pointers are valid for the sizes given, and the SID that `f` gets
    // points into `buffer`, which outlives the call.
    unsafe {
        let mut token = null_mut();
        succeeded(OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY,
            &mut token,
        ))?;
        let token = OwnedHandle::from_raw_handle(token);
        succeeded(GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buffer.as_mut_ptr().cast(),
            size_of_val(&buffer) as u32,
            &mut 0,
        ))?;
        f((*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid)
    }
}

/// Lets in the user, the system and the administrators, like the user's own profile.
/// `P` stops the folder from adding anyone else.
fn private_descriptor() -> io::Result<Local> {
    let user = with_user(|sid| {
        let mut text = null_mut();
        // SAFETY: on success `text` is a string ending in zero that we must release.
        unsafe {
            succeeded(ConvertSidToStringSidW(sid, &mut text))?;
            let _owned = Local(text.cast());
            let length = (0..).take_while(|&i| *text.add(i) != 0).count();
            Ok(String::from_utf16_lossy(std::slice::from_raw_parts(
                text, length,
            )))
        }
    })?;
    let sddl = wide(format!(
        "O:{user}D:P(A;;FA;;;{user})(A;;FA;;;SY)(A;;FA;;;BA)"
    ));
    let mut descriptor = null_mut();
    // SAFETY: `sddl` ends in zero, and on success we must release `descriptor`.
    unsafe {
        succeeded(ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        ))?;
    }
    Ok(Local(descriptor))
}

/// Creates a file for writing that never has the access rules of its folder, not even
/// while it is empty. Fails if the name is taken.
pub fn create_private(path: &Path) -> io::Result<File> {
    // CreateFileW only takes long paths in their `\\?\` form.
    let mut full = std::path::absolute(path)?.into_os_string();
    if let Some(Component::Prefix(prefix)) = Path::new(&full).components().next() {
        if matches!(prefix.kind(), Prefix::Disk(_)) {
            let mut verbatim = OsString::from(r"\\?\");
            verbatim.push(&full);
            full = verbatim;
        }
    }
    let full = wide(full);
    let descriptor = private_descriptor()?;
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    };
    // SAFETY: the path ends in zero, and the attributes and what they point to outlive
    // the call. A valid handle is ours alone.
    unsafe {
        let handle = CreateFileW(
            full.as_ptr(),
            GENERIC_WRITE,
            FILE_SHARE_READ,
            &attributes,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        Ok(File::from_raw_handle(handle))
    }
}

/// Whether the file has no other names (hard links).
pub fn has_one_name(file: &File) -> io::Result<bool> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is open and `info` is valid for writing.
    succeeded(unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) })?;
    Ok(info.nNumberOfLinks == 1)
}

/// Whether the file belongs to the user, or to the administrators, who own what the
/// user creates while running as one.
pub fn is_ours(file: &File) -> io::Result<bool> {
    let (mut owner, mut descriptor) = (null_mut(), null_mut());
    // SAFETY: the handle is open. On success `owner` points into `descriptor`, which we
    // must release and which lives until the end of the function.
    unsafe {
        let error = GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut descriptor,
        );
        if error != 0 {
            return Err(io::Error::from_raw_os_error(error as i32));
        }
        let _owned = Local(descriptor);
        if owner.is_null() {
            return Ok(false);
        }
        Ok(IsWellKnownSid(owner, WinBuiltinAdministratorsSid) != 0
            || with_user(|user| Ok(EqualSid(owner, user) != 0))?)
    }
}

/// What a drive such as `X:` stands for, from the local table of names. Unlike asking
/// for the type of the drive, this cannot reach the network.
pub fn drive_target(drive: &str) -> Option<String> {
    let mut buffer = vec![0u16; 4096];
    // SAFETY: the name ends in zero and the size is that of the buffer.
    let length = unsafe {
        QueryDosDeviceW(
            wide(drive).as_ptr(),
            buffer.as_mut_ptr(),
            buffer.len() as u32,
        )
    };
    // The first of a list of strings ending in zero is the one in use.
    let target = buffer[..length as usize].split(|&c| c == 0).next()?;
    (!target.is_empty()).then(|| OsString::from_wide(target).to_string_lossy().into_owned())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use windows_sys::Win32::Security::{
        Authorization::ConvertSecurityDescriptorToStringSecurityDescriptorW,
        DACL_SECURITY_INFORMATION,
    };

    /// Who has access to a file, and who `create_private` lets in, the user first.
    pub fn who_has_access(file: &File) -> (Vec<String>, Vec<String>) {
        let mut descriptor = null_mut();
        // SAFETY: as in `is_ours`.
        let error = unsafe {
            GetSecurityInfo(
                file.as_raw_handle(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                &mut descriptor,
            )
        };
        assert_eq!(error, 0);
        (
            names(&Local(descriptor)),
            names(&private_descriptor().unwrap()),
        )
    }

    /// The last field of each rule, as in `D:P(A;;FA;;;SY)(A;;FA;;;BA)`.
    fn names(descriptor: &Local) -> Vec<String> {
        let (mut text, mut length) = (null_mut(), 0);
        // SAFETY: on success `text` has `length` units and we must release it.
        unsafe {
            succeeded(ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor.0,
                SDDL_REVISION_1,
                DACL_SECURITY_INFORMATION,
                &mut text,
                &mut length,
            ))
            .unwrap();
            let _owned = Local(text.cast());
            let text = std::slice::from_raw_parts(text, length as usize);
            String::from_utf16_lossy(text)
                .split(')')
                .filter_map(|rule| rule.rsplit_once(';'))
                .map(|(_, name)| name.to_string())
                .collect()
        }
    }
}
