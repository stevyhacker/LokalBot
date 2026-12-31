use super::{
    CancelToken, Mutex, Path, Result, SyncError, acquire, append_word, check, pack, resample,
};
use phone_tinyasr::{Event, Options, Session, Word};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread::{self, JoinHandle};
use std::time::Instant;

#[derive(Default)]
struct Draft {
    fixed: String,
    paragraph: usize,
    display: String,
}

impl Draft {
    fn update(&mut self, events: Vec<Event>) {
        for event in events {
            match event {
                Event::Commit(words) => self.commit(words),
                Event::Replace(words) => {
                    *self = Self::default();
                    self.commit(words);
                }
                Event::Partial { open, tail } => {
                    self.display.clone_from(&self.fixed);
                    let mut paragraph = self.paragraph;
                    for word in open.into_iter().chain(tail) {
                        append_word(&mut self.display, &mut paragraph, &word.text, word.join);
                    }
                }
                Event::Eou { .. } => {}
            }
        }
    }

    fn commit(&mut self, words: Vec<Word>) {
        for word in words {
            append_word(&mut self.fixed, &mut self.paragraph, &word.text, word.join);
        }
        self.display.clone_from(&self.fixed);
    }
}

enum Audio {
    Pcm16(Vec<u8>),
    Float32(Vec<u8>, u32),
}

impl Audio {
    fn samples(self) -> Result<Vec<f32>> {
        match self {
            Self::Pcm16(data) if data.len().is_multiple_of(2) => Ok(data
                .as_chunks::<2>()
                .0
                .iter()
                .map(|s| i16::from_le_bytes(*s) as f32 / 32768.)
                .collect()),
            Self::Float32(data, rate)
                if data.len().is_multiple_of(4) && (8000..=192000).contains(&rate) =>
            {
                let pcm: Vec<_> = data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|s| f32::from_le_bytes(*s))
                    .collect();
                if pcm.iter().any(|x| !x.is_finite()) {
                    return Err(SyncError::invalid("Invalid microphone samples"));
                }
                Ok(resample(&pcm, rate, 16000))
            }
            _ => Err(SyncError::invalid("Invalid microphone format")),
        }
    }
}

struct Worker {
    input: SyncSender<Audio>,
    result: JoinHandle<Result<String>>,
}

#[derive(uniffi::Object)]
pub struct PhoneDictation {
    worker: Mutex<Option<Worker>>,
    preview: Arc<Mutex<String>>,
    token: Arc<CancelToken>,
}

#[uniffi::export]
impl PhoneDictation {
    #[uniffi::constructor]
    pub fn new(directory: String, language: String, vocabulary: String) -> Result<Arc<Self>> {
        let (input, audio) = sync_channel(24);
        let (ready, started) = sync_channel(0);
        let preview = Arc::new(Mutex::new(String::new()));
        let token = CancelToken::new();
        let display = preview.clone();
        let cancel = token.clone();
        let result = thread::Builder::new()
            .name("phone-dictation".into())
            .spawn(move || {
                let _guard = acquire()?;
                let dir = Path::new(&directory);
                let mut model = pack::select(dir, &language)?.load(dir)?;
                model.set_threads(2);
                let start = Instant::now();
                let options = Options {
                    clock: Some(Box::new(move || start.elapsed().as_secs_f64())),
                    low_cpu: true,
                    ..Options::default()
                };
                let mut session = Session::new(&model, pack::decoder(&language), options)
                    .map_err(SyncError::invalid)?;
                let phrases: Vec<_> = vocabulary
                    .split([',', '\n'])
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && s.len() <= 128)
                    .take(64)
                    .collect();
                if !phrases.is_empty() {
                    session.set_context_phrases(&phrases, 0.);
                }
                ready.send(()).map_err(|_| SyncError::cancelled())?;
                listen(session, audio, &display, &cancel)
            })?;
        if started.recv().is_err() {
            return Err(join(result).err().unwrap_or_else(SyncError::cancelled));
        }
        Ok(Arc::new(Self {
            worker: Mutex::new(Some(Worker { input, result })),
            preview,
            token,
        }))
    }

    pub fn push_pcm16(&self, data: Vec<u8>) -> bool {
        self.send(Audio::Pcm16(data))
    }

    pub fn push_float32(&self, data: Vec<u8>, rate: u32) -> bool {
        self.send(Audio::Float32(data, rate))
    }

    pub fn preview(&self) -> String {
        self.preview.lock().clone()
    }

    pub fn finish(&self) -> Result<String> {
        let worker = self.worker.lock().take().ok_or_else(SyncError::cancelled)?;
        drop(worker.input);
        join(worker.result)
    }

    pub fn cancel(&self) {
        self.token.cancel();
        self.worker.lock().take();
    }
}

impl PhoneDictation {
    fn send(&self, frame: Audio) -> bool {
        let mut slot = self.worker.lock();
        let Some(worker) = slot.as_ref() else {
            return false;
        };
        if worker.input.try_send(frame).is_ok() {
            return true;
        }
        self.token.cancel();
        slot.take();
        false
    }
}

impl Drop for PhoneDictation {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn join(job: JoinHandle<Result<String>>) -> Result<String> {
    job.join()
        .map_err(|_| SyncError::Interrupted("Dictation stopped".into()))?
}

fn listen(
    mut session: Session<'_>,
    audio: Receiver<Audio>,
    preview: &Mutex<String>,
    cancel: &CancelToken,
) -> Result<String> {
    let mut draft = Draft::default();
    for frame in audio {
        check(Some(cancel))?;
        let events = session.push(&frame.samples()?);
        if !events.is_empty() {
            draft.update(events);
            preview.lock().clone_from(&draft.display);
        }
    }
    check(Some(cancel))?;
    draft.update(session.finish());
    check(Some(cancel))?;
    Ok(draft.fixed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, join: bool) -> Word {
        Word {
            text: text.into(),
            join,
            start: 0.,
            end: 1.,
        }
    }

    #[test]
    fn partial_words_are_revised_and_never_committed_twice() {
        let mut draft = Draft::default();
        draft.update(vec![Event::Partial {
            open: vec![word("Send", false)],
            tail: vec![word("four", false)],
        }]);
        assert_eq!(draft.display, "Send four");
        draft.update(vec![Event::Partial {
            open: vec![word("Send", false)],
            tail: vec![word("more", false)],
        }]);
        assert_eq!(draft.display, "Send more");
        draft.update(vec![Event::Commit(vec![
            word("Send", false),
            word("more", false),
            word(".", true),
        ])]);
        assert_eq!(draft.fixed, "Send more.");
        draft.update(vec![Event::Partial {
            open: vec![],
            tail: vec![word("Now", false)],
        }]);
        assert_eq!(draft.display, "Send more. Now");
        draft.update(vec![Event::Replace(vec![word("Done.", false)])]);
        assert_eq!(draft.display, "Done.");
    }

    #[test]
    fn microphone_formats_are_mono_and_bounded_to_valid_rates() {
        assert_eq!(
            Audio::Pcm16(vec![0, 128, 0, 64]).samples().unwrap(),
            [-1., 0.5]
        );
        assert_eq!(
            Audio::Float32(vec![0; 4 * 4800], 48000)
                .samples()
                .unwrap()
                .len(),
            1600
        );
        assert!(Audio::Float32(vec![0; 4], 0).samples().is_err());
        assert!(
            Audio::Float32(f32::NAN.to_le_bytes().to_vec(), 16000)
                .samples()
                .is_err()
        );
        assert!(Audio::Pcm16(vec![1]).samples().is_err());
    }
}
