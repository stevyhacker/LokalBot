mod catalog;
mod detect;
mod dictation;
mod mixed;
mod pack;

use std::fs::{self, File};
use std::path::Path;
use std::sync::Arc;

use parking_lot::{Mutex, MutexGuard};
use phone_tinyasr::{Models, Transcription, lid::resample};
use symphonia::core::errors::Error as MediaError;
use symphonia::core::formats::TrackType;
use symphonia::core::formats::probe::Hint;
use symphonia::core::io::MediaSourceStream;
use symphonia::default::{get_codecs, get_probe};

use crate::cancel::{CancelToken, check};
use crate::error::{Result, SyncError};
pub use dictation::PhoneDictation;
pub use mixed::{PhoneLanguageScan, scan_phone_languages};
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

fn decode(file: File, cancel: &CancelToken) -> Result<impl Iterator<Item = Result<Vec<f32>>> + '_> {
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
    let mut next = move || -> Result<Option<Vec<f32>>> {
        check(Some(cancel))?;
        loop {
            let packet = match reader.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => break,
                Err(MediaError::IoError(err))
                    if rate.is_some() && err.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    break;
                }
                Err(_) => return Err(invalid()),
            };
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
                let block = resample(&pcm[..second], hz, 16000);
                pcm.drain(..second);
                return Ok(Some(block));
            }
        }
        let hz = rate.ok_or_else(invalid)?;
        if pcm.is_empty() {
            return Ok(None);
        }
        let tail = resample(&pcm, hz, 16000);
        pcm.clear();
        Ok(Some(tail))
    };
    Ok(std::iter::from_fn(move || next().transpose()))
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

fn check_recording(audio: &Path, original: &fs::Metadata) -> Result<()> {
    let current = fs::metadata(audio)?;
    if current.len() != original.len() || current.modified()? != original.modified()? {
        return Err(SyncError::invalid("Recording changed"));
    }
    Ok(())
}

fn save(audio: &Path, original: &fs::Metadata, text: &str, cancel: &CancelToken) -> Result<()> {
    let pending = audio.with_extension("txt.partial");
    let output = audio.with_extension("txt");
    let result = (|| {
        fs::write(&pending, text)?;
        check(Some(cancel))?;
        check_recording(audio, original)?;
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
    let section = Section {
        start: 0,
        pack: pack::select(dir, &language)?,
        language,
    };
    transcribe(dir, Path::new(&recording), &[section], &cancel)
}

struct Section {
    start: usize,
    language: String,
    pack: &'static pack::Pack,
}

fn transcribe(
    dir: &Path,
    audio: &Path,
    sections: &[Section],
    cancel: &CancelToken,
) -> Result<String> {
    let file = open_recording(audio)?;
    let original = file.metadata()?;
    let mut stream = decode(file, cancel)?;
    let mut block = Vec::new();
    let mut offset = 0;
    let mut text = String::new();
    let mut index = 0;
    for group in sections.chunk_by(|a, b| a.pack.model.name == b.pack.model.name) {
        check(Some(cancel))?;
        let mut model = group[0].pack.load(dir)?;
        model.set_threads(2);
        for section in group {
            check(Some(cancel))?;
            index += 1;
            let end = sections.get(index).map_or(usize::MAX, |next| next.start);
            let mut job = Transcription::new(&model, pack::decoder(&section.language), 1)
                .map_err(|_| SyncError::invalid("Could not start transcription"))?;
            let mut part = String::new();
            let mut paragraph = 0;
            let mut drain = |job: &mut Transcription<'_>| {
                for word in job.by_ref().flatten() {
                    append_word(&mut part, &mut paragraph, &word.text, word.join);
                }
            };
            while offset < end {
                if block.is_empty() {
                    let Some(samples) = stream.next() else {
                        break;
                    };
                    block = samples?;
                }
                let take = block.len().min(end - offset);
                job.push(&block[..take]);
                drain(&mut job);
                block.drain(..take);
                offset += take;
            }
            check(Some(cancel))?;
            job.finish();
            drain(&mut job);
            let part = part.trim();
            if part.is_empty() && sections.len() > 1 {
                return Err(SyncError::invalid("No text for a detected language"));
            }
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(part);
        }
    }
    check(Some(cancel))?;
    if !text.is_empty() {
        save(audio, &original, &text, cancel)?;
    }
    Ok(text)
}

#[cfg(test)]
mod tests;
