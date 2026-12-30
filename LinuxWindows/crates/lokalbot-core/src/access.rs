use std::io::Write as _;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::paths::LibraryPaths;

pub const MEETINGS_MARKER: &str = "agent-access-enabled";
pub const SCREEN_MARKER: &str = "screen-memory-access-enabled";

pub const PERSONAL_MARKER: &str = "personal-context-access-enabled";
pub const PERSONAL_PROJECTION: &str = "personal-context.json";
pub const CAPABILITY_ENV: &str = "LOKALBOT_AGENT_CAPABILITY";
const CAPABILITY_DIR: &str = "agent-capabilities";
const WAKE_FILE: &str = "agent-wake";
const WAKE_ERROR_FILE: &str = "agent-wake-error";

pub const SETTINGS_CONTROL_MARKER: &str = "settings-control-enabled";

pub const MEETINGS_DISABLED_MESSAGE: &str = "External agent access is off. Enable it in LokalBot → Settings → AI agents → \"Allow external agents to read your meeting library\".";
pub const SCREEN_DISABLED_MESSAGE: &str = "External screen-memory access is off. Enable it separately in LokalBot → Settings → AI agents → \"Allow external agents to read screen memory\".";

pub const SETTINGS_CONTROL_DISABLED_MESSAGE: &str = "External settings access is off. Enable it in LokalBot → Settings → AI agents → \"Allow external agents to change LokalBot settings\".";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScreenScope {
    Today,
    #[default]
    RecentWeek,
    RetainedHistory,
}

