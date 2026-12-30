use std::path::{Path, PathBuf};
use std::sync::Arc;

use phone_tinyasr::lid::{Model, SAMPLE_RATE};

use super::catalog::{DETECTOR, LANGUAGES, PACKS, VAD};
use super::{
    CancelToken, PhonePackStatus, Result, Section, SyncError, acquire, check, check_recording,
    decode, detect, open_recording, pack, transcribe,
};

const SECOND: usize = SAMPLE_RATE as usize;
const WINDOW: usize = 30 * SECOND;
const MIN_PHRASE: usize = 4 * SECOND;
const MAX_PHRASE: usize = 9 * SECOND;
const MIN_PAUSE: usize = 150 * SECOND / 1000;
const QUIET_POWER: f32 = 3e-5;

fn quiet_cut(speech: &[f32]) -> usize {
    let step = SECOND / 50;
    let radius = 6 * step;
    let limit = (speech.len() - MIN_PHRASE).min(MAX_PHRASE);
    let midpoint = (MIN_PHRASE + limit) / 2;
    (MIN_PHRASE..=limit)
        .step_by(step)
        .map(|at| {
            let energy = speech[at - radius..at + radius]
                .iter()
                .map(|x| x * x)
                .sum::<f32>();
            (at, energy.max(2.0 * radius as f32 * QUIET_POWER))
        })
        .min_by(|a, b| {
            a.1.total_cmp(&b.1)
                .then_with(|| a.0.abs_diff(midpoint).cmp(&b.0.abs_diff(midpoint)))
        })
        .map_or(midpoint, |(at, _)| at)
}

struct Scanner<'a> {
    model: Model,
    preferred: &'a str,
    cancel: &'a CancelToken,
    changes: Vec<(usize, String)>,
    offset: usize,
}

impl Scanner<'_> {
    fn phrase(&mut self, start: usize, samples: &[f32]) -> Result<()> {
        if let Some(code) = detect::identify(&self.model, samples, self.preferred, self.cancel)?
            && self.changes.last().is_none_or(|(_, old)| *old != code)
        {
            let at = if self.changes.is_empty() {
                0
            } else {
                self.offset + start
            };
            self.changes.push((at, code));
        }
        Ok(())
    }

    fn window(&mut self, audio: &[f32], last: bool) -> Result<usize> {
        check(Some(self.cancel))?;
        let ranges = self
            .model
            .speech_ranges(audio)
            .ok_or_else(|| SyncError::invalid("Missing voice detector"))?;
        let mut ranges = ranges.into_iter().peekable();
        while let Some((mut start, mut end)) = ranges.next() {
            while let Some((_, next)) = ranges.next_if(|&(at, _)| at - end < MIN_PAUSE) {
                end = next;
            }
            let continues = !last && end + SECOND > audio.len();
            let limit = if continues {
                MAX_PHRASE + MIN_PHRASE
            } else {
                MAX_PHRASE
            };
            while end - start > limit {
                let cut = start + quiet_cut(&audio[start..end]);
                self.phrase(start, &audio[start..cut])?;
                start = cut;
            }
            if continues {
                return Ok(start);
            }
            self.phrase(start, &audio[start..end])?;
        }
        Ok(audio.len().saturating_sub(SECOND))
    }
}

