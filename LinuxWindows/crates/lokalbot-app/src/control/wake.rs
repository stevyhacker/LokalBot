use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use gpui_kit::{AppContext as _, Context};
use lokalbot_ai::runtime::Lease;
use lokalbot_core::settings::SummarizerBackend;
use lokalbot_core::{LibraryPaths, access};
use parking_lot::Mutex;
use serde::Deserialize;

use super::ControlHost;

const LEASE_TTL: Duration = Duration::from_secs(600);
const CAPABILITY_DIR: &str = "agent-capabilities";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CapabilityRecord {
    digest: String,
    #[serde(with = "lokalbot_core::time::swift_date")]
    expires_at: DateTime<Utc>,
}

fn has_active_capability_at(paths: &LibraryPaths, now: DateTime<Utc>) -> bool {
    let dir = paths.control_dir().join(CAPABILITY_DIR);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file()
            || path.extension().and_then(|ext| ext.to_str()) != Some("json")
            || path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .and_then(|stem| uuid::Uuid::parse_str(stem).ok())
                .is_none()
        {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let Ok(record) = serde_json::from_slice::<CapabilityRecord>(&bytes) else {
            continue;
        };
        if record.digest.len() == 64
            && record.digest.chars().all(|c| c.is_ascii_hexdigit())
            && record.expires_at > now
        {
            return true;
        }
    }
    false
}

fn wake_authorized(paths: &LibraryPaths) -> bool {
    access::meetings_access_enabled(paths) || has_active_capability_at(paths, Utc::now())
}

#[derive(Default)]
pub struct WakeState {
    lease: Arc<Mutex<Option<(Lease, Instant)>>>,
    busy: bool,
}

impl ControlHost {
    pub(super) fn tick_wake(&mut self, cx: &mut Context<Self>) {
        let expired = self
            .wake
            .lease
            .lock()
            .as_ref()
            .is_some_and(|(_, since)| since.elapsed() >= LEASE_TTL);
        let authorized = wake_authorized(&self.paths);
        if expired || !authorized {
            self.wake.lease.lock().take();
        }
        if self.wake.busy || !authorized || !access::consume_wake(&self.paths) {
            return;
        }
        let settings = self.data.read(cx).settings.clone();
        let paths = self.paths.clone();
        let resolved = match settings.summarizer_backend {
            SummarizerBackend::BuiltIn => lokalbot_ai::catalog::entry(&settings.built_in_model_id)
                .filter(|entry| lokalbot_ai::catalog::is_downloaded(&paths, entry))
                .ok_or("The built-in model isn't downloaded. Open LokalBot → Settings → Models and download it, then ask again."),
            SummarizerBackend::ChatGptPlan
            | SummarizerBackend::ClaudePlan
            | SummarizerBackend::AntigravityPlan
            | SummarizerBackend::GeminiPlan => Err("The Think model is set to your plan; ask_library answers with LokalBot's built-in engine. Pick a built-in model in LokalBot → Settings → Models."),
            SummarizerBackend::Ollama | SummarizerBackend::OpenAICompatible => Err("The Think model is set to an external server; ask_library answers with LokalBot's built-in engine. Pick a built-in model in LokalBot → Settings → Models."),
        };
        let entry = match resolved {
            Ok(entry) => entry,
            Err(reason) => {
                let _ = access::write_wake_error(&paths, reason);
                return;
            }
        };
        let Some(engine) = cx
            .try_global::<crate::bridge::EngineHandle>()
            .map(|e| e.0.clone())
        else {
            let _ = access::write_wake_error(&paths, "LokalBot's engine isn't running.");
            return;
        };
        self.wake.busy = true;
        let slot = self.wake.lease.clone();
        cx.spawn(async move |this, cx| {
            let started = cx
                .background_spawn(async move { engine.runtime().main_server(entry) })
                .await;
            let _ = this.update(cx, |host, _| {
                host.wake.busy = false;
                match started {
                    Ok(lease) => {
                        *slot.lock() = Some((lease, Instant::now()));
                        access::clear_wake_error(&host.paths);
                    }
                    Err(err) => {
                        let _ = access::write_wake_error(
                            &host.paths,
                            &format!("LokalBot's model server failed to start: {err:#}"),
                        );
                    }
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_capability_authorizes_wake_when_global_meetings_access_is_off() {
        let dir = tempfile::tempdir().unwrap();
        let paths = LibraryPaths::new(dir.path());
        assert!(!access::meetings_access_enabled(&paths));
        assert!(!wake_authorized(&paths));

        let token = access::issue_agent_capability(&paths, chrono::Duration::minutes(5)).unwrap();
        assert!(!access::meetings_access_enabled(&paths));
        assert!(wake_authorized(&paths));
        assert!(!has_active_capability_at(
            &paths,
            Utc::now() + chrono::Duration::hours(1)
        ));

        access::revoke_agent_capability(&paths, &token).unwrap();
        assert!(!wake_authorized(&paths));

        access::set_meetings_access(&paths, true).unwrap();
        assert!(wake_authorized(&paths));
    }
}
