use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use chrono::{DateTime, Utc};

use crate::{EngineEvent, RetentionStatus, Shared};

const FIRST_PASS_DELAY: Duration = Duration::from_secs(30);
const INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

fn prune_cotyping_learning(shared: &Shared, now: DateTime<Utc>) -> Result<bool> {
    let pruner = shared.autocomplete_prune.lock().clone();
    match pruner {
        Some(pruner) => pruner.prune(now),
        None => {
            if shared.is_shutting_down() {
                return Ok(false);
            }
            crate::autocomplete::prune_learning_file(shared.library.paths().root(), now, || {
                crate::secrets::cotyping_learning_key(false)
            })
        }
    }
}

fn expire_speaker_evidence_with(
    shared: &Shared,
    memory: &lokalbot_core::voice::VoiceMemory,
    retention_days: u32,
    now: DateTime<Utc>,
) {
    let meetings = match shared.library.list_all_meetings() {
        Ok(meetings) => meetings,
        Err(err) => {
            log::warn!("retention speaker evidence cleanup failed: {err:#}");
            return;
        }
    };
    memory.expire(&meetings, retention_days, now);
    memory.revoke_removed_meetings(&meetings);
}

fn expire_speaker_evidence(shared: &Shared, retention_days: u32, now: DateTime<Utc>) {
    let memory = crate::voice::memory(&shared.library);
    expire_speaker_evidence_with(shared, &memory, retention_days, now);
}

fn run_pass(shared: &Shared) {
    let settings = shared.settings();
    let now = Utc::now();
    let error = match shared.library.apply_retention(&settings, now) {
        Ok(report) => {
            log::info!(
                "retention pass: {} images, {} texts, {} titles, {} agent sessions, {} orphans, {} failures",
                report.pixels_removed,
                report.texts_removed,
                report.activity_titles_cleared,
                report.agent_sessions_removed,
                report.orphans_removed,
                report.failures.len()
            );
            if !report.days.is_empty() {
                let mut days: Vec<_> = report
                    .days
                    .iter()
                    .map(|at| lokalbot_core::time::local_day(*at))
                    .collect();
                days.sort_unstable();
                days.dedup();
                lokalbot_ai::digest::purge_cache(&days);
                shared.exports.reconsider_daily(&days);
                shared.routines.reconsider_evidence();
                shared.emit(EngineEvent::LibraryChanged);
            }
            (!report.failures.is_empty()).then(|| report.failures.join("\n"))
        }
        Err(err) => {
            log::warn!("retention pass failed: {err:#}");
            Some(format!("{err:#}"))
        }
    };
    if let Err(err) = shared.library.dictation_log().prune() {
        log::warn!("retention dictation learning log prune skipped: {err:#}");
    }
    if let Err(err) = shared.recent_dictations.prune(shared, now) {
        log::warn!("retention recent dictations prune skipped: {err:#}");
    }
    if let Err(err) = prune_cotyping_learning(shared, now) {
        log::warn!("retention cotyping learning prune skipped: {err:#}");
    }
    expire_speaker_evidence(shared, settings.retention_days, now);
    let status = RetentionStatus {
        last_run: Some(now),
        last_error: error,
    };
    *shared.retention.lock() = status.clone();
    shared.emit(EngineEvent::Retention(status));
}

pub fn run_now(shared: Arc<Shared>) {
    let spawned = std::thread::Builder::new()
        .name("lokalbot-retention-now".into())
        .spawn(move || run_pass(&shared));
    if let Err(err) = spawned {
        log::warn!("could not run retention: {err}");
    }
}

