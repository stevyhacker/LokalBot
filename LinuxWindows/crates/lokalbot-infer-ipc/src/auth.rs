use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DaemonMarker {
    pub pid: u32,
    pub owner_pid: u32,
    pub abi_version: u32,
    pub backend_id: String,
    pub socket_path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_port: Option<u16>,
    pub authentication_token: String,
}

pub fn generate_bearer_token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

pub fn constant_time_eq(lhs: &[u8], rhs: &[u8]) -> bool {
    if lhs.len() != rhs.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&a, &b) in lhs.iter().zip(rhs.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

pub fn write_marker(path: &Path, marker: &DaemonMarker) -> Result<()> {
    let payload = serde_json::to_vec_pretty(marker)?;
    write_private_atomic(path, &payload)?;
    Ok(())
}

fn write_private_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(dir)?;
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp = dir.join(format!(".{file_name}.{}.tmp", Uuid::new_v4().simple()));
    let written = (|| -> std::io::Result<()> {
        let mut file = create_private_new_file(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)?;
        Ok(())
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

fn create_private_new_file(path: &Path) -> std::io::Result<std::fs::File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        Ok(file)
    }
    #[cfg(windows)]
    {
        windows_acl::create_private_file(path)
    }
    #[cfg(not(any(unix, windows)))]
    {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
    }
}

#[cfg(windows)]
mod windows_acl {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt as _;
    use std::os::windows::io::FromRawHandle as _;
    use std::path::Path;

    use windows_sys::Win32::Foundation::{
        CloseHandle, GENERIC_WRITE, HANDLE, HLOCAL, INVALID_HANDLE_VALUE, LocalFree,
    };
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{
        GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
        TokenUser,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CREATE_NEW, CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_NONE,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    struct HandleGuard(HANDLE);

    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    struct LocalFreeGuard(HLOCAL);

    impl Drop for LocalFreeGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    LocalFree(self.0);
                }
            }
        }
    }

    fn current_user_sid() -> std::io::Result<String> {
        unsafe {
            let mut token: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) == 0 {
                return Err(std::io::Error::last_os_error());
            }
            let _token_guard = HandleGuard(token);
            let mut needed = 0u32;
            let _ = GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &raw mut needed);
            let min_bytes = std::mem::size_of::<TOKEN_USER>();
            let byte_len = (needed as usize).max(min_bytes);
            let word_len = byte_len.div_ceil(std::mem::size_of::<usize>());
            let mut aligned = vec![0usize; word_len];
            let buf_bytes = u32::try_from(aligned.len() * std::mem::size_of::<usize>())
                .map_err(|_| std::io::Error::other("token buffer size overflow"))?;
            let ok = GetTokenInformation(
                token,
                TokenUser,
                aligned.as_mut_ptr().cast::<c_void>(),
                buf_bytes,
                &raw mut needed,
            );
            if ok == 0 {
                return Err(std::io::Error::last_os_error());
            }
            if (needed as usize) < min_bytes {
                return Err(std::io::Error::other("truncated TOKEN_USER buffer"));
            }
            let user = &*aligned.as_ptr().cast::<TOKEN_USER>();
            let mut sid_ptr: *mut u16 = std::ptr::null_mut();
            if ConvertSidToStringSidW(user.User.Sid, &raw mut sid_ptr) == 0 || sid_ptr.is_null() {
                return Err(std::io::Error::last_os_error());
            }
            let _sid_guard = LocalFreeGuard(sid_ptr.cast());
            let mut len = 0usize;
            while *sid_ptr.add(len) != 0 {
                len += 1;
            }
            Ok(String::from_utf16_lossy(std::slice::from_raw_parts(
                sid_ptr, len,
            )))
        }
    }

    pub(super) fn create_private_file(path: &Path) -> std::io::Result<std::fs::File> {
        let sid = current_user_sid()?;
        let sddl = format!("D:P(A;;FA;;;{sid})");
        let sddl_wide: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl_wide.as_ptr(),
                SDDL_REVISION_1,
                &raw mut sd,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || sd.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let _sd_guard = LocalFreeGuard(sd);
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };
        let wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_WRITE,
                FILE_SHARE_NONE,
                &raw const sa,
                CREATE_NEW,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        Ok(unsafe { std::fs::File::from_raw_handle(handle as _) })
    }
}

pub fn read_marker(path: &Path) -> Option<DaemonMarker> {
    let data = std::fs::read(path).ok()?;
    serde_json::from_slice(&data).ok()
}

pub fn remove_marker_if_pid(path: &Path, pid: u32) {
    if read_marker(path).is_some_and(|marker| marker.pid == pid) {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bearer_tokens_are_unique_and_constant_time_checked() {
        let a = generate_bearer_token();
        let b = generate_bearer_token();
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
        assert!(constant_time_eq(a.as_bytes(), a.as_bytes()));
        assert!(!constant_time_eq(a.as_bytes(), b.as_bytes()));
        assert!(!constant_time_eq(b"short", b"longer"));
    }

    #[test]
    fn marker_writes_with_0600_permissions_and_cleans_up_by_pid() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lokalbot-inferd.pid.json");
        let marker = DaemonMarker {
            pid: 4242,
            owner_pid: 1001,
            abi_version: 1,
            backend_id: "lokalbot-infer-ggml".into(),
            socket_path: dir.path().join("inferd.sock"),
            http_port: Some(17_872),
            authentication_token: generate_bearer_token(),
        };
        write_marker(&path, &marker).unwrap();
        assert_eq!(read_marker(&path), Some(marker));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        remove_marker_if_pid(&path, 9999);
        assert!(path.exists());
        remove_marker_if_pid(&path, 4242);
        assert!(!path.exists());
    }

    #[test]
    fn marker_tightens_loose_target_and_cleans_up_temp_on_failure() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lokalbot-inferd.pid.json");
        std::fs::write(&path, b"stale").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        let marker = DaemonMarker {
            pid: 5150,
            owner_pid: 2002,
            abi_version: 1,
            backend_id: "lokalbot-infer-ggml".into(),
            socket_path: dir.path().join("inferd.sock"),
            http_port: Some(17_872),
            authentication_token: generate_bearer_token(),
        };
        write_marker(&path, &marker).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let blocking_dir = dir.path().join("occupied.json");
        std::fs::create_dir(&blocking_dir).unwrap();
        assert!(write_marker(&blocking_dir, &marker).is_err());
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(std::result::Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
    }
}
