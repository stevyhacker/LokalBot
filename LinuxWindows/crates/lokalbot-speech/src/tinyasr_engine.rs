use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use lokalbot_core::LibraryPaths;
use lokalbot_core::remote_transcription::TimedWord;
use parking_lot::Mutex;
use tinyasr::{DEFAULT_BEAM, Models, Transcription, Word};

use crate::asr::Decoded;
use crate::tinyasr_catalog::{
    TinyAsrPack, default_pack, installed_packs, is_pack_installed, lid_unpacked_path,
    pack_unpacked_path, route_language, vad_unpacked_path,
};

pub struct TinyAsrEngine {
    paths: LibraryPaths,
    threads: usize,
    packs: Mutex<HashMap<&'static str, Arc<Models>>>,
    lid: Mutex<Option<tinyasr::lid::Model>>,
}

impl TinyAsrEngine {
    pub fn load(paths: &LibraryPaths, threads: usize) -> Result<Self> {
        let vad = vad_unpacked_path(paths);
        if !vad.is_file() {
            bail!(
                "TinyASR is incomplete: missing Silero VAD. Download it again in Settings → Models."
            );
        }
        Ok(Self {
            paths: paths.clone(),
            threads: threads.clamp(1, 8),
            packs: Mutex::new(HashMap::new()),
            lid: Mutex::new(None),
        })
    }

    pub fn detect_language(&self, samples: &[f32]) -> Result<Option<String>> {
        if samples.is_empty() {
            return Ok(None);
        }
        let installed = installed_packs(&self.paths);
        if installed.is_empty() {
            return Ok(None);
        }
        let mut candidates: Vec<&'static str> = Vec::new();
        for pack in &installed {
            for &code in pack.lid_candidates {
                if !candidates.contains(&code) {
                    candidates.push(code);
                }
            }
        }
        if candidates.is_empty() {
            return Ok(None);
        }
        let mut slot = self.lid.lock();
        if slot.is_none() {
            let lid_path = lid_unpacked_path(&self.paths);
            let vad_path = vad_unpacked_path(&self.paths);
            let vad_bytes = std::fs::read(&vad_path).map_err(|err| {
                anyhow!(
                    "Could not read TinyASR VAD at {}: {err}",
                    vad_path.display()
                )
            })?;
            let mut lid = tinyasr::lid::Model::from_file(&lid_path)
                .map_err(|err| anyhow!("Could not load TinyASR language detector: {err}"))?;
            lid.set_vad(&vad_bytes).map_err(|err| {
                anyhow!("Could not attach VAD to TinyASR language detector: {err}")
            })?;
            lid.set_threads(self.threads);
            *slot = Some(lid);
        }
        let lid = slot.as_ref().expect("lid loaded above");
        Ok(lid.detect(samples, &candidates).map(|(lang, _)| lang))
    }

    pub fn decode(
        &self,
        samples: &[f32],
        language: Option<&str>,
        hotwords: &[String],
    ) -> Result<Decoded> {
        if samples.is_empty() {
            return Ok(Decoded::default());
        }
        let (pack, tag) = self.resolve_pack_and_tag(samples, language)?;
        let models = self.load_pack(pack)?;
        let mut transcription = Transcription::new(&models, tag, DEFAULT_BEAM)
            .map_err(|err| anyhow!("TinyASR could not start {tag}: {err}"))?;
        if !hotwords.is_empty() {
            let refs: Vec<&str> = hotwords
                .iter()
                .map(|h| h.trim())
                .filter(|h| !h.is_empty())
                .collect();
            if !refs.is_empty() {
                transcription.set_context_phrases(&refs, 0.0);
            }
        }
        let mut all_words: Vec<Word> = Vec::new();
        for chunk in samples.chunks(16_000) {
            transcription.push(chunk);
            for words in transcription.by_ref() {
                all_words.extend(words);
            }
        }
        transcription.finish();
        for words in transcription {
            all_words.extend(words);
        }
        Ok(decoded_from_words(&all_words))
    }

    fn resolve_pack_and_tag(
        &self,
        samples: &[f32],
        language: Option<&str>,
    ) -> Result<(&'static TinyAsrPack, &'static str)> {
        if let Some(code) = language
            .map(str::trim)
            .filter(|code| !code.is_empty() && !code.eq_ignore_ascii_case("auto"))
        {
            let route = route_language(code)
                .ok_or_else(|| anyhow!("TinyASR does not support language “{code}”."))?;
            if !is_pack_installed(&self.paths, route.pack) {
                bail!(
                    "{} is not downloaded yet. Download it in Settings → Models.",
                    route.pack.display_name
                );
            }
            return Ok((route.pack, route.language_tag));
        }
        if let Some(detected) = self.detect_language(samples)?
            && let Some(route) = route_language(&detected)
            && is_pack_installed(&self.paths, route.pack)
        {
            return Ok((route.pack, route.language_tag));
        }
        let fallback = default_pack();
        if is_pack_installed(&self.paths, fallback) {
            return Ok((fallback, "en"));
        }
        if let Some(first) = installed_packs(&self.paths).into_iter().next() {
            let tag = first.lid_candidates.first().copied().unwrap_or("en");
            return Ok((first, tag));
        }
        bail!("TinyASR is not downloaded yet. Download it in Settings → Models.")
    }

