#![cfg(unix)]

use std::process::Command;
use std::time::{Duration, Instant};

#[test]
fn sigterm_removes_the_private_fallback_socket_and_marker() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("daemon.json");
    let socket = dir.path().join("long-path-".repeat(12)).join("ipc.sock");
    let mut child = Command::new(env!("CARGO_BIN_EXE_lokalbot-inferd"))
        .arg("--in-memory-backend")
        .arg("--socket")
        .arg(&socket)
        .arg("--marker")
        .arg(&marker)
        .arg("--owner-pid")
        .arg(std::process::id().to_string())
        .env_remove("LOKALBOT_INFER_LEGACY")
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !marker.exists() && Instant::now() < deadline {
        assert!(child.try_wait().unwrap().is_none());
        std::thread::sleep(Duration::from_millis(10));
    }
    let published = lokalbot_infer_ipc::read_marker(&marker);
    let signal = unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };
    let deadline = Instant::now() + Duration::from_secs(2);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("helper did not stop during the SIGTERM grace period");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(signal, 0);
    let bound = published.unwrap().socket_path;
    assert_ne!(bound, socket);
    assert!(!bound.exists(), "stale socket at {}", bound.display());
    assert!(!bound.parent().unwrap().exists());
    assert!(child.wait().unwrap().success());
    assert!(!marker.exists());
}
