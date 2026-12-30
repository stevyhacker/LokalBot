use std::fs;
use std::path::PathBuf;

use anyhow::{Result, anyhow};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::ids::uuid_upper_serde;
use crate::library::{Library, write_atomic};
use crate::sealed;
use crate::text::{redact, sanitize};
use crate::time::{iso_seconds, local_day, local_day_bounds};

pub const FILE_NAME: &str = "dictation-for-learning.json.enc";
const MAXIMUM_AGE_DAYS: i64 = 2;
const MAXIMUM_ENTRIES: usize = 200;
const MAXIMUM_ENTRY_CHARACTERS: usize = 1_000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    #[serde(with = "uuid_upper_serde")]
    pub id: Uuid,
    pub text: String,
    pub app_name: String,
    #[serde(with = "iso_seconds")]
    pub dictated_at: DateTime<Utc>,
}

#[derive(Serialize, Deserialize)]
struct Contents {
    #[serde(default = "one")]
    version: u32,
    #[serde(default)]
    entries: Vec<Entry>,
}

fn one() -> u32 {
    1
}

pub struct DictationLog<'a> {
    library: &'a Library,
    now: DateTime<Utc>,
}

impl Library {
    pub fn dictation_log(&self) -> DictationLog<'_> {
        DictationLog {
            library: self,
            now: Utc::now(),
        }
    }
}