    fn load_pack(&self, pack: &'static TinyAsrPack) -> Result<Arc<Models>> {
        let mut cache = self.packs.lock();
        if let Some(loaded) = cache.get(pack.id) {
            return Ok(Arc::clone(loaded));
        }
        let tzf = pack_unpacked_path(&self.paths, pack);
        let vad = vad_unpacked_path(&self.paths);
        let mut models = Models::load_file(&tzf, &vad)
            .map_err(|err| anyhow!("Could not load {}: {err}", pack.display_name))?;
        models.set_threads(self.threads);
        let shared = Arc::new(models);
        cache.insert(pack.id, Arc::clone(&shared));
        Ok(shared)
    }
}

pub fn words_to_text(words: &[Word]) -> String {
    let mut text = String::new();
    for word in words {
        if !text.is_empty() && !word.join && !word.text.starts_with('\n') && !text.ends_with('\n') {
            text.push(' ');
        }
        text.push_str(&word.text);
    }
    text
}

pub fn timed_words(words: &[Word]) -> Vec<TimedWord> {
    let mut out: Vec<TimedWord> = Vec::with_capacity(words.len());
    for word in words {
        let trimmed = word.text.trim();
        if trimmed.is_empty() {
            continue;
        }
        let start = f64::from(word.start).max(0.0);
        let end = f64::from(word.end).max(start);
        let has_alnum = trimmed.chars().any(char::is_alphanumeric);
        if !has_alnum {
            if let Some(prev) = out.last_mut() {
                if !word.join {
                    prev.text.push(' ');
                }
                prev.text.push_str(trimmed);
                prev.end = prev.end.max(end);
            }
            continue;
        }
        let prev_start = out.last().map_or(0.0, |w| w.start);
        let clamped_start = start.max(prev_start);
        let clamped_end = if end > clamped_start {
            end
        } else {
            clamped_start + 0.01
        };
        out.push(TimedWord {
            text: trimmed.to_string(),
            start: clamped_start,
            end: clamped_end,
        });
    }
    out
}

pub fn decoded_from_words(words: &[Word]) -> Decoded {
    Decoded {
        text: words_to_text(words),
        tokens: Vec::new(),
        timestamps: Vec::new(),
        words: timed_words(words),
    }
}

pub fn track_lid_probe(samples: &[f32], spans: &[crate::vad::Span]) -> Vec<f32> {
    const MAX_PROBE_SAMPLES: usize = 30 * crate::vad::SAMPLE_RATE;
    let mut probe = Vec::new();
    for span in spans {
        let slice = span.samples(samples);
        let remaining = MAX_PROBE_SAMPLES.saturating_sub(probe.len());
        if remaining == 0 {
            break;
        }
        probe.extend_from_slice(&slice[..slice.len().min(remaining)]);
    }
    if probe.is_empty() {
        let limit = samples.len().min(MAX_PROBE_SAMPLES);
        probe.extend_from_slice(&samples[..limit]);
    }
    probe
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timed_words_merges_punctuation_only_tokens_and_preserves_monotonicity() {
        let words = vec![
            Word {
                text: "Hello".into(),
                start: 0.2,
                end: 0.5,
                join: false,
            },
            Word {
                text: "...".into(),
                start: 0.5,
                end: 0.6,
                join: true,
            },
            Word {
                text: "world".into(),
                start: 0.4,
                end: 0.4,
                join: false,
            },
        ];
        let decoded = decoded_from_words(&words);
        assert_eq!(decoded.text, "Hello... world");
        assert_eq!(decoded.words.len(), 2);
        assert_eq!(decoded.words[0].text, "Hello...");
        assert!((decoded.words[0].end - 0.6).abs() < 1e-6);
        assert_eq!(decoded.words[1].text, "world");
        assert!(decoded.words[1].start >= decoded.words[0].start);
        assert!(decoded.words[1].end > decoded.words[1].start);
    }

    #[test]
    fn track_lid_probe_caps_at_thirty_seconds_of_vad_speech() {
        let samples = vec![0.1f32; 60 * crate::vad::SAMPLE_RATE];
        let spans = vec![
            crate::vad::Span {
                start: 1.0,
                end: 21.0,
                precision: lokalbot_core::TimingPrecision::Span,
            },
            crate::vad::Span {
                start: 25.0,
                end: 50.0,
                precision: lokalbot_core::TimingPrecision::Span,
            },
        ];
        let probe = track_lid_probe(&samples, &spans);
        assert_eq!(probe.len(), 30 * crate::vad::SAMPLE_RATE);
    }
}