impl ScreenScope {
    pub fn label(self) -> &'static str {
        match self {
            ScreenScope::Today => "Today only",
            ScreenScope::RecentWeek => "Last 7 days",
            ScreenScope::RetainedHistory => "All retained history",
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct ScreenProfile {
    scope: ScreenScope,
}

pub fn meetings_access_enabled(paths: &LibraryPaths) -> bool {
    paths.control_dir().join(MEETINGS_MARKER).is_file()
}

pub fn set_meetings_access(paths: &LibraryPaths, enabled: bool) -> std::io::Result<()> {
    let marker = paths.control_dir().join(MEETINGS_MARKER);
    if enabled {
        ensure_private_dir(&paths.control_dir())?;
        write_private_atomic(&marker, uuid::Uuid::new_v4().to_string().as_bytes())?;
        Ok(())
    } else {
        remove_if_exists(&marker)
    }
}

pub fn settings_control_enabled(paths: &LibraryPaths) -> bool {
    paths.control_dir().join(SETTINGS_CONTROL_MARKER).is_file()
}

pub fn set_settings_control(paths: &LibraryPaths, enabled: bool) -> std::io::Result<()> {
    let marker = paths.control_dir().join(SETTINGS_CONTROL_MARKER);
    if enabled {
        ensure_private_dir(&paths.control_dir())?;
        write_private_atomic(&marker, uuid::Uuid::new_v4().to_string().as_bytes())?;
        Ok(())
    } else {
        remove_if_exists(&marker)
    }
}

pub fn meetings_authorization(paths: &LibraryPaths, token: Option<&str>) -> Option<String> {
    use sha2::Digest as _;
    if let Ok(marker) = std::fs::read(paths.control_dir().join(MEETINGS_MARKER)) {
        return Some(format!("global:{}", hex::encode(marker)));
    }
    let token = token?;
    validate_capability(paths, token).then(|| {
        format!(
            "capability:{}",
            hex::encode(sha2::Sha256::digest(token.as_bytes()))
        )
    })
}

pub fn meetings_access_authorized(paths: &LibraryPaths) -> bool {
    let token = std::env::var(CAPABILITY_ENV).ok();
    meetings_authorization(paths, token.as_deref()).is_some()
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CapabilityRecord {
    digest: String,
    #[serde(with = "crate::time::swift_date")]
    expires_at: chrono::DateTime<chrono::Utc>,
}

pub fn issue_agent_capability(
    paths: &LibraryPaths,
    lifetime: chrono::Duration,
) -> std::io::Result<String> {
    use sha2::Digest as _;
    let id = uuid::Uuid::new_v4().hyphenated().to_string();
    let secret = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let record = CapabilityRecord {
        digest: hex::encode(sha2::Sha256::digest(secret.as_bytes())),
        expires_at: chrono::Utc::now() + lifetime.max(chrono::Duration::seconds(60)),
    };
    let dir = paths.control_dir().join(CAPABILITY_DIR);
    ensure_private_dir(&paths.control_dir())?;
    ensure_private_dir(&dir)?;
    let path = dir.join(format!("{id}.json"));
    let bytes = serde_json::to_vec(&record).map_err(std::io::Error::other)?;
    write_private_atomic(&path, &bytes)?;
    Ok(format!("{id}.{secret}"))
}

pub fn revoke_agent_capability(paths: &LibraryPaths, token: &str) -> std::io::Result<()> {
    let Some((id, _)) = token.split_once('.') else {
        return Ok(());
    };
    let path = paths
        .control_dir()
        .join(CAPABILITY_DIR)
        .join(format!("{}.json", id.to_lowercase()));
    remove_if_exists(&path)
}

fn validate_capability(paths: &LibraryPaths, token: &str) -> bool {
    use sha2::Digest as _;
    let Some((id, secret)) = token.split_once('.') else {
        return false;
    };
    if uuid::Uuid::parse_str(id).is_err()
        || secret.len() != 64
        || !secret.chars().all(|c| c.is_ascii_hexdigit())
    {
        return false;
    }
    let path = paths
        .control_dir()
        .join(CAPABILITY_DIR)
        .join(format!("{}.json", id.to_lowercase()));
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    let Ok(record) = serde_json::from_slice::<CapabilityRecord>(&bytes) else {
        return false;
    };
    record.expires_at > chrono::Utc::now()
        && record.digest == hex::encode(sha2::Sha256::digest(secret.as_bytes()))
}

pub fn touch_wake(paths: &LibraryPaths) -> std::io::Result<()> {
    ensure_private_dir(&paths.control_dir())?;
    write_private_atomic(&paths.control_dir().join(WAKE_FILE), b"")
}

pub fn consume_wake(paths: &LibraryPaths) -> bool {
    let path = paths.control_dir().join(WAKE_FILE);
    path.exists() && std::fs::remove_file(path).is_ok()
}

pub fn wake_pending(paths: &LibraryPaths) -> bool {
    paths.control_dir().join(WAKE_FILE).exists()
}

pub fn write_wake_error(paths: &LibraryPaths, message: &str) -> std::io::Result<()> {
    ensure_private_dir(&paths.control_dir())?;
    write_private_atomic(
        &paths.control_dir().join(WAKE_ERROR_FILE),
        message.as_bytes(),
    )
}

pub fn read_wake_error(paths: &LibraryPaths) -> Option<String> {
    let text = std::fs::read_to_string(paths.control_dir().join(WAKE_ERROR_FILE)).ok()?;
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

pub fn clear_wake_error(paths: &LibraryPaths) {
    let _ = remove_if_exists(&paths.control_dir().join(WAKE_ERROR_FILE));
}

pub fn personal_context_enabled(paths: &LibraryPaths) -> bool {
    paths.control_dir().join(PERSONAL_MARKER).is_file()
}

pub fn screen_access_scope(paths: &LibraryPaths) -> Option<ScreenScope> {
    let marker = paths.control_dir().join(SCREEN_MARKER);
    let bytes = std::fs::read(marker).ok()?;
    if bytes.is_empty() {
        return Some(ScreenScope::Today);
    }
    Some(
        serde_json::from_slice::<ScreenProfile>(&bytes)
            .map(|p| p.scope)
            .unwrap_or(ScreenScope::Today),
    )
}

pub fn set_screen_access(paths: &LibraryPaths, scope: Option<ScreenScope>) -> std::io::Result<()> {
    let marker = paths.control_dir().join(SCREEN_MARKER);
    match scope {
        Some(scope) => {
            ensure_private_dir(&paths.control_dir())?;
            let json =
                serde_json::to_vec(&ScreenProfile { scope }).map_err(std::io::Error::other)?;
            write_private_atomic(&marker, &json)?;
            Ok(())
        }
        None => remove_if_exists(&marker),
    }
}

fn remove_if_exists(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

pub fn write_private_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic_with(path, bytes, false)
}

pub fn write_secret_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic_with(path, bytes, true)
}

fn write_atomic_with(path: &Path, bytes: &[u8], holds_secret: bool) -> std::io::Result<()> {
    let dir = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(dir)?;
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp = dir.join(format!(
        ".{file_name}.{}.tmp",
        uuid::Uuid::new_v4().simple()
    ));
    let written = (|| -> std::io::Result<()> {
        let mut file = create_private_new_file(&tmp, holds_secret)?;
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

fn create_private_new_file(path: &Path, holds_secret: bool) -> std::io::Result<std::fs::File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
        let _ = holds_secret;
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
        windows_acl::create_private_file(path, holds_secret)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = holds_secret;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
    }
}

pub fn ensure_private_root(root: &Path) -> std::io::Result<()> {
    let resolved = match std::fs::symlink_metadata(root) {
        Ok(meta) if meta.file_type().is_symlink() => std::fs::canonicalize(root)?,
        _ => root.to_path_buf(),
    };
    ensure_private_dir(&resolved)
}

pub fn ensure_private_dir(dir: &Path) -> std::io::Result<()> {
    if let Some(parent) = dir.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
        match std::fs::DirBuilder::new().mode(0o700).create(dir) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                let meta = std::fs::symlink_metadata(dir)?;
                if !meta.is_dir() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::AlreadyExists,
                        "path exists and is not a directory",
                    ));
                }
            }
            Err(err) => return Err(err),
        }
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        Ok(())
    }
    #[cfg(windows)]
    {
        windows_acl::ensure_private_dir(dir)
    }
    #[cfg(not(any(unix, windows)))]
    {
        std::fs::create_dir_all(dir)
    }
}

