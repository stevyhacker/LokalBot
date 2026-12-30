use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};

use lokalbot_core::files::FileHit;
use parking_lot::Mutex;

use super::media;
use crate::Shared;
use crate::models::Models;

const WINDOW_SECONDS: f64 = 30.0;
const CACHE_LIMIT: usize = 64;

#[derive(Default)]
struct Cache {
    words: HashMap<String, String>,
    order: VecDeque<String>,
}

impl Cache {
    fn remember(&mut self, key: String, text: String) {
        if self.words.insert(key.clone(), text).is_none() {
            self.order.push_back(key);
        }
        if self.order.len() > CACHE_LIMIT
            && let Some(old) = self.order.pop_front()
        {
            self.words.remove(&old);
        }
    }
}

pub struct MomentTranscriber {
    shared: Weak<Shared>,
    cache: Mutex<Cache>,
}

fn allows_transcription_model(model: &str) -> bool {
    !lokalbot_speech::models::is_remote(model)
}

impl MomentTranscriber {
    pub(crate) fn new(shared: &Arc<Shared>) -> Self {
        Self {
            shared: Arc::downgrade(shared),
            cache: Mutex::new(Cache::default()),
        }
    }

    pub fn clear_cache(&self) {
        let mut cache = self.cache.lock();
        cache.words.clear();
        cache.order.clear();
    }

    #[cfg(test)]
    pub(crate) fn insert_for_test(&self, key: String, text: String) {
        self.cache.lock().remember(key, text);
    }

    #[cfg(test)]
    pub(crate) fn cache_len_for_test(&self) -> usize {
        self.cache.lock().words.len()
    }

    pub fn passage(&self, hit: &FileHit) -> Option<String> {
        let start = hit.seconds.filter(|_| hit.is_moment())?;
        let shared = self.shared.upgrade()?;
        let settings = shared.settings();
        if !allows_transcription_model(&settings.transcription_model) {
            return None;
        }
        if shared.recording_active.load(Ordering::Relaxed) {
            return None;
        }
        let models = Models::new(shared.clone());
        let needs = models.dictation_requirements();
        if !models.missing(&needs).is_empty() {
            return None;
        }
        let modified = std::fs::metadata(&hit.path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0.0, |d| d.as_secs_f64());
        let key = format!("{}|{modified}|{}", hit.path, start as i64);
        if let Some(cached) = self.cache.lock().words.get(&key) {
            return (!cached.is_empty()).then(|| cached.clone());
        }
        let samples = media::sound_clip(Path::new(&hit.path), start, WINDOW_SECONDS)?;
        let language = (settings.transcription_language != "auto")
            .then(|| settings.transcription_language.clone());
        let result = shared
            .speech
            .with(&shared, &settings.transcription_model, |transcriber| {
                let segments =
                    transcriber.transcribe_samples(&samples, language.as_deref(), None)?;
                Ok(segments
                    .into_iter()
                    .map(|segment| segment.text)
                    .collect::<Vec<_>>()
                    .join(" "))
            });
        match result {
            Ok(text) => {
                let text = text.trim().to_string();
                self.cache.lock().remember(key, text.clone());
                (!text.is_empty()).then_some(text)
            }
            Err(err) => {
                log::warn!("file search: could not transcribe a moment: {err:#}");
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cache_forgets_the_oldest() {
        let mut cache = Cache::default();
        for i in 0..(CACHE_LIMIT + 1) {
            cache.remember(format!("k{i}"), "x".into());
        }
        assert_eq!(cache.words.len(), CACHE_LIMIT);
        assert!(!cache.words.contains_key("k0"));
        assert!(cache.words.contains_key("k1"));
    }

    #[test]
    fn remote_transcription_is_refused_for_files_moments() {
        assert!(!allows_transcription_model(
            lokalbot_core::remote_transcription::MODEL_ID
        ));
        assert!(allows_transcription_model(
            lokalbot_speech::models::DEFAULT_TRANSCRIPTION_MODEL
        ));
    }

    #[test]
    fn shared_and_moment_transcriber_have_no_reference_cycle() {
        let dir = tempfile::tempdir().unwrap();
        let library =
            lokalbot_core::Library::open(lokalbot_core::LibraryPaths::new(dir.path())).unwrap();
        let shared = Shared::for_tests(library, Default::default(), |_| {});
        let weak = Arc::downgrade(&shared);
        let moments = Arc::new(MomentTranscriber::new(&shared));
        moments.insert_for_test("k".into(), "v".into());
        *shared.moments.lock() = Some(moments);
        drop(shared);
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn clear_cache_removes_all_remembered_passages() {
        let dir = tempfile::tempdir().unwrap();
        let library =
            lokalbot_core::Library::open(lokalbot_core::LibraryPaths::new(dir.path())).unwrap();
        let shared = Shared::for_tests(library, Default::default(), |_| {});
        let moments = MomentTranscriber::new(&shared);
        moments.insert_for_test("k0".into(), "v0".into());
        moments.insert_for_test("k1".into(), "v1".into());
        assert_eq!(moments.cache_len_for_test(), 2);
        moments.clear_cache();
        assert_eq!(moments.cache_len_for_test(), 0);
    }
}