fn plan(dir: &Path, changes: Vec<(usize, String)>) -> Result<(Vec<Section>, Vec<String>)> {
    let mut codes = Vec::new();
    for (_, code) in &changes {
        if !codes.contains(code) {
            codes.push(code.clone());
        }
    }
    codes.sort_by_key(|code| {
        PACKS
            .iter()
            .filter(|p| p.codes.contains(&pack::decoder(code)))
            .count()
    });
    let mut needed: Vec<(&'static pack::Pack, String)> = Vec::new();
    for code in codes {
        if !needed
            .iter()
            .any(|(p, _)| p.codes.contains(&pack::decoder(&code)))
        {
            needed.push((pack::select(dir, &code)?, code));
        }
    }
    let mut sections = Vec::with_capacity(changes.len());
    for (start, language) in changes {
        let &(pack, _) = needed
            .iter()
            .find(|(p, _)| p.codes.contains(&pack::decoder(&language)))
            .ok_or_else(|| SyncError::invalid("Unsupported language"))?;
        sections.push(Section {
            start,
            language,
            pack,
        });
    }
    Ok((sections, needed.into_iter().map(|(_, code)| code).collect()))
}

#[derive(uniffi::Object)]
pub struct PhoneLanguageScan {
    directory: PathBuf,
    recording: PathBuf,
    original: std::fs::Metadata,
    sections: Vec<Section>,
    packs: Vec<String>,
}

#[uniffi::export]
pub fn scan_phone_languages(
    directory: String,
    recording: String,
    language: String,
    cancel: Arc<CancelToken>,
) -> Result<Arc<PhoneLanguageScan>> {
    let _guard = acquire()?;
    check(Some(&cancel))?;
    let directory = PathBuf::from(directory);
    let recording = PathBuf::from(recording);
    let file = open_recording(&recording)?;
    let original = file.metadata()?;
    if !VAD.verified(&directory) || !DETECTOR.model.verified(&directory) {
        return Err(SyncError::invalid("Missing language detector"));
    }
    let mut scanner = Scanner {
        model: detect::load(&directory)?,
        preferred: &language,
        cancel: &cancel,
        changes: Vec::new(),
        offset: 0,
    };
    let mut buffer = Vec::with_capacity(WINDOW + SECOND);
    for block in decode(file, &cancel)? {
        buffer.extend(block?);
        if buffer.len() >= WINDOW {
            let consumed = scanner.window(&buffer, false)?;
            buffer.drain(..consumed);
            scanner.offset += consumed;
        }
    }
    scanner.window(&buffer, true)?;
    check(Some(&cancel))?;
    check_recording(&recording, &original)?;
    let (sections, packs) = plan(&directory, scanner.changes)?;
    Ok(Arc::new(PhoneLanguageScan {
        directory,
        recording,
        original,
        sections,
        packs,
    }))
}

impl PhoneLanguageScan {
    fn missing(&self, cancel: &CancelToken) -> Result<Option<PhonePackStatus>> {
        check(Some(cancel))?;
        check_recording(&self.recording, &self.original)?;
        let vad = VAD.verified(&self.directory);
        for code in &self.packs {
            check(Some(cancel))?;
            let pack = pack::select(&self.directory, code)?;
            let status = pack::status(&self.directory, pack, code, vad);
            if !status.sources.is_empty() {
                return Ok(Some(status));
            }
        }
        Ok(None)
    }
}

#[uniffi::export]
impl PhoneLanguageScan {
    pub fn languages(&self) -> Vec<String> {
        let mut names = Vec::new();
        for section in &self.sections {
            if let Some((_, name, _)) = LANGUAGES
                .iter()
                .find(|(code, _, _)| *code == section.language)
            {
                let name = (*name).to_owned();
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        names
    }

    pub fn next_pack(&self, cancel: Arc<CancelToken>) -> Result<Option<PhonePackStatus>> {
        let _guard = acquire()?;
        self.missing(&cancel)
    }

    pub fn transcribe(&self, cancel: Arc<CancelToken>) -> Result<String> {
        let _guard = acquire()?;
        if self.sections.is_empty() || self.missing(&cancel)?.is_some() {
            return Err(SyncError::invalid("No language or missing pack"));
        }
        transcribe(&self.directory, &self.recording, &self.sections, &cancel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn select_one_pack_for_related_languages_even_when_english_comes_first() {
        let dir = tempdir().unwrap();
        let changes = ["en", "es", "fr", "en", "de", "pt"]
            .into_iter()
            .enumerate()
            .map(|(i, code)| (i * SECOND, code.to_string()))
            .collect();
        let (sections, needed) = plan(dir.path(), changes).unwrap();
        assert_eq!(needed, ["es", "fr"]);
        assert_eq!(sections.len(), 6);
        for (i, section) in sections.iter().enumerate() {
            assert_eq!(section.start, i * SECOND);
            assert!(section.pack.codes.contains(&section.language.as_str()));
        }
        assert_eq!(sections[0].pack.model.name, sections[1].pack.model.name);
        assert_eq!(sections[2].pack.model.name, sections[4].pack.model.name);
    }

    #[test]
    fn a_long_phrase_breaks_at_a_quiet_point_with_context_on_both_sides() {
        let mut samples = vec![0.5; 12 * SECOND];
        samples[SECOND..2 * SECOND].fill(0.);
        samples[6 * SECOND..6 * SECOND + SECOND / 8].fill(0.);
        samples[7 * SECOND..7 * SECOND + SECOND / 4].fill(0.003);
        let cut = quiet_cut(&samples);
        assert!((7 * SECOND..7 * SECOND + SECOND / 4).contains(&cut));
        assert_eq!(quiet_cut(&vec![0.; 12 * SECOND]), 6 * SECOND);
    }
}