pub fn restrict_file(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
    }
    #[cfg(windows)]
    {
        windows_acl::restrict_existing_file(path)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
        Ok(())
    }
}

pub fn restrict_sqlite_files(db_path: &Path) -> std::io::Result<()> {
    restrict_file(db_path)?;
    for suffix in ["-wal", "-shm"] {
        let mut sidecar = db_path.as_os_str().to_os_string();
        sidecar.push(suffix);
        let path = std::path::PathBuf::from(sidecar);
        match restrict_file(&path) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

#[cfg(windows)]
mod windows_acl {
    use std::ffi::c_void;
    use std::os::windows::io::FromRawHandle as _;
    use std::path::Path;

    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, GENERIC_WRITE, GetLastError, HANDLE,
        HLOCAL, INVALID_HANDLE_VALUE, LocalFree,
    };
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        SDDL_REVISION_1, SE_FILE_OBJECT, SetNamedSecurityInfoW,
    };
    use windows_sys::Win32::Security::{
        ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, GetTokenInformation,
        PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
        TOKEN_QUERY, TOKEN_USER, TokenUser,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CREATE_NEW, CreateDirectoryW, CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_NONE,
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

    fn wide_path(path: &Path) -> std::io::Result<Vec<u16>> {
        lokalbot_infer_ipc::private_fs::win32_path(path)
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

    fn owner_security_descriptor(for_directory: bool) -> std::io::Result<LocalFreeGuard> {
        let sid = current_user_sid()?;
        let sddl = if for_directory {
            format!("D:P(A;OICI;FA;;;{sid})")
        } else {
            format!("D:P(A;;FA;;;{sid})")
        };
        let wide: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide.as_ptr(),
                SDDL_REVISION_1,
                &raw mut sd,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || sd.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        Ok(LocalFreeGuard(sd))
    }

    fn apply_owner_dacl(path: &Path, for_directory: bool) -> std::io::Result<()> {
        let sd = owner_security_descriptor(for_directory)?;
        let mut dacl_present = 0i32;
        let mut dacl: *mut ACL = std::ptr::null_mut();
        let mut dacl_defaulted = 0i32;
        let ok = unsafe {
            GetSecurityDescriptorDacl(
                sd.0,
                &raw mut dacl_present,
                &raw mut dacl,
                &raw mut dacl_defaulted,
            )
        };
        if ok == 0 || dacl_present == 0 || dacl.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let mut wide = wide_path(path)?;
        let status = unsafe {
            SetNamedSecurityInfoW(
                wide.as_mut_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                dacl,
                std::ptr::null_mut(),
            )
        };
        if status != ERROR_SUCCESS {
            return Err(std::io::Error::from_raw_os_error(status as i32));
        }
        Ok(())
    }

    pub(super) fn create_private_file(
        path: &Path,
        holds_secret: bool,
    ) -> std::io::Result<std::fs::File> {
        let sd = owner_security_descriptor(false)?;
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: 0,
        };
        let wide = wide_path(path)?;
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
        let file = unsafe { std::fs::File::from_raw_handle(handle as _) };
        if holds_secret {
            lokalbot_infer_ipc::private_fs::require_persistent_acls(&file, path)?;
        }
        Ok(file)
    }

    pub(super) fn ensure_private_dir(dir: &Path) -> std::io::Result<()> {
        let sd = owner_security_descriptor(true)?;
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: 0,
        };
        let wide = wide_path(dir)?;
        let ok = unsafe { CreateDirectoryW(wide.as_ptr(), &raw const sa) };
        if ok != 0 {
            return Ok(());
        }
        let err = unsafe { GetLastError() };
        if err != ERROR_ALREADY_EXISTS {
            return Err(std::io::Error::from_raw_os_error(err as i32));
        }
        let meta = std::fs::symlink_metadata(dir)?;
        if !meta.is_dir() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "path exists and is not a directory",
            ));
        }
        apply_owner_dacl(dir, true)
    }

    pub(super) fn restrict_existing_file(path: &Path) -> std::io::Result<()> {
        apply_owner_dacl(path, false)
    }
}