pub fn start(shared: Arc<Shared>) {
    let spawned = std::thread::Builder::new()
        .name("lokalbot-retention".into())
        .spawn(move || {
            shared.emit(EngineEvent::Retention(RetentionStatus {
                last_run: shared.library.last_retention_pass(),
                last_error: None,
            }));
            let mut next = Instant::now() + FIRST_PASS_DELAY;
            while !shared.is_shutting_down() {
                std::thread::sleep(Duration::from_secs(1));
                if Instant::now() < next {
                    continue;
                }
                next = Instant::now() + INTERVAL;
                run_pass(&shared);
            }
        });
    if let Err(err) = spawned {
        log::warn!("could not start retention: {err}");
    }
}

#[cfg(test)]
mod tests {
    use chrono::Duration as ChronoDuration;
    use lokalbot_ai::autocomplete::learning::{Example, FILE_NAME, RETENTION_DAYS, Snapshot};
    use lokalbot_core::dictation_history::{self, Entry, MAXIMUM_AGE_DAYS, Outcome};
    use lokalbot_core::{Library, LibraryPaths, Settings};
    use uuid::Uuid;

    use super::*;

    #[test]
    fn prune_recent_dictations_drops_expired_and_preserves_on_locked_keyring() {
        let dir = tempfile::tempdir().unwrap();
        let key = [9u8; dictation_history::KEY_BYTES];
        let now = Utc::now();
        let old = Entry {
            id: Uuid::new_v4(),
            text: "old".into(),
            date: now - ChronoDuration::days(MAXIMUM_AGE_DAYS + 1),
            outcome: Outcome::Copied,
            app_name: None,
        };
        let fresh = Entry {
            id: Uuid::new_v4(),
            text: "fresh".into(),
            date: now - ChronoDuration::hours(2),
            outcome: Outcome::Inserted,
            app_name: None,
        };
        let path = dictation_history::path(dir.path());
        dictation_history::save(&path, &key, &[old.clone(), fresh.clone()]).unwrap();

        let recent = crate::dictation::Recent::new(dir.path());
        assert!(
            recent
                .prune_with(now, || Err(anyhow::anyhow!("keyring locked")))
                .is_err()
        );
        assert!(path.exists());

        let kept = recent.prune_with(now, || Ok(key)).unwrap().unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].text, "fresh");
        assert_eq!(recent.entries().len(), 1);
        assert_eq!(recent.entries()[0].text, "fresh");

        let later = now + ChronoDuration::days(MAXIMUM_AGE_DAYS + 1);
        let emptied = recent.prune_with(later, || Ok(key)).unwrap().unwrap();
        assert!(emptied.is_empty());
        assert!(recent.entries().is_empty());
        assert!(!path.exists());
    }

    #[test]
    fn recent_dictations_save_racing_with_prune_never_loses_concurrent_save() {
        use std::sync::mpsc::channel;

        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(LibraryPaths::new(dir.path())).unwrap();
        let events = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let sink = events.clone();
        let shared = Shared::for_tests(library, Settings::default(), move |event| {
            if let EngineEvent::RecentDictations(entries) = event {
                sink.lock().push(entries);
            }
        });
        let key = [9u8; dictation_history::KEY_BYTES];
        let now = Utc::now();
        let old = Entry {
            id: Uuid::new_v4(),
            text: "old".into(),
            date: now - ChronoDuration::days(MAXIMUM_AGE_DAYS + 1),
            outcome: Outcome::Copied,
            app_name: None,
        };
        let fresh = Entry {
            id: Uuid::new_v4(),
            text: "fresh".into(),
            date: now - ChronoDuration::hours(2),
            outcome: Outcome::Inserted,
            app_name: None,
        };
        let path = dictation_history::path(dir.path());
        dictation_history::save(&path, &key, &[old, fresh]).unwrap();

        let (entered_tx, entered_rx) = channel();
        let (release_tx, release_rx) = channel();
        let prune_shared = shared.clone();
        let prune_thread = std::thread::spawn(move || {
            let updated = prune_shared
                .recent_dictations
                .prune_with(now, || {
                    entered_tx.send(()).unwrap();
                    let _ = release_rx.recv();
                    Ok(key)
                })
                .unwrap();
            if let Some(entries) = updated {
                prune_shared.emit(EngineEvent::RecentDictations(entries));
            }
        });
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();

        let (save_done_tx, save_done_rx) = channel();
        let save_shared = shared.clone();
        let save_thread = std::thread::spawn(move || {
            save_shared.recent_dictations.keep_with(
                &save_shared,
                "concurrent dictation",
                Outcome::Inserted,
                now,
                || Ok(key),
            );
            let _ = save_done_tx.send(());
        });
        assert!(
            save_done_rx
                .recv_timeout(Duration::from_millis(80))
                .is_err()
        );

        release_tx.send(()).unwrap();
        prune_thread.join().unwrap();
        save_thread.join().unwrap();

        let on_disk = dictation_history::load(&path, &key, now);
        let disk_texts: Vec<&str> = on_disk.entries().iter().map(|e| e.text.as_str()).collect();
        assert_eq!(disk_texts, vec!["concurrent dictation", "fresh"]);

        let in_memory = shared.recent_dictations.entries();
        let memory_texts: Vec<&str> = in_memory.iter().map(|e| e.text.as_str()).collect();
        assert_eq!(memory_texts, vec!["concurrent dictation", "fresh"]);

        let last_emitted = events.lock().last().cloned().unwrap();
        let emitted_texts: Vec<&str> = last_emitted.iter().map(|e| e.text.as_str()).collect();
        assert_eq!(emitted_texts, vec!["concurrent dictation", "fresh"]);
    }

    #[test]
    fn prune_cotyping_learning_drops_expired_and_preserves_on_locked_keyring() {
        let dir = tempfile::tempdir().unwrap();
        let key = [5u8; 32];
        let now = Utc::now();
        let example = |age_days: i64, text: &str| Example {
            id: Uuid::new_v4(),
            created_at: now - ChronoDuration::days(age_days),
            app_name: "Firefox".into(),
            bundle_id: Some("firefox".into()),
            surface_class: "browser".into(),
            context_hint: None,
            prefix_tail: "hello world ".into(),
            accepted_text: text.into(),
            scope_key: Some("scope-1".into()),
        };
        let snapshot = Snapshot {
            examples: vec![
                example(RETENTION_DAYS + 2, "expired text"),
                example(2, "fresh text"),
            ],
            personalization: Default::default(),
        };
        let path = dir.path().join(FILE_NAME);
        let sealed =
            lokalbot_core::screen::seal_image(&key, &serde_json::to_vec(&snapshot).unwrap())
                .unwrap();
        lokalbot_core::library::write_atomic(&path, &sealed).unwrap();

        assert!(
            crate::autocomplete::prune_learning_file(dir.path(), now, || Err(anyhow::anyhow!(
                "keyring locked"
            )))
            .is_err()
        );
        assert!(path.exists());

        assert!(crate::autocomplete::prune_learning_file(dir.path(), now, || Ok(key)).unwrap());
        let plain =
            lokalbot_core::screen::open_image(&key, &std::fs::read(&path).unwrap()).unwrap();
        let remaining: Snapshot = serde_json::from_slice(&plain).unwrap();
        assert_eq!(remaining.examples.len(), 1);
        assert_eq!(remaining.examples[0].accepted_text, "fresh text");

        let later = now + ChronoDuration::days(RETENTION_DAYS + 5);
        assert!(crate::autocomplete::prune_learning_file(dir.path(), later, || Ok(key)).unwrap());
        assert!(!path.exists());
    }

    #[test]
    fn expire_speaker_evidence_removes_old_meeting_evidence_folder() {
        use lokalbot_core::model::{
            AttributionMethod, AttributionSource, Segment, SpeakerAttribution, SpeakerIdentity,
            Transcript,
        };
        use lokalbot_core::voice::{
            AudioTurn, MicrophoneEvidence, ProcessRequest, TurnAnchor, VOICE_DIMENSION,
            VOICE_MODEL, VoiceMemory, VoiceSample,
        };

        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(LibraryPaths::new(dir.path())).unwrap();
        let now = Utc::now();
        let old = now - ChronoDuration::days(40);
        let fresh = now - ChronoDuration::days(2);
        let mut old_meeting = library.create_meeting("Old sync", "Zoom", old).unwrap();
        old_meeting.ended_at = Some(old + ChronoDuration::minutes(30));
        library.save_meeting(&old_meeting).unwrap();
        let mut fresh_meeting = library
            .create_meeting("Recent sync", "Zoom", fresh)
            .unwrap();
        fresh_meeting.ended_at = Some(fresh + ChronoDuration::minutes(30));
        library.save_meeting(&fresh_meeting).unwrap();

        let memory = VoiceMemory::new(library.clone(), Box::new(|| Ok([7u8; 32])), |_| false);
        let seed_meeting = |meeting: &lokalbot_core::Meeting| {
            let transcript = Transcript {
                segments: (0..4)
                    .map(|i| {
                        let start = i as f64 * 7.0;
                        Segment {
                            start,
                            end: start + 6.0,
                            speaker: "them 1".into(),
                            text: "words said here".into(),
                            confidence: None,
                            timing_precision: None,
                            attribution: Some(SpeakerAttribution {
                                source: AttributionSource::System,
                                identity: SpeakerIdentity::Other,
                                method: AttributionMethod::Diarization,
                            }),
                        }
                    })
                    .collect(),
                engine: "test".into(),
                ..Default::default()
            };
            let turns: Vec<AudioTurn> = transcript
                .segments
                .iter()
                .map(|s| AudioTurn {
                    speaker: s.speaker.clone(),
                    range: TurnAnchor {
                        start: s.start,
                        end: s.end,
                    },
                    source: Some(AttributionSource::System),
                })
                .collect();
            let samples: Vec<VoiceSample> = (0..4)
                .map(|i| {
                    let mut vector = vec![0f32; VOICE_DIMENSION];
                    vector[3] = 1.0;
                    vector[(4 + i) % VOICE_DIMENSION] = 0.05;
                    VoiceSample {
                        speaker: "them 1".into(),
                        range: TurnAnchor {
                            start: i as f64 * 7.0,
                            end: i as f64 * 7.0 + 6.0,
                        },
                        vector,
                        source: Some(AttributionSource::System),
                        model: VOICE_MODEL.into(),
                    }
                })
                .collect();
            memory
                .process(ProcessRequest {
                    transcript: &transcript,
                    meeting,
                    turns: &turns,
                    evidence: MicrophoneEvidence {
                        samples,
                        counts: Default::default(),
                    },
                    mic: None,
                    system: None,
                    previous: None,
                    name_automatically: false,
                })
                .unwrap();
        };

        seed_meeting(&old_meeting);
        seed_meeting(&fresh_meeting);
        let retired = library
            .meeting_dir(&old_meeting)
            .join(lokalbot_core::voice::EVIDENCE_FOLDER)
            .join("retired.bin");
        std::fs::write(&retired, b"stale").unwrap();
        assert!(!memory.state(&old_meeting).unwrap().voice_samples.is_empty());
        assert!(
            !memory
                .state(&fresh_meeting)
                .unwrap()
                .voice_samples
                .is_empty()
        );

        let shared = Shared::for_tests(library, Settings::default(), |_| {});
        expire_speaker_evidence_with(&shared, &memory, 14, now);

        let expired_state = memory.state(&old_meeting).unwrap();
        assert!(expired_state.voice_samples.is_empty());
        assert_eq!(expired_state.evidence_revision, 1);
        assert!(!retired.exists());
        assert!(
            !memory
                .state(&fresh_meeting)
                .unwrap()
                .voice_samples
                .is_empty()
        );
    }
}