impl DictationLog<'_> {
    #[cfg(test)]
    pub(crate) fn at(mut self, now: DateTime<Utc>) -> Self {
        self.now = now;
        self
    }

    fn path(&self) -> PathBuf {
        self.library.paths().root().join("memory").join(FILE_NAME)
    }

    pub fn append(&self, text: &str, app_name: &str) -> Result<()> {
        let clean = sanitize(&redact(text), Some(MAXIMUM_ENTRY_CHARACTERS));
        if clean.is_empty() {
            return Ok(());
        }
        let _guard = self.library.dictation_log_lock().lock();
        let (mut entries, _, key) = self.load_current_locked()?;
        entries.push(Entry {
            id: Uuid::new_v4(),
            text: clean,
            app_name: app_name.to_string(),
            dictated_at: self.now,
        });
        let start = entries.len().saturating_sub(MAXIMUM_ENTRIES);
        self.save_locked(&entries[start..], key)
    }

    pub fn entries_on(&self, day: NaiveDate) -> Vec<Entry> {
        let _guard = self.library.dictation_log_lock().lock();
        self.load_current_locked()
            .map(|(entries, _, _)| entries)
            .unwrap_or_default()
            .into_iter()
            .filter(|entry| local_day(entry.dictated_at) == day)
            .collect()
    }

    pub fn remove_through(&self, day: NaiveDate) -> Result<()> {
        let _guard = self.library.dictation_log_lock().lock();
        if !self.path().exists() {
            return Ok(());
        }
        let (_, end) = local_day_bounds(day);
        let (current, _, key) = self.load_current_locked()?;
        let kept: Vec<Entry> = current
            .into_iter()
            .filter(|entry| entry.dictated_at >= end)
            .collect();
        self.save_locked(&kept, key)
    }

    pub fn prune(&self) -> Result<()> {
        let _guard = self.library.dictation_log_lock().lock();
        if !self.path().exists() {
            return Ok(());
        }
        let (current, changed, key) = self.load_current_locked()?;
        if !changed && !current.is_empty() {
            return Ok(());
        }
        self.save_locked(&current, key)
    }

    pub fn delete_all(&self) -> Result<()> {
        let _guard = self.library.dictation_log_lock().lock();
        self.delete_all_locked()
    }

    fn delete_all_locked(&self) -> Result<()> {
        match fs::remove_file(self.path()) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err.into()),
            _ => Ok(()),
        }
    }

    fn load_current_locked(&self) -> Result<(Vec<Entry>, bool, Option<sealed::SealingKey>)> {
        let bytes = match fs::read(self.path()) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok((Vec::new(), false, None));
            }
            Err(err) => return Err(err.into()),
        };
        let key = self.library.chat_key(false)?;
        let clear = sealed::open(&key, &bytes)
            .ok_or_else(|| anyhow!("could not decrypt dictation learning log"))?;
        let contents: Contents = serde_json::from_slice(&clear)?;
        let oldest = self.now - Duration::days(MAXIMUM_AGE_DAYS);
        let before = contents.entries.len();
        let mut entries: Vec<Entry> = contents
            .entries
            .into_iter()
            .filter(|entry| entry.dictated_at >= oldest)
            .collect();
        entries.sort_by_key(|entry| entry.dictated_at);
        let changed = entries.len() != before;
        Ok((entries, changed, Some(key)))
    }

    fn save_locked(&self, entries: &[Entry], key: Option<sealed::SealingKey>) -> Result<()> {
        if entries.is_empty() {
            return self.delete_all_locked();
        }
        let key = match key {
            Some(key) => key,
            None => self.library.chat_key(true)?,
        };
        let bytes = serde_json::to_vec(&Contents {
            version: 1,
            entries: entries.to_vec(),
        })?;
        write_atomic(&self.path(), &sealed::seal(&key, &bytes)?)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use chrono::TimeZone as _;

    use super::*;
    use crate::LibraryPaths;

    fn test_library(key: sealed::SealingKey) -> (tempfile::TempDir, Library) {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(LibraryPaths::new(dir.path())).unwrap();
        library.set_chat_key_source(Arc::new(move |_| Ok(key)));
        (dir, library)
    }

    #[test]
    fn prune_preserves_log_when_keyring_is_locked() {
        let key = [7u8; sealed::KEY_BYTES];
        let (dir, library) = test_library(key);
        let at = Utc.with_ymd_and_hms(2026, 10, 19, 12, 0, 0).unwrap();
        let day = local_day(at);
        library
            .dictation_log()
            .at(at)
            .append("I live in Podgorica", "Editor")
            .unwrap();
        let path = dir.path().join("memory").join(FILE_NAME);
        let sealed_before = fs::read(&path).unwrap();

        library.set_chat_key_source(Arc::new(|_| Err(anyhow!("keyring locked"))));
        assert!(library.dictation_log().at(at).prune().is_err());
        assert!(path.exists());
        assert_eq!(fs::read(&path).unwrap(), sealed_before);
        assert!(library.dictation_log().at(at).remove_through(day).is_err());
        assert_eq!(fs::read(&path).unwrap(), sealed_before);
        assert!(
            library
                .dictation_log()
                .at(at)
                .append("Another line", "Editor")
                .is_err()
        );
        assert_eq!(fs::read(&path).unwrap(), sealed_before);

        library.set_chat_key_source(Arc::new(move |_| Ok(key)));
        let restored = library.dictation_log().at(at).entries_on(day);
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].text, "I live in Podgorica");
    }

    #[test]
    fn prune_preserves_log_when_decryption_fails() {
        let key = [7u8; sealed::KEY_BYTES];
        let wrong_key = [9u8; sealed::KEY_BYTES];
        let (dir, library) = test_library(key);
        let at = Utc.with_ymd_and_hms(2026, 10, 19, 12, 0, 0).unwrap();
        let day = local_day(at);
        library
            .dictation_log()
            .at(at)
            .append("Keep this entry", "Editor")
            .unwrap();
        let path = dir.path().join("memory").join(FILE_NAME);
        let sealed_before = fs::read(&path).unwrap();

        library.set_chat_key_source(Arc::new(move |_| Ok(wrong_key)));
        assert!(library.dictation_log().at(at).prune().is_err());
        assert_eq!(fs::read(&path).unwrap(), sealed_before);

        library.set_chat_key_source(Arc::new(move |_| Ok(key)));
        let restored = library.dictation_log().at(at).entries_on(day);
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].text, "Keep this entry");
    }

    #[test]
    fn append_racing_with_prune_never_loses_concurrent_append() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::mpsc::channel;

        let key = [7u8; sealed::KEY_BYTES];
        let (_dir, library) = test_library(key);
        let now = Utc.with_ymd_and_hms(2026, 10, 19, 12, 0, 0).unwrap();
        let old = now - Duration::days(MAXIMUM_AGE_DAYS) - Duration::minutes(5);
        let fresh = now - Duration::minutes(10);
        library
            .dictation_log()
            .at(old)
            .append("Expired line", "Editor")
            .unwrap();
        library
            .dictation_log()
            .at(fresh)
            .append("Fresh line", "Editor")
            .unwrap();
        assert_eq!(
            library
                .dictation_log()
                .at(fresh)
                .load_current_locked()
                .unwrap()
                .0
                .len(),
            2
        );

        let (entered_tx, entered_rx) = channel();
        let (release_tx, release_rx) = channel();
        let entered_tx = parking_lot::Mutex::new(Some(entered_tx));
        let release_rx = parking_lot::Mutex::new(release_rx);
        let armed = Arc::new(AtomicBool::new(true));
        let armed_for_key = armed.clone();
        library.set_chat_key_source(Arc::new(move |_| {
            if armed_for_key.swap(false, Ordering::SeqCst) {
                if let Some(tx) = entered_tx.lock().take() {
                    let _ = tx.send(());
                }
                let _ = release_rx.lock().recv();
            }
            Ok(key)
        }));

        let prune_library = library.clone();
        let prune_thread =
            std::thread::spawn(move || prune_library.dictation_log().at(now).prune());
        entered_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();

        let (append_done_tx, append_done_rx) = channel();
        let append_library = library.clone();
        let append_thread = std::thread::spawn(move || {
            let result = append_library
                .dictation_log()
                .at(now)
                .append("Concurrent line", "Editor");
            let _ = append_done_tx.send(());
            result
        });
        assert!(
            append_done_rx
                .recv_timeout(std::time::Duration::from_millis(80))
                .is_err()
        );

        release_tx.send(()).unwrap();
        prune_thread.join().unwrap().unwrap();
        append_thread.join().unwrap().unwrap();

        let kept: Vec<String> = library
            .dictation_log()
            .at(now)
            .load_current_locked()
            .unwrap()
            .0
            .into_iter()
            .map(|entry| entry.text)
            .collect();
        assert_eq!(kept, vec!["Fresh line", "Concurrent line"]);
    }

    #[test]
    fn delete_racing_with_prune_never_resurrects_deleted_entries() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::mpsc::channel;

        let key = [7u8; sealed::KEY_BYTES];
        let (dir, library) = test_library(key);
        let now = Utc.with_ymd_and_hms(2026, 10, 19, 12, 0, 0).unwrap();
        let old = now - Duration::days(MAXIMUM_AGE_DAYS) - Duration::minutes(5);
        let fresh = now - Duration::minutes(10);
        library
            .dictation_log()
            .at(old)
            .append("Expired line", "Editor")
            .unwrap();
        library
            .dictation_log()
            .at(fresh)
            .append("Fresh line", "Editor")
            .unwrap();

        let (entered_tx, entered_rx) = channel();
        let (release_tx, release_rx) = channel();
        let entered_tx = parking_lot::Mutex::new(Some(entered_tx));
        let release_rx = parking_lot::Mutex::new(release_rx);
        let armed = Arc::new(AtomicBool::new(true));
        let armed_for_key = armed.clone();
        library.set_chat_key_source(Arc::new(move |_| {
            if armed_for_key.swap(false, Ordering::SeqCst) {
                if let Some(tx) = entered_tx.lock().take() {
                    let _ = tx.send(());
                }
                let _ = release_rx.lock().recv();
            }
            Ok(key)
        }));

        let prune_library = library.clone();
        let prune_thread =
            std::thread::spawn(move || prune_library.dictation_log().at(now).prune());
        entered_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();

        let (delete_done_tx, delete_done_rx) = channel();
        let delete_library = library.clone();
        let delete_thread = std::thread::spawn(move || {
            let result = delete_library.dictation_log().at(now).delete_all();
            let _ = delete_done_tx.send(());
            result
        });
        assert!(
            delete_done_rx
                .recv_timeout(std::time::Duration::from_millis(80))
                .is_err()
        );

        release_tx.send(()).unwrap();
        prune_thread.join().unwrap().unwrap();
        delete_thread.join().unwrap().unwrap();

        let path = dir.path().join("memory").join(FILE_NAME);
        assert!(!path.exists());
        assert!(
            library
                .dictation_log()
                .at(now)
                .load_current_locked()
                .unwrap()
                .0
                .is_empty()
        );
    }
}