pub fn origin_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.trim().split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty()
        || authority.contains(['@', '\\'])
        || authority
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    Some(format!(
        "{}://{}",
        scheme.to_lowercase(),
        authority.to_lowercase()
    ))
}

pub fn host_of(url: &str) -> Option<String> {
    let origin = origin_of(url)?;
    let authority = origin.split_once("://")?.1.to_string();
    if let Some(stripped) = authority.strip_prefix('[') {
        return stripped.split(']').next().map(str::to_string);
    }
    Some(
        authority
            .rsplit_once(':')
            .map(|(h, p)| {
                if p.chars().all(|c| c.is_ascii_digit()) {
                    h.to_string()
                } else {
                    authority.clone()
                }
            })
            .unwrap_or(authority),
    )
}

pub fn is_loopback_url(url: &str) -> bool {
    let Some(host) = host_of(url) else {
        return false;
    };
    let name = host.strip_suffix('.').unwrap_or(&host);
    if name == "localhost" {
        return true;
    }
    match name.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => v4.is_loopback(),
        Ok(IpAddr::V6(v6)) => {
            v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
        Err(_) => false,
    }
}

pub fn is_private_network_url(url: &str) -> bool {
    let Some(host) = host_of(url) else {
        return false;
    };
    if host.is_empty() || is_loopback_url(url) {
        return false;
    }
    let host = host.split('%').next().unwrap_or_default();
    if host.contains(':') {
        return host.parse::<Ipv6Addr>().is_ok_and(|v6| {
            let first = v6.segments()[0];
            (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
        });
    }
    if let Ok(v4) = host.parse::<Ipv4Addr>() {
        let [a, b, ..] = v4.octets();
        return v4.is_private() || v4.is_link_local() || (a == 100 && (64..=127).contains(&b));
    }
    let name = host.strip_suffix('.').unwrap_or(host);
    !name.is_empty()
        && (name.ends_with(".local") || name.ends_with(".home.arpa") || name.ends_with(".ts.net"))
}

pub fn remote_block_reason(url: &str, approved: &[String]) -> Option<String> {
    let Some(origin) =
        origin_of(url).filter(|o| o.starts_with("http://") || o.starts_with("https://"))
    else {
        return Some("The server URL is not valid.".into());
    };
    if is_loopback_url(url) {
        return None;
    }
    if !origin.starts_with("https://") {
        return Some(format!(
            "Remote inference server {origin} is not encrypted. Use HTTPS, or run the server on this computer."
        ));
    }
    if approved.iter().any(|a| a.eq_ignore_ascii_case(&origin)) {
        None
    } else {
        Some(format!(
            "Allow sending context to {origin} in Settings → Models first."
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_and_private_detection() {
        assert!(is_loopback_url("http://127.0.0.1:17872/v1"));
        assert!(is_loopback_url("http://localhost:11434"));
        assert!(!is_loopback_url("http://0.0.0.0:8080"));
        assert!(is_private_network_url("http://192.168.1.20:8080"));
        assert!(is_private_network_url("http://100.101.1.2"));
        assert!(is_private_network_url("http://gpu-box.ts.net"));
        assert!(!is_private_network_url("https://api.openai.com"));
    }

    #[test]
    fn private_network_matches_the_mac() {
        for url in [
            "http://10.0.0.1",
            "http://172.16.0.1",
            "http://172.31.255.1",
            "http://192.168.0.1:8080",
            "http://169.254.1.1",
            "http://100.64.0.1",
            "http://100.127.255.1",
            "http://[fd7a:115c:a1e0::1]:11434",
            "http://[fe80::1%25en0]",
            "http://gpu.local",
            "http://gpu.local.",
            "http://nas.home.arpa",
            "http://gpu.tail1234.ts.net",
        ] {
            assert!(is_private_network_url(url), "{url}");
        }
        for url in [
            "http://localhost:11434",
            "http://127.0.0.1",
            "http://[::1]:8080",
            "http://172.32.0.1",
            "http://100.63.0.1",
            "http://100.128.0.1",
            "http://8.8.8.8",
            "http://[2001:db8::1]",
            "http://[2001:db8::1%25en0]",
            "http://example.com",
            "http://example.local.evil.com",
            "http://gpu",
            "http://gpu.",
            "http://.",
        ] {
            assert!(!is_private_network_url(url), "{url}");
        }
    }

    #[test]
    fn think_refuses_plain_http_off_this_computer_even_when_approved() {
        for (url, origin) in [
            ("http://192.168.1.20:8080/v1", "http://192.168.1.20:8080"),
            ("http://100.101.1.2:11434", "http://100.101.1.2:11434"),
            ("http://[fd7a:115c::1]:11434", "http://[fd7a:115c::1]:11434"),
            (
                "http://gpu.tail1234.ts.net/v1",
                "http://gpu.tail1234.ts.net",
            ),
            ("http://gpu.local:11434", "http://gpu.local:11434"),
            ("http://gpu/v1", "http://gpu"),
        ] {
            let reason = remote_block_reason(url, &[origin.to_string()]);
            assert!(
                reason.as_deref().is_some_and(|r| r.contains("HTTPS")),
                "{url}: {reason:?}"
            );
        }
        for (url, origin) in [
            ("https://192.168.1.20:8080/v1", "https://192.168.1.20:8080"),
            (
                "https://gpu.tail1234.ts.net/v1",
                "https://gpu.tail1234.ts.net",
            ),
        ] {
            assert_eq!(remote_block_reason(url, &[origin.to_string()]), None);
            assert!(remote_block_reason(url, &[]).is_some());
        }
        assert_eq!(remote_block_reason("http://127.0.0.1:11434", &[]), None);
        assert!(remote_block_reason("ftp://localhost/v1", &[]).is_some());
        assert!(remote_block_reason("file://localhost/etc", &[]).is_some());
    }

    #[test]
    fn ambiguous_authorities_are_not_origins() {
        for url in [
            "https://evil.example\\@localhost/v1",
            "https://evil.example:443\\@127.0.0.1/v1",
            "https://\\evil.example@localhost",
            "https://user:secret@localhost:11434/v1",
            "https://evil.example\t@localhost/v1",
            "https://local host/v1",
        ] {
            assert_eq!(origin_of(url), None, "{url}");
            assert!(!is_loopback_url(url), "{url}");
            assert!(!is_private_network_url(url), "{url}");
            assert_eq!(
                remote_block_reason(url, &["https://evil.example".to_string()]).as_deref(),
                Some("The server URL is not valid."),
                "{url}"
            );
        }
        assert_eq!(
            origin_of("https://openrouter.ai/api/v1?x=a@b\\c#@localhost").as_deref(),
            Some("https://openrouter.ai")
        );
        assert!(is_loopback_url("http://[::1]:8080/v1"));
    }

    #[test]
    fn remote_servers_need_https_and_approval() {
        assert_eq!(remote_block_reason("http://localhost:1234/v1", &[]), None);
        assert!(
            remote_block_reason("http://example.com/v1", &[])
                .unwrap()
                .contains("HTTPS")
        );
        let approved = vec!["https://openrouter.ai".to_string()];
        assert_eq!(
            remote_block_reason("https://openrouter.ai/api/v1", &approved),
            None
        );
        assert!(remote_block_reason("https://api.openai.com/v1", &approved).is_some());
    }

    #[test]
    fn markers_toggle() {
        let dir = tempfile::tempdir().unwrap();
        let paths = LibraryPaths::new(dir.path());
        assert!(!meetings_access_enabled(&paths));
        set_meetings_access(&paths, true).unwrap();
        assert!(meetings_access_enabled(&paths));
        set_meetings_access(&paths, false).unwrap();
        assert!(!meetings_access_enabled(&paths));
        set_screen_access(&paths, Some(ScreenScope::Today)).unwrap();
        assert_eq!(screen_access_scope(&paths), Some(ScreenScope::Today));
        set_screen_access(&paths, None).unwrap();
        assert_eq!(screen_access_scope(&paths), None);
    }

    #[test]
    fn screen_markers_parse_like_the_mac() {
        let dir = tempfile::tempdir().unwrap();
        let paths = LibraryPaths::new(dir.path());
        let marker = paths.control_dir().join(SCREEN_MARKER);
        std::fs::create_dir_all(paths.control_dir()).unwrap();
        assert_eq!(ScreenScope::default(), ScreenScope::RecentWeek);
        std::fs::write(&marker, b"").unwrap();
        assert_eq!(screen_access_scope(&paths), Some(ScreenScope::Today));
        for content in [&b"\n"[..], &b"{"[..], &br#"{"scope":"forever"}"#[..]] {
            std::fs::write(&marker, content).unwrap();
            assert_eq!(screen_access_scope(&paths), Some(ScreenScope::Today));
        }
    }

    #[test]
    fn capability_tokens_authorize_until_revoked() {
        let dir = tempfile::tempdir().unwrap();
        let paths = LibraryPaths::new(dir.path());
        assert_eq!(meetings_authorization(&paths, None), None);
        let token = issue_agent_capability(&paths, chrono::Duration::hours(1)).unwrap();
        let grant = meetings_authorization(&paths, Some(&token)).unwrap();
        assert!(grant.starts_with("capability:"));
        assert_eq!(meetings_authorization(&paths, Some("bogus.token")), None);
        revoke_agent_capability(&paths, &token).unwrap();
        assert_eq!(meetings_authorization(&paths, Some(&token)), None);
        set_meetings_access(&paths, true).unwrap();
        assert!(
            meetings_authorization(&paths, None)
                .unwrap()
                .starts_with("global:")
        );
    }

    #[test]
    fn control_wake_and_gate_files_have_private_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let paths = LibraryPaths::new(dir.path());

        touch_wake(&paths).unwrap();
        write_wake_error(&paths, "server unavailable").unwrap();
        set_meetings_access(&paths, true).unwrap();
        set_settings_control(&paths, true).unwrap();
        set_screen_access(&paths, Some(ScreenScope::Today)).unwrap();
        let token = issue_agent_capability(&paths, chrono::Duration::hours(1)).unwrap();
        let cap_id = token.split('.').next().unwrap().to_lowercase();
        assert!(
            paths
                .control_dir()
                .join(CAPABILITY_DIR)
                .join(format!("{cap_id}.json"))
                .is_file()
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&paths.control_dir()), 0o700);
            assert_eq!(mode(&paths.control_dir().join(CAPABILITY_DIR)), 0o700);
            assert_eq!(mode(&paths.control_dir().join(WAKE_FILE)), 0o600);
            assert_eq!(mode(&paths.control_dir().join(WAKE_ERROR_FILE)), 0o600);
            assert_eq!(mode(&paths.control_dir().join(MEETINGS_MARKER)), 0o600);
            assert_eq!(
                mode(&paths.control_dir().join(SETTINGS_CONTROL_MARKER)),
                0o600
            );
            assert_eq!(mode(&paths.control_dir().join(SCREEN_MARKER)), 0o600);
            assert_eq!(
                mode(
                    &paths
                        .control_dir()
                        .join(CAPABILITY_DIR)
                        .join(format!("{cap_id}.json"))
                ),
                0o600
            );

            std::fs::set_permissions(paths.control_dir(), std::fs::Permissions::from_mode(0o755))
                .unwrap();
            let wake_path = paths.control_dir().join(WAKE_FILE);
            std::fs::set_permissions(&wake_path, std::fs::Permissions::from_mode(0o644)).unwrap();
            touch_wake(&paths).unwrap();
            assert_eq!(mode(&paths.control_dir()), 0o700);
            assert_eq!(mode(&wake_path), 0o600);
        }

        let blocking_dir = paths.control_dir().join("occupied");
        std::fs::create_dir(&blocking_dir).unwrap();
        assert!(write_private_atomic(&blocking_dir, b"x").is_err());
        let leftovers: Vec<_> = std::fs::read_dir(paths.control_dir())
            .unwrap()
            .filter_map(std::result::Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_storage_root_opens_but_symlinked_control_paths_are_refused() {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("library-on-another-disk");
        std::fs::create_dir(&target).unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).unwrap();
        let link = dir.path().join("LokalBot");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let library = crate::Library::open(LibraryPaths::new(&link));
        assert!(library.is_ok(), "{:?}", library.err());
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(mode(&target), 0o700);
        assert!(target.join("lokalbotv3.sqlite").is_file());

        let paths = LibraryPaths::new(&link);
        let elsewhere = dir.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, paths.control_dir()).unwrap();
        assert!(ensure_private_dir(&paths.control_dir()).is_err());
        assert!(set_meetings_access(&paths, true).is_err());
        assert!(!elsewhere.join(MEETINGS_MARKER).exists());
    }

    #[test]
    fn loopback_url_handles_trailing_dot_and_ipv4_mapped_ipv6() {
        for url in [
            "http://localhost:11434",
            "http://localhost.:11434",
            "http://127.0.0.1:8080",
            "http://[::1]:8080",
            "http://[::ffff:127.0.0.1]:8080",
            "http://[::ffff:7f00:1]:8080",
            "http://[0:0:0:0:0:ffff:127.0.0.1]:8080",
        ] {
            assert!(is_loopback_url(url), "{url}");
        }
        for url in [
            "http://0.0.0.0:11434",
            "http://[::ffff:10.0.0.1]:8080",
            "http://localhost.example.com:8080",
            "http://api.localhost.:8080",
            "http://evil.localhost:11434",
        ] {
            assert!(!is_loopback_url(url), "{url}");
        }
    }

    #[test]
    fn secret_writes_use_the_same_private_atomic_path() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("llama-server-17872.json");
        write_secret_atomic(&path, b"{\"authenticationToken\":\"t\"}").unwrap();
        assert_eq!(
            std::fs::read(&path).unwrap(),
            b"{\"authenticationToken\":\"t\"}"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }
}
