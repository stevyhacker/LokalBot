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
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let payload = serde_json::to_vec_pretty(marker)?;
    let tmp = path.with_extension(format!("tmp-{}", Uuid::new_v4().simple()));
    std::fs::write(&tmp, &payload)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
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
}
