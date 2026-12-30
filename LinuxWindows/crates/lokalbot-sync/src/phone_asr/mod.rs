mod catalog;
mod detect;
mod pack;

use std::fs::{self, File};
use std::path::Path;
use std::sync::Arc;

use parking_lot::{Mutex, MutexGuard};
use phone_tinyasr::{Models, Transcription, lid::resample};
use symphonia::core::formats::TrackType;
use symphonia::core::formats::probe::Hint;
use symphonia::core::io::MediaSourceStream;
use symphonia::default::{get_codecs, get_probe};

use crate::cancel::{CancelToken, check};
use crate::error::{Result, SyncError};
pub use pack::{
    PhonePackSource, PhonePackStatus, PhoneSpeechLanguage, PhoneSpeechSetup,
    default_phone_language, install_phone_pack, phone_speech_setup, remove_phone_pack,
};

fn acquire() -> Result<MutexGuard<'static, ()>> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.try_lock()
        .ok_or_else(|| SyncError::Interrupted("Speech model in use".into()))
}

fn open_recording(path: &Path) -> Result<File> {
    if path.extension().is_none_or(|ext| ext != "aac") {
        return Err(SyncError::invalid("Expected AAC"));
    }
    Ok(File::open(path)?)
}

fn decode(
    file: File,
    cancel: &CancelToken,
    mut push: impl FnMut(&[f32]) -> std::ops::ControlFlow<()>,
) -> Result<()> {
    let invalid = || SyncError::invalid("Invalid AAC recording");
    let source = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    hint.with_extension("aac");
    let mut reader = get_probe()
        .probe(&hint, source, Default::default(), Default::default())
        .map_err(|_| invalid())?;
    let track = reader.default_track(TrackType::Audio).ok_or_else(invalid)?;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or_else(invalid)?;
    let mut decoder = get_codecs()
        .make_audio_decoder(params, &Default::default())
        .map_err(|_| invalid())?;
    let mut pcm = Vec::<f32>::new();
    let mut rate = None;
    while let Some(packet) = reader.next_packet().map_err(|_| invalid())? {
        check(Some(cancel))?;
        let frame = decoder.decode(&packet).map_err(|_| invalid())?;
        let hz = frame.spec().rate();
        if frame.spec().channels().count() != 1
            || !matches!(hz, 16000 | 44100 | 48000)
            || rate.replace(hz).is_some_and(|old| old != hz)
        {
            return Err(invalid());
        }
        let offset = pcm.len();
        pcm.resize(offset + frame.samples_interleaved(), 0.0);
        frame.copy_to_slice_interleaved(&mut pcm[offset..]);
        let second = hz as usize;
        if pcm.len() >= second {
            if push(&resample(&pcm[..second], hz, 16000)).is_break() {
                return check(Some(cancel));
            }
            pcm.drain(..second);
        }
    }
    let hz = rate.ok_or_else(invalid)?;
    if !pcm.is_empty() {
        let _ = push(&resample(&pcm, hz, 16000));
    }
    check(Some(cancel))
}

fn append_word(text: &mut String, paragraph: &mut usize, word: &str, join: bool) {
    if !text.is_empty() && !word.starts_with('\n') && !text.ends_with('\n') {
        if text.len() - *paragraph >= 240
            && text.ends_with([
                '.', '?', '!', '。', '？', '！', '؟', '۔', '।', '።', '။', '។', '։',
            ])
        {
            text.push('\n');
            *paragraph = text.len();
        } else if !join {
            text.push(' ');
        }
    }
    text.push_str(word);
}

fn save(audio: &Path, text: &str, cancel: &CancelToken) -> Result<()> {
    let pending = audio.with_extension("txt.partial");
    let output = audio.with_extension("txt");
    let result = (|| {
        fs::write(&pending, text)?;
        check(Some(cancel))?;
        fs::metadata(audio)?;
        fs::rename(&pending, &output)?;
        if let Err(error) = fs::metadata(audio) {
            let _ = fs::remove_file(output);
            return Err(error.into());
        }
        Ok(())
    })();
    let _ = fs::remove_file(pending);
    result
}

#[uniffi::export]
pub fn phone_transcript(recording: String) -> Option<String> {
    let audio = Path::new(&recording);
    if !audio.is_file() {
        return None;
    }
    fs::read_to_string(audio.with_extension("txt")).ok()
}

#[uniffi::export]
pub fn transcribe_on_device(
    directory: String,
    recording: String,
    language: String,
    cancel: Arc<CancelToken>,
) -> Result<String> {
    let _guard = acquire()?;
    check(Some(&cancel))?;
    let dir = Path::new(&directory);
    let pack = pack::select(dir, &language)?;
    let audio = Path::new(&recording);
    let file = open_recording(audio)?;
    let mut model = pack.load(dir)?;
    model.set_threads(2);
    let mut job = Transcription::new(&model, pack::decoder(&language), 1)
        .map_err(|_| SyncError::invalid("Could not start transcription"))?;
    let mut text = String::new();
    let mut paragraph = 0;
    let mut drain = |job: &mut Transcription<'_>| {
        for word in job.by_ref().flatten() {
            append_word(&mut text, &mut paragraph, &word.text, word.join);
        }
    };
    decode(file, &cancel, |samples| {
        job.push(samples);
        drain(&mut job);
        std::ops::ControlFlow::Continue(())
    })?;
    job.finish();
    drain(&mut job);
    let text = text.trim().to_owned();
    if !text.is_empty() {
        save(audio, &text, &cancel)?;
    }
    Ok(text)
}

#[cfg(test)]
mod tests;
