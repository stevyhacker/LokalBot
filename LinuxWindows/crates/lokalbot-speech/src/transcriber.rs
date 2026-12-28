use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;

use anyhow::{Context, Result, anyhow};
use lokalbot_core::model::EchoReport;
use lokalbot_core::remote_transcription::{TimedWord, WindowTranscription};
use lokalbot_core::voice::{
    AudioTurn, TrackClock, TurnAnchor, VoiceSample, label_samples, label_turns,
};
use lokalbot_core::{
    AttributionMethod, AttributionSource, LibraryPaths, Segment, TimingPrecision, Transcript,
};
use parking_lot::{Mutex, MutexGuard};

use crate::asr::{Asr, Decoded};
use crate::attribution::{
    AlignedSegment, Region, Turn, attribute_words, regions, renumber_speakers, track_attribution,
};
use crate::bleed_gate::{BleedGate, envelope};
use crate::diarize::{CLUSTER_THRESHOLD, Diarizer};
use crate::echo::{EchoRemoval, echo_disabled, echo_failed, echo_no_reference, remove_echo};
use crate::language::validate_language;
use crate::models::{self, SpeechModel};
use crate::sanitize::sanitize;
use crate::text::{PromptEcho, join_texts, normalized_text, prompt_terms};
use crate::tinyasr_engine::track_lid_probe;
use crate::vad::{SAMPLE_RATE, Span, Vad, speech_seconds, split};
use crate::voice::{VoiceExtractor, raw_turns, voice_samples};

pub const MIN_AUDIO_SECONDS: f64 = 0.3;
pub const MIN_SPEECH_SECONDS: f64 = 0.5;
const MIN_PIECE_SECONDS: f64 = 0.8;
const SERVER_WINDOW_SECONDS: f64 = 15.0;
const SERVER_WINDOW_GAP_SECONDS: f64 = 2.0;
const LOCAL_SERVER_WINDOW_GAP_SECONDS: f64 = 5.0;
const SERVER_UPLOADS: usize = 3;
const SERVER_MINIMUM_SAMPLES: usize = SAMPLE_RATE / 10;
const LOCAL_SERVER_MINIMUM_SAMPLES: usize = 160;

pub trait SpeechServer: Send + Sync {
    fn transcribe(
        &self,
        samples: &[f32],
        language: Option<&str>,
        prompt: Option<&str>,
        cancel: &AtomicBool,
    ) -> Result<String>;

    fn provides_word_timings(&self) -> bool {
        false
    }

    fn transcribe_timed(
        &self,
        samples: &[f32],
        language: Option<&str>,
        prompt: Option<&str>,
        cancel: &AtomicBool,
    ) -> Result<WindowTranscription> {
        Ok(WindowTranscription {
            text: self.transcribe(samples, language, prompt, cancel)?,
            words: Vec::new(),
        })
    }
}

enum Recognizer {
    Local {
        model: &'static SpeechModel,
        asr: Box<Asr>,
    },
    LocalServer {
        model: &'static SpeechModel,
        server: Arc<dyn SpeechServer>,
        max_concurrent: usize,
    },
    Server {
        name: String,
        server: Arc<dyn SpeechServer>,
    },
}

#[derive(Default)]
struct Vocabulary {
    hotwords: Vec<String>,
    prompt: Option<String>,
}

impl Vocabulary {
    fn is_empty(&self) -> bool {
        self.hotwords.is_empty() && self.prompt.is_none()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SpeechError {
    #[error("Recording was too short to transcribe.")]
    TooShort,
    #[error("No speech detected.")]
    NoSpeech,
    #[error("Transcription was cancelled.")]
    Cancelled,
    #[error("{0} is not downloaded yet.")]
    NotInstalled(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct TranscribeOptions {
    pub language: Option<String>,
    pub diarize: bool,
    pub microphone_is_user: bool,
    pub vocabulary_prompt: Option<String>,
    pub content_range: Option<(f64, f64)>,
    pub collect_voice_samples: bool,
    pub echo: Option<TrackClock>,
    pub clock: Option<TrackClock>,
}

impl Default for TranscribeOptions {
    fn default() -> Self {
        Self {
            language: None,
            diarize: false,
            microphone_is_user: true,
            vocabulary_prompt: None,
            content_range: None,
            collect_voice_samples: false,
            echo: None,
            clock: None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct DetailedTranscript {
    pub transcript: Transcript,
    pub turns: Vec<AudioTurn>,
    pub samples: Vec<VoiceSample>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TranscribeProgress {
    DetectingSpeech,
    IdentifyingSpeakers,
    Transcribing { fraction: f32 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct RawSegment {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

struct Piece {
    span: Span,
    region: Option<usize>,
}

struct TrackPlan {
    source: AttributionSource,
    path: std::path::PathBuf,
    spans: Vec<Span>,
    regions: Option<Vec<Region>>,
    diarized: Vec<Turn>,
    speech: f64,
    turns: Vec<(String, TurnAnchor)>,
    samples: Vec<VoiceSample>,
}

pub struct Transcriber {
    recognizer: Recognizer,
    vad: Vad,
    paths: LibraryPaths,
    threads: usize,
    diarizer: Mutex<Option<Arc<Diarizer>>>,
    voices: Mutex<Option<Arc<VoiceExtractor>>>,
    decoding: Mutex<()>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DictationTranscription {
    pub text: String,
    pub used_prompt: bool,
}

impl Transcriber {
    pub fn load(paths: &LibraryPaths, model_id: &str, threads: usize) -> Result<Transcriber> {
        let model = models::find(model_id)
            .filter(|m| m.is_transcription())
            .ok_or_else(|| anyhow!("Unknown transcription model “{model_id}”"))?;
        if !models::is_installed(paths, model) {
            return Err(SpeechError::NotInstalled(model.display_name.to_string()).into());
        }
        let threads = effective_threads(threads);
        let started = Instant::now();
        let asr = Box::new(Asr::load(paths, model, threads)?);
        let transcriber = Self::with_recognizer(paths, threads, Recognizer::Local { model, asr });
        log::info!(
            "speech: loaded {} in {:.2}s ({threads} threads)",
            model.display_name,
            started.elapsed().as_secs_f64()
        );
        Ok(transcriber)
    }

    pub fn with_local_server(
        paths: &LibraryPaths,
        threads: usize,
        model: &'static SpeechModel,
        server: Arc<dyn SpeechServer>,
        max_concurrent: usize,
    ) -> Transcriber {
        let threads = effective_threads(threads);
        Self::with_recognizer(
            paths,
            threads,
            Recognizer::LocalServer {
                model,
                server,
                max_concurrent: max_concurrent.max(1),
            },
        )
    }

    pub fn with_server(
        paths: &LibraryPaths,
        threads: usize,
        name: String,
        server: Arc<dyn SpeechServer>,
    ) -> Transcriber {
        let threads = effective_threads(threads);
        Self::with_recognizer(paths, threads, Recognizer::Server { name, server })
    }

    fn with_recognizer(
        paths: &LibraryPaths,
        threads: usize,
        recognizer: Recognizer,
    ) -> Transcriber {
        let vad_model = models::vad_model();
        let vad = if models::is_installed(paths, vad_model) {
            Vad::new(
                Some(&models::model_file(paths, vad_model, vad_model.files[0])),
                threads,
            )
        } else {
            log::warn!(
                "speech: {} is not installed; using the energy detector",
                vad_model.display_name
            );
            Vad::new(None, threads)
        };
        Transcriber {
            recognizer,
            vad,
            paths: paths.clone(),
            threads,
            diarizer: Mutex::new(None),
            voices: Mutex::new(None),
            decoding: Mutex::new(()),
        }
    }

    pub fn display_name(&self) -> &str {
        match &self.recognizer {
            Recognizer::Local { model, .. } | Recognizer::LocalServer { model, .. } => {
                model.display_name
            }
            Recognizer::Server { name, .. } => name,
        }
    }

    fn accepts_prompt(&self) -> bool {
        match &self.recognizer {
            Recognizer::Local { model, .. } | Recognizer::LocalServer { model, .. } => {
                model.supports_prompt
            }
            Recognizer::Server { .. } => true,
        }
    }

    fn max_span(&self) -> f64 {
        match &self.recognizer {
            Recognizer::Local { model, .. } | Recognizer::LocalServer { model, .. } => {
                model.max_span_seconds()
            }
            Recognizer::Server { .. } => SERVER_WINDOW_SECONDS,
        }
    }

    fn check_language(&self, language: Option<&str>) -> Result<()> {
        let id = match &self.recognizer {
            Recognizer::Local { model, .. } | Recognizer::LocalServer { model, .. } => model.id,
            Recognizer::Server { .. } => lokalbot_core::remote_transcription::MODEL_ID,
        };
        validate_language(id, self.display_name(), language)?;
        Ok(())
    }

    fn detect_track_language(&self, samples: &[f32], spans: &[Span]) -> Result<Option<String>> {
        let Recognizer::Local { model, asr } = &self.recognizer else {
            return Ok(None);
        };
        if model.family() != Some(models::Family::TinyAsr) {
            return Ok(None);
        }
        let probe = track_lid_probe(samples, spans);
        let turn = self.decoding.lock();
        let detected = asr.detect_language(&probe);
        MutexGuard::unlock_fair(turn);
        detected
    }

    fn decode(
        &self,
        samples: &[f32],
        language: Option<&str>,
        vocabulary: &Vocabulary,
        word_timings: bool,
        cancel: &AtomicBool,
    ) -> Result<Decoded> {
        match &self.recognizer {
            Recognizer::Local { asr, .. } => {
                let turn = self.decoding.lock();
                let decoded = asr.decode(samples, language, &vocabulary.hotwords);
                MutexGuard::unlock_fair(turn);
                decoded
            }
            Recognizer::LocalServer { server, .. } => {
                if samples.is_empty() {
                    return Ok(Decoded::default());
                }
                let text = if samples.len() < LOCAL_SERVER_MINIMUM_SAMPLES {
                    let mut padded = samples.to_vec();
                    padded.resize(LOCAL_SERVER_MINIMUM_SAMPLES, 0.0);
                    server.transcribe(&padded, language, vocabulary.prompt.as_deref(), cancel)?
                } else {
                    server.transcribe(samples, language, vocabulary.prompt.as_deref(), cancel)?
                };
                Ok(Decoded {
                    text,
                    ..Default::default()
                })
            }
            Recognizer::Server { server, .. } => {
                if samples.len() < SERVER_MINIMUM_SAMPLES {
                    return Ok(Decoded::default());
                }
                if word_timings {
                    let reply = server.transcribe_timed(
                        samples,
                        language,
                        vocabulary.prompt.as_deref(),
                        cancel,
                    )?;
                    return Ok(Decoded {
                        text: reply.text,
                        words: reply.words,
                        ..Default::default()
                    });
                }
                let text =
                    server.transcribe(samples, language, vocabulary.prompt.as_deref(), cancel)?;
                Ok(Decoded {
                    text,
                    ..Default::default()
                })
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn decode_pieces(
        &self,
        pieces: &[Piece],
        samples: &[f32],
        language: Option<&str>,
        vocabulary: &Vocabulary,
        word_timings: bool,
        concurrency: usize,
        skip_short_errors: bool,
        cancel: &AtomicBool,
        advance: &mut dyn FnMut(f64),
    ) -> Result<Vec<Decoded>> {
        let next = AtomicUsize::new(0);
        let failed = AtomicBool::new(false);
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut decoded = vec![Decoded::default(); pieces.len()];
        let mut first_error = None;
        std::thread::scope(|scope| {
            for _ in 0..concurrency.max(1).min(pieces.len()) {
                let (sender, next, failed) = (sender.clone(), &next, &failed);
                scope.spawn(move || {
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        if index >= pieces.len()
                            || failed.load(Ordering::Relaxed)
                            || cancel.load(Ordering::Relaxed)
                        {
                            return;
                        }
                        let piece = &pieces[index];
                        let result = match self.decode(
                            piece.span.samples(samples),
                            language,
                            vocabulary,
                            word_timings,
                            cancel,
                        ) {
                            Ok(decoded) => Ok(decoded),
                            Err(error) if skip_short_errors && piece.span.duration() < 1.0 => {
                                log::warn!(
                                    "speech: skipped a {:.2}s span the model rejected: {error:#}",
                                    piece.span.duration()
                                );
                                Ok(Decoded::default())
                            }
                            Err(error) => Err(error),
                        };
                        failed.fetch_or(result.is_err(), Ordering::Relaxed);
                        let _ = sender.send((index, result));
                    }
                });
            }
            drop(sender);
            for (index, result) in receiver {
                match result {
                    Ok(text) => {
                        decoded[index] = text;
                        advance(pieces[index].span.duration());
                    }
                    Err(error) => {
                        first_error.get_or_insert(error);
                    }
                }
            }
        });
        check_cancelled(cancel)?;
        match first_error {
            Some(error) => Err(error),
            None => Ok(decoded),
        }
    }

    fn language<'a>(&self, language: Option<&'a str>) -> Option<&'a str> {
        language
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.eq_ignore_ascii_case("auto"))
    }

    fn vocabulary(&self, prompt: Option<&str>) -> Vocabulary {
        match &self.recognizer {
            Recognizer::Local { model, .. } if model.supports_prompt => Vocabulary {
                hotwords: prompt_terms(prompt),
                prompt: None,
            },
            Recognizer::Local { .. } => Vocabulary::default(),
            Recognizer::LocalServer { model, .. } if !model.supports_prompt => {
                Vocabulary::default()
            }
            Recognizer::LocalServer { .. } | Recognizer::Server { .. } => Vocabulary {
                hotwords: Vec::new(),
                prompt: prompt
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .map(str::to_string),
            },
        }
    }

    fn prompt_echo(&self, prompt: Option<&str>) -> Option<PromptEcho> {
        if self.accepts_prompt() {
            PromptEcho::new(prompt)
        } else {
            None
        }
    }

    fn diarizer(&self) -> Option<Arc<Diarizer>> {
        let mut slot = self.diarizer.lock();
        if let Some(diarizer) = slot.as_ref() {
            return Some(Arc::clone(diarizer));
        }
        let [segmentation, embedding] = models::diarization_models() else {
            return None;
        };
        if !models::is_installed(&self.paths, segmentation)
            || !models::is_installed(&self.paths, embedding)
        {
            log::warn!("speech: speaker models are not installed; skipping speaker separation");
            return None;
        }
        let loaded = Diarizer::load(
            &models::model_file(&self.paths, segmentation, segmentation.files[0]),
            &models::model_file(&self.paths, embedding, embedding.files[0]),
            self.threads,
            CLUSTER_THRESHOLD,
        );
        match loaded {
            Ok(diarizer) => {
                let diarizer = Arc::new(diarizer);
                *slot = Some(Arc::clone(&diarizer));
                Some(diarizer)
            }
            Err(error) => {
                log::warn!("speech: {error:#}; skipping speaker separation");
                None
            }
        }
    }

    fn voice_extractor(&self) -> Option<Arc<VoiceExtractor>> {
        let mut slot = self.voices.lock();
        if let Some(extractor) = slot.as_ref() {
            return Some(Arc::clone(extractor));
        }
        match load_voice_extractor(&self.paths, self.threads) {
            Ok(extractor) => {
                let extractor = Arc::new(extractor);
                *slot = Some(Arc::clone(&extractor));
                Some(extractor)
            }
            Err(error) => {
                log::warn!("speech: {error:#}; voices are not measured");
                None
            }
        }
    }

    pub fn transcribe_samples(
        &self,
        samples_16k: &[f32],
        language: Option<&str>,
        prompt: Option<&str>,
    ) -> Result<Vec<RawSegment>> {
        self.transcribe_samples_cancellable(samples_16k, language, prompt, &AtomicBool::new(false))
    }

    pub fn transcribe_samples_cancellable(
        &self,
        samples_16k: &[f32],
        language: Option<&str>,
        prompt: Option<&str>,
        cancel: &AtomicBool,
    ) -> Result<Vec<RawSegment>> {
        check_cancelled(cancel)?;
        self.check_language(language)?;
        let spans = self.vad.speech(samples_16k)?;
        let pieces: Vec<Piece> = split(&spans, self.max_span())
            .into_iter()
            .map(|span| Piece { span, region: None })
            .collect();
        let requested_language = self.language(language);
        let detected_language = if requested_language.is_none() {
            self.detect_track_language(samples_16k, &spans)?
        } else {
            None
        };
        let language = requested_language.or(detected_language.as_deref());
        let vocabulary = self.vocabulary(prompt);
        let echo = self.prompt_echo(prompt);
        let mut out = Vec::new();
        for piece in &pieces {
            check_cancelled(cancel)?;
            let decoded = self.decode(
                piece.span.samples(samples_16k),
                language,
                &vocabulary,
                false,
                cancel,
            )?;
            for (start, end, text, _) in self.segments_of(&decoded, piece.span) {
                if !echo.as_ref().is_some_and(|e| e.matches(&text)) {
                    out.push(RawSegment { start, end, text });
                }
            }
        }
        Ok(out)
    }

    pub fn transcribe_meeting(
        &self,
        mic: Option<&Path>,
        system: Option<&Path>,
        options: &TranscribeOptions,
        progress: &mut dyn FnMut(TranscribeProgress),
    ) -> Result<Transcript> {
        self.transcribe_meeting_cancellable(mic, system, options, &AtomicBool::new(false), progress)
    }

    pub fn transcribe_meeting_cancellable(
        &self,
        mic: Option<&Path>,
        system: Option<&Path>,
        options: &TranscribeOptions,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(TranscribeProgress),
    ) -> Result<Transcript> {
        self.transcribe_meeting_detailed_cancellable(mic, system, options, cancel, progress)
            .map(|detailed| detailed.transcript)
    }

    pub fn transcribe_meeting_detailed(
        &self,
        mic: Option<&Path>,
        system: Option<&Path>,
        options: &TranscribeOptions,
        progress: &mut dyn FnMut(TranscribeProgress),
    ) -> Result<DetailedTranscript> {
        self.transcribe_meeting_detailed_cancellable(
            mic,
            system,
            options,
            &AtomicBool::new(false),
            progress,
        )
    }

    pub fn transcribe_meeting_detailed_cancellable(
        &self,
        mic: Option<&Path>,
        system: Option<&Path>,
        options: &TranscribeOptions,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(TranscribeProgress),
    ) -> Result<DetailedTranscript> {
        check_cancelled(cancel)?;
        self.check_language(options.language.as_deref())?;
        let started = Instant::now();
        let language = self.language(options.language.as_deref());
        let prompt = options.vocabulary_prompt.as_deref();
        let vocabulary = self.vocabulary(prompt);
        let mut first_error: Option<anyhow::Error> = None;

        progress(TranscribeProgress::DetectingSpeech);
        let (cleaned, echo_report) = self.clean_microphone(mic, system, options, cancel)?;
        let gate = match (mic, system, &cleaned) {
            (Some(mic), Some(system), None) => detect_bleed(mic, system),
            _ => None,
        };
        let mut plans = Vec::new();
        for (source, path) in [
            (AttributionSource::Microphone, mic),
            (AttributionSource::System, system),
        ] {
            let Some(path) = path else { continue };
            let heard = Heard::of(source, gate.as_ref(), cleaned.as_deref());
            match self.plan_track(source, path, options, heard, cancel, progress) {
                Ok(Some(plan)) => plans.push(plan),
                Ok(None) => {}
                Err(error)
                    if error
                        .downcast_ref::<SpeechError>()
                        .is_some_and(|e| matches!(e, SpeechError::Cancelled)) =>
                {
                    return Err(error);
                }
                Err(error) => {
                    log::warn!("speech: {} track failed: {error:#}", track_name(source));
                    first_error.get_or_insert(error);
                }
            }
        }

        let total_speech: f64 = plans.iter().map(|p| p.speech).sum();
        let mut done = 0.0;
        progress(TranscribeProgress::Transcribing { fraction: 0.0 });
        let mut segments = Vec::new();
        for plan in &plans {
            let heard = Heard::of(plan.source, gate.as_ref(), cleaned.as_deref());
            match self.decode_track(
                plan,
                language,
                &vocabulary,
                options,
                heard,
                cancel,
                &mut |seconds| {
                    done += seconds;
                    let fraction = if total_speech > 0.0 {
                        (done / total_speech).min(1.0) as f32
                    } else {
                        1.0
                    };
                    progress(TranscribeProgress::Transcribing { fraction });
                },
            ) {
                Ok(mut track) => {
                    let report = sanitize(&mut track, prompt);
                    if report.changed() {
                        log::info!(
                            "speech: transcript cleanup track={} changed={} removed={} removed_words={}",
                            track_name(plan.source),
                            report.changed_segments,
                            report.removed_segments,
                            report.removed_words
                        );
                    }
                    segments.append(&mut track.segments);
                }
                Err(error)
                    if error
                        .downcast_ref::<SpeechError>()
                        .is_some_and(|e| matches!(e, SpeechError::Cancelled)) =>
                {
                    return Err(error);
                }
                Err(error) => {
                    log::warn!(
                        "speech: {} track failed: {error:#}",
                        track_name(plan.source)
                    );
                    first_error.get_or_insert(error);
                }
            }
        }
        if let Some(error) = first_error {
            return Err(error);
        }
        segments.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.end.total_cmp(&b.end)));
        self.check_for_echo(&mut segments, mic, system, options, cancel);
        let mut transcript = Transcript {
            segments,
            engine: self.display_name().to_string(),
            echo_report,
            ..Default::default()
        };
        sanitize(&mut transcript, prompt);
        progress(TranscribeProgress::Transcribing { fraction: 1.0 });
        let audio: f64 = plans
            .iter()
            .map(|p| p.spans.last().map_or(0.0, |s| s.end))
            .fold(0.0, f64::max);
        log::info!(
            "speech: meeting transcribed engine={} audio={audio:.1}s speech={total_speech:.1}s elapsed={:.1}s segments={}",
            self.display_name(),
            started.elapsed().as_secs_f64(),
            transcript.segments.len()
        );
        let mut turns = Vec::new();
        let mut samples = Vec::new();
        for plan in &plans {
            turns.extend(label_turns(&plan.turns, &transcript, plan.source));
            samples.extend(label_samples(&plan.samples, &transcript, plan.source));
        }
        Ok(DetailedTranscript {
            transcript,
            turns,
            samples,
        })
    }

    fn check_for_echo(
        &self,
        segments: &mut Vec<Segment>,
        mic: Option<&Path>,
        system: Option<&Path>,
        options: &TranscribeOptions,
        cancel: &AtomicBool,
    ) {
        let clock = options
            .clock
            .as_ref()
            .or(options.echo.as_ref())
            .unwrap_or(&TrackClock::Unknown);
        let analysis = match (mic, system) {
            (Some(mic), Some(system)) => {
                crate::echo_evidence::analyze(segments, mic, system, clock, &|| {
                    cancel.load(Ordering::Relaxed)
                })
                .unwrap_or_else(|error| {
                    log::warn!("speech: the echo check could not read the tracks: {error:#}");
                    Default::default()
                })
            }
            _ => Default::default(),
        };
        for index in &analysis.suspected {
            segments[*index].attribution = Some(lokalbot_core::speaker_bleed::suspected_echo());
        }
        let bleed = lokalbot_core::speaker_bleed::filter_bleed(segments, &analysis.verified);
        if bleed.changed() {
            log::info!(
                "speech: speaker bleed removed={} removed_words={} suspected={}",
                bleed.removed_segments,
                bleed.removed_words,
                bleed.suspected.len()
            );
        }
    }

    fn clean_microphone(
        &self,
        mic: Option<&Path>,
        system: Option<&Path>,
        options: &TranscribeOptions,
        cancel: &AtomicBool,
    ) -> Result<(Option<Vec<f32>>, Option<EchoReport>)> {
        let Some(mic) = mic else {
            return Ok((None, None));
        };
        let Some(clock) = &options.echo else {
            return Ok((None, Some(echo_disabled())));
        };
        let Some(system) = system else {
            return Ok((None, Some(echo_no_reference())));
        };
        let tracks = lokalbot_audio::read_mono_16k(mic)
            .and_then(|mic| Ok((mic, lokalbot_audio::read_mono_16k(system)?)));
        let (mic, system) = match tracks {
            Ok(tracks) => tracks,
            Err(error) => {
                log::warn!("speech: echo cancellation could not read the tracks: {error}");
                return Ok((None, Some(echo_failed())));
            }
        };
        let removal = remove_echo(&mic, &system, clock, &|| cancel.load(Ordering::Relaxed));
        match removal {
            Some(EchoRemoval { cleaned, report }) => Ok((cleaned, Some(report))),
            None => Err(SpeechError::Cancelled.into()),
        }
    }

    fn plan_track(
        &self,
        source: AttributionSource,
        path: &Path,
        options: &TranscribeOptions,
        heard: Heard<'_>,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(TranscribeProgress),
    ) -> Result<Option<TrackPlan>> {
        let samples = read_track(path, heard, options.content_range)?;
        let duration = samples.len() as f64 / SAMPLE_RATE as f64;
        if duration < MIN_AUDIO_SECONDS {
            log::info!(
                "speech: transcription track skipped track={} reason=no-audio",
                track_name(source)
            );
            return Ok(None);
        }
        check_cancelled(cancel)?;
        let spans = self.vad.speech(&samples)?;
        let speech = speech_seconds(&spans);
        if speech < MIN_SPEECH_SECONDS {
            log::info!(
                "speech: transcription track skipped track={} reason=no-speech",
                track_name(source)
            );
            return Ok(None);
        }
        let mut track_regions = None;
        let mut diarized = Vec::new();
        let mut raw = Vec::new();
        let mut voices = Vec::new();
        if options.diarize
            && let Some(diarizer) = self.diarizer()
        {
            progress(TranscribeProgress::IdentifyingSpeakers);
            check_cancelled(cancel)?;
            let started = Instant::now();
            match diarizer.turns(&samples) {
                Ok(turns) => {
                    let speakers = distinct_speakers(&turns);
                    log::info!(
                        "speech: speakers track={} voices={speakers} turns={} elapsed={:.1}s",
                        track_name(source),
                        turns.len(),
                        started.elapsed().as_secs_f64()
                    );
                    if !turns.is_empty() {
                        track_regions = Some(regions(
                            duration,
                            &turns,
                            source,
                            options.microphone_is_user,
                        ));
                    }
                    raw = raw_turns(&turns);
                    diarized = turns.clone();
                    if options.collect_voice_samples
                        && let Some(extractor) = self.voice_extractor()
                    {
                        voices = voice_samples(&extractor, &samples, &turns, source, &|| {
                            cancel.load(Ordering::Relaxed)
                        });
                    }
                }
                Err(error) => log::warn!(
                    "speech: speaker separation failed on {}: {error:#}",
                    track_name(source)
                ),
            }
        }
        Ok(Some(TrackPlan {
            source,
            path: path.to_path_buf(),
            spans,
            regions: track_regions,
            diarized,
            speech,
            turns: raw,
            samples: voices,
        }))
    }

    #[allow(clippy::too_many_arguments)]
    fn decode_track(
        &self,
        plan: &TrackPlan,
        language: Option<&str>,
        vocabulary: &Vocabulary,
        options: &TranscribeOptions,
        heard: Heard<'_>,
        cancel: &AtomicBool,
        advance: &mut dyn FnMut(f64),
    ) -> Result<Transcript> {
        let started = Instant::now();
        let samples = read_track(&plan.path, heard, options.content_range)?;
        let max_span = self.max_span();
        let (parallel_workers, merge_gap, skip_short_errors) = match &self.recognizer {
            Recognizer::Server { .. } => (SERVER_UPLOADS, Some(SERVER_WINDOW_GAP_SECONDS), false),
            Recognizer::LocalServer { max_concurrent, .. } => (
                *max_concurrent,
                Some(LOCAL_SERVER_WINDOW_GAP_SECONDS),
                false,
            ),
            Recognizer::Local { model, .. } if model.provides_word_timings() => {
                (1, Some(LOCAL_SERVER_WINDOW_GAP_SECONDS), true)
            }
            Recognizer::Local { .. } => (1, None, true),
        };
        let word_timed = plan.regions.is_some()
            && match &self.recognizer {
                Recognizer::Server { server, .. } => server.provides_word_timings(),
                Recognizer::Local { model, .. } => model.provides_word_timings(),
                Recognizer::LocalServer { .. } => false,
            };
        let detected_language = if language.is_none() {
            self.detect_track_language(&samples, &plan.spans)?
        } else {
            None
        };
        let effective_language = language.or(detected_language.as_deref());
        let spans = if let Some(gap) = merge_gap
            && (plan.regions.is_none() || word_timed)
        {
            merge_spans(&plan.spans, gap, max_span)
        } else {
            plan.spans.clone()
        };
        let cut_at = if word_timed {
            None
        } else {
            plan.regions.as_deref()
        };
        let pieces = pieces(&spans, cut_at, max_span);
        let fallback = track_attribution(plan.source, options.microphone_is_user);
        let label = crate::attribution::prefix(plan.source);
        let echo = self.prompt_echo(options.vocabulary_prompt.as_deref());
        let uploaded = if parallel_workers > 1
            || word_timed
            || matches!(self.recognizer, Recognizer::Server { .. })
        {
            Some(self.decode_pieces(
                &pieces,
                &samples,
                effective_language,
                vocabulary,
                word_timed,
                parallel_workers,
                skip_short_errors,
                cancel,
                advance,
            )?)
        } else {
            None
        };
        let duration = samples.len() as f64 / SAMPLE_RATE as f64;
        if word_timed {
            let uploaded = uploaded.unwrap_or_default();
            let aligned = word_timed_clips(&pieces, &uploaded, echo.as_ref());
            log::info!(
                "speech: word-timed={}/{} clips",
                aligned.iter().filter(|clip| !clip.words.is_empty()).count(),
                aligned.len()
            );
            let mut segments = attribute_words(
                &aligned,
                duration,
                &plan.diarized,
                plan.source,
                options.microphone_is_user,
                options.content_range.unwrap_or((0.0, duration)),
            );
            renumber_speakers(&mut segments);
            return Ok(Transcript {
                segments,
                engine: self.display_name().to_string(),
                ..Default::default()
            });
        }
        let mut segments = Vec::new();
        for (index, piece) in pieces.iter().enumerate() {
            check_cancelled(cancel)?;
            let decoded = if let Some(uploaded) = &uploaded {
                uploaded[index].clone()
            } else {
                let decoded = match self.decode(
                    piece.span.samples(&samples),
                    effective_language,
                    vocabulary,
                    false,
                    cancel,
                ) {
                    Ok(decoded) => decoded,
                    Err(error) if skip_short_errors && piece.span.duration() < 1.0 => {
                        log::warn!(
                            "speech: skipped a {:.2}s span the model rejected: {error:#}",
                            piece.span.duration()
                        );
                        advance(piece.span.duration());
                        continue;
                    }
                    Err(error) => return Err(error),
                };
                advance(piece.span.duration());
                decoded
            };
            log::debug!(
                "speech: piece {:.2}-{:.2} text={:?} tokens={} stamps={:?}",
                piece.span.start,
                piece.span.end,
                decoded.text,
                decoded.tokens.len(),
                decoded
                    .timestamps
                    .iter()
                    .map(|t| (t * 100.0).round() / 100.0)
                    .collect::<Vec<_>>()
            );
            let (speaker, attribution) =
                match piece.region.and_then(|i| plan.regions.as_ref()?.get(i)) {
                    Some(region) => (region.speaker.clone(), region.attribution),
                    None => (label.to_string(), fallback),
                };
            for (start, end, text, precision) in self.segments_of(&decoded, piece.span) {
                if echo.as_ref().is_some_and(|e| e.matches(&text)) {
                    continue;
                }
                segments.push(Segment {
                    start,
                    end,
                    speaker: speaker.clone(),
                    text,
                    confidence: None,
                    timing_precision: Some(precision),
                    attribution: Some(attribution),
                });
            }
        }
        renumber_speakers(&mut segments);
        let elapsed = started.elapsed().as_secs_f64();
        log::info!(
            "speech: transcription track done track={} engine={} duration={duration:.2}s speech={:.2}s elapsed={elapsed:.2}s rtfx={:.1}x segments={}",
            track_name(plan.source),
            self.display_name(),
            plan.speech,
            if elapsed > 0.0 {
                duration / elapsed
            } else {
                0.0
            },
            segments.len()
        );
        Ok(Transcript {
            segments,
            engine: self.display_name().to_string(),
            ..Default::default()
        })
    }

    fn segments_of(
        &self,
        decoded: &Decoded,
        span: Span,
    ) -> Vec<(f64, f64, String, TimingPrecision)> {
        let text = normalized_text(&decoded.text);
        if text.is_empty() {
            return Vec::new();
        }
        if let Some(rows) = word_rows(decoded, span) {
            return rows;
        }
        if let Some(rows) = token_rows(decoded, span)
            && rows.len() > 1
        {
            return rows;
        }
        vec![(span.start, span.end, text, span.precision)]
    }

    pub fn transcribe_dictation(
        &self,
        samples_16k: &[f32],
        language: Option<&str>,
    ) -> Result<String> {
        self.transcribe_dictation_with_prompt(samples_16k, language, None)
    }

    pub fn transcribe_dictation_cancellable(
        &self,
        samples_16k: &[f32],
        language: Option<&str>,
        cancel: &AtomicBool,
    ) -> Result<String> {
        self.transcribe_dictation_with_prompt_cancellable(samples_16k, language, None, cancel)
    }

    pub fn transcribe_dictation_with_prompt(
        &self,
        samples_16k: &[f32],
        language: Option<&str>,
        prompt: Option<&str>,
    ) -> Result<String> {
        Ok(self
            .transcribe_dictation_with_prompt_outcome(samples_16k, language, prompt)?
            .text)
    }

    pub fn transcribe_dictation_with_prompt_cancellable(
        &self,
        samples_16k: &[f32],
        language: Option<&str>,
        prompt: Option<&str>,
        cancel: &AtomicBool,
    ) -> Result<String> {
        Ok(self
            .transcribe_dictation_with_prompt_outcome_cancellable(
                samples_16k,
                language,
                prompt,
                cancel,
            )?
            .text)
    }

    pub fn transcribe_dictation_with_prompt_outcome(
        &self,
        samples_16k: &[f32],
        language: Option<&str>,
        prompt: Option<&str>,
    ) -> Result<DictationTranscription> {
        self.transcribe_dictation_with_prompt_outcome_cancellable(
            samples_16k,
            language,
            prompt,
            &AtomicBool::new(false),
        )
    }

    pub fn transcribe_dictation_with_prompt_outcome_cancellable(
        &self,
        samples_16k: &[f32],
        language: Option<&str>,
        prompt: Option<&str>,
        cancel: &AtomicBool,
    ) -> Result<DictationTranscription> {
        check_cancelled(cancel)?;
        self.check_language(language)?;
        if (samples_16k.len() as f64) < MIN_AUDIO_SECONDS * SAMPLE_RATE as f64 {
            return Err(SpeechError::TooShort.into());
        }
        let spans = self.vad.speech(samples_16k)?;
        let speech = speech_seconds(&spans);
        if speech < MIN_SPEECH_SECONDS {
            return Err(SpeechError::NoSpeech.into());
        }
        let windows = merge_spans(&spans, 2.0, self.max_span());
        let requested_language = self.language(language);
        let detected_language = if requested_language.is_none() {
            self.detect_track_language(samples_16k, &spans)?
        } else {
            None
        };
        let language = requested_language.or(detected_language.as_deref());
        let decode = |vocabulary: &Vocabulary, echo: Option<&PromptEcho>| -> Result<String> {
            let mut texts = Vec::new();
            for window in &windows {
                check_cancelled(cancel)?;
                let text = normalized_text(
                    &self
                        .decode(
                            window.samples(samples_16k),
                            language,
                            vocabulary,
                            false,
                            cancel,
                        )?
                        .text,
                );
                if !text.is_empty() && !echo.is_some_and(|e| e.matches(&text)) {
                    texts.push(text);
                }
            }
            Ok(join_texts(texts.iter().map(String::as_str)))
        };
        let vocabulary = self.vocabulary(prompt);
        let echo = self.prompt_echo(prompt);
        let mut used_prompt = !vocabulary.is_empty();
        let mut text = decode(&vocabulary, echo.as_ref())?;
        if text.is_empty() && speech >= 1.0 && !vocabulary.is_empty() {
            used_prompt = false;
            text = decode(&Vocabulary::default(), None)?;
        }
        if text.is_empty() {
            return Err(SpeechError::NoSpeech.into());
        }
        Ok(DictationTranscription { text, used_prompt })
    }
}

fn check_cancelled(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(SpeechError::Cancelled.into())
    } else {
        Ok(())
    }
}

fn load_voice_extractor(paths: &LibraryPaths, threads: usize) -> Result<VoiceExtractor> {
    let [_, embedding] = models::diarization_models() else {
        anyhow::bail!("no voice model");
    };
    if !models::is_installed(paths, embedding) {
        anyhow::bail!("the voice model is not installed");
    }
    VoiceExtractor::load(
        &models::model_file(paths, embedding, embedding.files[0]),
        threads,
    )
}

pub fn analyze_call_voices(
    paths: &LibraryPaths,
    track: &Path,
    transcript: &Transcript,
    threads: usize,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<VoiceSample>> {
    let [segmentation, embedding] = models::diarization_models() else {
        anyhow::bail!("no voice model");
    };
    anyhow::ensure!(
        models::is_installed(paths, segmentation) && models::is_installed(paths, embedding),
        "the voice model is not installed"
    );
    let threads = effective_threads(threads);
    let samples = read_track(track, Heard::default(), None)?;
    let diarizer = Diarizer::load(
        &models::model_file(paths, segmentation, segmentation.files[0]),
        &models::model_file(paths, embedding, embedding.files[0]),
        threads,
        CLUSTER_THRESHOLD,
    )?;
    if cancelled() {
        return Err(SpeechError::Cancelled.into());
    }
    let turns = diarizer.turns(&samples)?;
    let extractor = load_voice_extractor(paths, threads)?;
    let raw = voice_samples(
        &extractor,
        &samples,
        &turns,
        AttributionSource::System,
        cancelled,
    );
    if cancelled() {
        return Err(SpeechError::Cancelled.into());
    }
    Ok(label_samples(&raw, transcript, AttributionSource::System))
}

fn effective_threads(requested: usize) -> usize {
    let cap = if cfg!(target_os = "windows") { 4 } else { 8 };
    requested.clamp(1, cap)
}

#[derive(Clone, Copy, Default)]
struct Heard<'a> {
    gate: Option<&'a BleedGate>,
    cleaned: Option<&'a [f32]>,
}

impl<'a> Heard<'a> {
    fn of(
        source: AttributionSource,
        gate: Option<&'a BleedGate>,
        cleaned: Option<&'a [f32]>,
    ) -> Self {
        if source == AttributionSource::Microphone {
            Self { gate, cleaned }
        } else {
            Self::default()
        }
    }
}

fn read_track(
    path: &Path,
    heard: Heard<'_>,
    content_range: Option<(f64, f64)>,
) -> Result<Vec<f32>> {
    let mut samples = match heard.cleaned {
        Some(samples) => samples.to_vec(),
        None => lokalbot_audio::read_mono_16k(path)
            .with_context(|| format!("could not read {}", path.display()))?,
    };
    if let Some(gate) = heard.gate {
        gate.apply(&mut samples);
    }
    if let Some(range) = content_range {
        limit_to_range(&mut samples, range);
    }
    Ok(samples)
}

fn limit_to_range(samples: &mut Vec<f32>, (start, end): (f64, f64)) {
    if !(start.is_finite() && end.is_finite() && start >= 0.0 && end > start) {
        return;
    }
    let at = |seconds: f64| ((seconds * SAMPLE_RATE as f64).round() as usize).min(samples.len());
    let (first, last) = (at(start), at(end));
    samples.truncate(last);
    samples[..first].fill(0.0);
}

fn detect_bleed(mic: &Path, system: &Path) -> Option<BleedGate> {
    let mic_envelope = envelope(&lokalbot_audio::read_mono_16k(mic).ok()?);
    let system_envelope = envelope(&lokalbot_audio::read_mono_16k(system).ok()?);
    let gate = BleedGate::from_envelopes(&mic_envelope, &system_envelope)?;
    log::info!(
        "speech: speaker bleed delay={}ms level={:.1}dB gated={:.1}s of microphone audio",
        gate.delay_ms,
        gate.gain_db,
        gate.gated_seconds()
    );
    Some(gate)
}

fn track_name(source: AttributionSource) -> &'static str {
    match source {
        AttributionSource::Microphone => "mic",
        _ => "system",
    }
}

fn distinct_speakers(turns: &[Turn]) -> usize {
    let mut ids: Vec<i32> = turns.iter().map(|t| t.speaker).collect();
    ids.sort_unstable();
    ids.dedup();
    ids.len()
}

fn merge_spans(spans: &[Span], max_gap: f64, max_length: f64) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    for span in spans {
        match out.last_mut() {
            Some(last)
                if span.start - last.end <= max_gap && span.end - last.start <= max_length =>
            {
                last.end = span.end
            }
            _ => out.push(*span),
        }
    }
    split(&out, max_length)
}

fn pieces(spans: &[Span], track_regions: Option<&[Region]>, max: f64) -> Vec<Piece> {
    let Some(track_regions) = track_regions else {
        return split(spans, max)
            .into_iter()
            .map(|span| Piece { span, region: None })
            .collect();
    };
    let unlabelled =
        |index: usize| track_regions[index].attribution.method == AttributionMethod::Track;
    let mut out = Vec::new();
    for span in spans {
        let mut parts: Vec<(f64, f64, usize)> = Vec::new();
        for (index, region) in track_regions.iter().enumerate() {
            let start = span.start.max(region.start);
            let end = span.end.min(region.end);
            if end > start {
                parts.push((start, end, index));
            }
        }
        if parts.iter().any(|p| !unlabelled(p.2)) {
            let mut i = 0;
            while i < parts.len() {
                if !unlabelled(parts[i].2) {
                    i += 1;
                    continue;
                }
                let target = if i > 0 && !unlabelled(parts[i - 1].2) {
                    i - 1
                } else {
                    i + 1
                };
                if target == i + 1 && (target >= parts.len() || unlabelled(parts[target].2)) {
                    i += 1;
                    continue;
                }
                let (start, end) = (
                    parts[i].0.min(parts[target].0),
                    parts[i].1.max(parts[target].1),
                );
                parts[target].0 = start;
                parts[target].1 = end;
                parts.remove(i);
                i = i.saturating_sub(1);
            }
        }
        parts.dedup_by(|next, previous| {
            if track_regions[next.2].speaker == track_regions[previous.2].speaker
                && track_regions[next.2].attribution == track_regions[previous.2].attribution
            {
                previous.1 = next.1;
                true
            } else {
                false
            }
        });
        let mut i = 0;
        while parts.len() > 1 && i < parts.len() {
            if parts[i].1 - parts[i].0 >= MIN_PIECE_SECONDS {
                i += 1;
                continue;
            }
            let previous = (i > 0).then(|| parts[i - 1].1 - parts[i - 1].0);
            let next = parts.get(i + 1).map(|p| p.1 - p.0);
            let into_previous = match (previous, next) {
                (Some(p), Some(n)) => p >= n,
                (Some(_), None) => true,
                _ => false,
            };
            if into_previous {
                parts[i - 1].1 = parts[i].1;
            } else {
                parts[i + 1].0 = parts[i].0;
            }
            parts.remove(i);
        }
        for (start, end, region) in parts {
            for piece in split(
                &[Span {
                    start,
                    end,
                    precision: span.precision,
                }],
                max,
            ) {
                out.push(Piece {
                    span: piece,
                    region: Some(region),
                });
            }
        }
    }
    out
}

fn word_timed_clips(
    pieces: &[Piece],
    uploaded: &[Decoded],
    echo: Option<&PromptEcho>,
) -> Vec<AlignedSegment> {
    pieces
        .iter()
        .zip(uploaded)
        .filter_map(|(piece, decoded)| {
            let text = normalized_text(&decoded.text);
            if text.is_empty() || echo.is_some_and(|echo| echo.matches(&text)) {
                return None;
            }
            let (start, end) = (piece.span.start, piece.span.end);
            Some(AlignedSegment {
                start,
                end,
                text,
                precision: piece.span.precision,
                words: decoded
                    .words
                    .iter()
                    .map(|word| TimedWord {
                        text: word.text.clone(),
                        start: end.min(start + word.start),
                        end: end.min(start + word.end),
                    })
                    .collect(),
            })
        })
        .collect()
}

fn word_rows(decoded: &Decoded, span: Span) -> Option<Vec<(f64, f64, String, TimingPrecision)>> {
    if decoded.words.is_empty() {
        return None;
    }
    let starts = crate::attribution::word_starts(&decoded.words, &decoded.text);
    let mut rows = Vec::new();
    let mut fallback_text = String::new();
    let mut row_first: Option<usize> = None;
    let mut row_start: Option<f64> = None;
    let mut last_end = span.start;
    let slice_text = |first: usize, next: Option<usize>| -> Option<&str> {
        let starts = starts.as_ref()?;
        let from = if first == 0 { 0 } else { starts[first] };
        let to = next.map_or(decoded.text.len(), |idx| starts[idx]);
        decoded.text.get(from..to)
    };
    for (idx, word) in decoded.words.iter().enumerate() {
        let start = (span.start + word.start).clamp(span.start, span.end);
        let end = (span.start + word.end).clamp(start, span.end);
        let gap = row_start.is_some() && start - last_end > 1.0;
        let current = row_first
            .and_then(|first| slice_text(first, Some(idx)))
            .unwrap_or(&fallback_text);
        let sentence_end = current.chars().count() >= 200
            && current
                .trim_end()
                .ends_with(['.', '?', '!', '。', '？', '！']);
        if (gap || sentence_end) && !current.trim().is_empty() {
            let row_text = row_first
                .and_then(|first| slice_text(first, Some(idx)).map(str::to_string))
                .unwrap_or_else(|| std::mem::take(&mut fallback_text));
            fallback_text.clear();
            rows.push((
                row_start.unwrap_or(span.start),
                last_end.max(row_start.unwrap_or(span.start)),
                row_text,
            ));
            row_start = None;
            row_first = None;
        }
        if row_start.is_none() {
            row_start = Some(start);
            row_first = Some(idx);
        }
        if starts.is_none() {
            if !fallback_text.is_empty() {
                fallback_text.push(' ');
            }
            fallback_text.push_str(word.text.trim());
        }
        last_end = end.max(last_end);
    }
    if let Some(first) = row_first {
        let row_text = slice_text(first, None)
            .map(str::to_string)
            .unwrap_or(fallback_text);
        if !row_text.trim().is_empty() {
            rows.push((
                row_start.unwrap_or(span.start),
                last_end.max(row_start.unwrap_or(span.start)),
                row_text,
            ));
        }
    }
    let rows: Vec<_> = rows
        .into_iter()
        .filter_map(|(start, end, text)| {
            let text = normalized_text(&text);
            let end = if end > start {
                end
            } else {
                span.end.min(start + 0.01)
            };
            (!text.is_empty() && end > start).then_some((start, end, text, TimingPrecision::Token))
        })
        .collect();
    (!rows.is_empty()).then_some(rows)
}

fn token_rows(decoded: &Decoded, span: Span) -> Option<Vec<(f64, f64, String, TimingPrecision)>> {
    if decoded.tokens.is_empty() || decoded.tokens.len() != decoded.timestamps.len() {
        return None;
    }
    let spelled: String = decoded.tokens.iter().map(|t| t.replace('▁', " ")).collect();
    let squash = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    if squash(&spelled) != squash(&decoded.text) {
        return None;
    }
    let mut rows = Vec::new();
    let mut text = String::new();
    let mut row_start: Option<f64> = None;
    let mut last_time = 0.0f64;
    for (token, &stamp) in decoded.tokens.iter().zip(&decoded.timestamps) {
        let time = (span.start + stamp as f64).clamp(span.start, span.end);
        let piece = token.replace('▁', " ");
        let gap = row_start.is_some() && time - last_time > 1.0;
        let sentence_end = text.chars().count() >= 200
            && text.trim_end().ends_with(['.', '?', '!', '。', '？', '！']);
        if (gap || sentence_end) && !text.trim().is_empty() {
            rows.push((
                row_start.unwrap_or(span.start),
                time.max(last_time),
                std::mem::take(&mut text),
            ));
            row_start = None;
        }
        if row_start.is_none() && !piece.trim().is_empty() {
            row_start = Some(time);
        }
        text.push_str(&piece);
        last_time = time;
    }
    if !text.trim().is_empty() {
        rows.push((row_start.unwrap_or(span.start), span.end, text));
    }
    let rows: Vec<_> = rows
        .into_iter()
        .filter_map(|(start, end, text)| {
            let text = normalized_text(&text);
            (!text.is_empty() && end > start).then_some((start, end, text, TimingPrecision::Token))
        })
        .collect();
    (!rows.is_empty()).then_some(rows)
}

#[cfg(test)]
mod server_tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn a_servers_words_move_onto_the_track_timeline_and_stay_inside_their_clip() {
        let span = |start: f64, end: f64| Span {
            start,
            end,
            precision: TimingPrecision::Span,
        };
        let pieces = [
            Piece {
                span: span(10.0, 12.0),
                region: None,
            },
            Piece {
                span: span(20.0, 21.0),
                region: None,
            },
            Piece {
                span: span(30.0, 31.0),
                region: None,
            },
        ];
        let timed = |text: &str, start: f64, end: f64| TimedWord {
            text: text.into(),
            start,
            end,
        };
        let uploaded = [
            Decoded {
                text: "Hello there".into(),
                words: vec![timed("Hello", 0.5, 1.0), timed("there", 1.5, 9.0)],
                ..Default::default()
            },
            Decoded::default(),
            Decoded {
                text: "Plain".into(),
                ..Default::default()
            },
        ];
        let clips = word_timed_clips(&pieces, &uploaded, None);
        assert_eq!(clips.len(), 2);
        assert_eq!(clips[0].words[0].start, 10.5);
        assert_eq!(clips[0].words[1].end, 12.0);
        assert_eq!(clips[1].text, "Plain");
        assert!(clips[1].words.is_empty());
    }

    type Seen = (usize, Option<String>, Option<String>);

    struct FakeServer {
        reply: String,
        fail: bool,
        calls: AtomicUsize,
        running: AtomicUsize,
        most_at_once: AtomicUsize,
        seen: Mutex<Vec<Seen>>,
    }

    impl FakeServer {
        fn new(reply: &str, fail: bool) -> Arc<Self> {
            Arc::new(Self {
                reply: reply.to_string(),
                fail,
                calls: AtomicUsize::new(0),
                running: AtomicUsize::new(0),
                most_at_once: AtomicUsize::new(0),
                seen: Mutex::new(Vec::new()),
            })
        }
    }

    impl SpeechServer for FakeServer {
        fn transcribe(
            &self,
            samples: &[f32],
            language: Option<&str>,
            prompt: Option<&str>,
            _cancel: &AtomicBool,
        ) -> Result<String> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            let running = self.running.fetch_add(1, Ordering::Relaxed) + 1;
            self.most_at_once.fetch_max(running, Ordering::Relaxed);
            self.seen.lock().push((
                samples.len(),
                language.map(str::to_string),
                prompt.map(str::to_string),
            ));
            std::thread::sleep(std::time::Duration::from_millis(20));
            self.running.fetch_sub(1, Ordering::Relaxed);
            if self.fail {
                Err(anyhow!("server refused"))
            } else {
                Ok(self.reply.clone())
            }
        }
    }

    fn speech_with_pauses(bursts: usize) -> Vec<f32> {
        let rate = SAMPLE_RATE;
        let mut samples = Vec::new();
        for _ in 0..bursts {
            samples.extend((0..2 * rate).map(|i| {
                0.4 * (2.0 * std::f32::consts::PI * 220.0 * i as f32 / rate as f32).sin()
            }));
            samples.extend(std::iter::repeat_n(0.0, 3 * rate));
        }
        samples
    }

    fn transcriber(dir: &tempfile::TempDir, server: Arc<FakeServer>) -> Transcriber {
        Transcriber::with_server(
            &LibraryPaths::new(dir.path()),
            2,
            "whisper-1 (remote https://x.example)".to_string(),
            server,
        )
    }

    struct TimingServer {
        times_words: bool,
        clips: Mutex<Vec<usize>>,
    }

    impl SpeechServer for TimingServer {
        fn transcribe(
            &self,
            samples: &[f32],
            _language: Option<&str>,
            _prompt: Option<&str>,
            _cancel: &AtomicBool,
        ) -> Result<String> {
            self.clips.lock().push(samples.len());
            Ok("First second".to_string())
        }

        fn provides_word_timings(&self) -> bool {
            self.times_words
        }

        fn transcribe_timed(
            &self,
            samples: &[f32],
            _language: Option<&str>,
            _prompt: Option<&str>,
            _cancel: &AtomicBool,
        ) -> Result<WindowTranscription> {
            self.clips.lock().push(samples.len());
            let seconds = samples.len() as f64 / SAMPLE_RATE as f64;
            let word = |text: &str, start: f64, end: f64| TimedWord {
                text: text.to_string(),
                start,
                end,
            };
            Ok(WindowTranscription {
                text: "First second".to_string(),
                words: vec![
                    word("First", 0.1, seconds / 2.0 - 0.2),
                    word("second", seconds / 2.0 + 0.2, seconds - 0.1),
                ],
            })
        }
    }

    fn traded_turns(server: Arc<TimingServer>, dir: &tempfile::TempDir) -> Transcript {
        let wav = dir.path().join("system.wav");
        let samples = vec![0.0f32; 20 * SAMPLE_RATE];
        lokalbot_audio::write_wav_16k(&wav, &samples).unwrap();
        let turns = vec![
            Turn {
                start: 0.0,
                end: 5.0,
                speaker: 0,
            },
            Turn {
                start: 5.0,
                end: 10.0,
                speaker: 1,
            },
        ];
        let span = Span {
            start: 0.0,
            end: 10.0,
            precision: TimingPrecision::Span,
        };
        let plan = TrackPlan {
            source: AttributionSource::System,
            path: wav,
            spans: vec![span],
            regions: Some(regions(20.0, &turns, AttributionSource::System, false)),
            diarized: turns,
            speech: 10.0,
            turns: Vec::new(),
            samples: Vec::new(),
        };
        Transcriber::with_server(
            &LibraryPaths::new(dir.path()),
            2,
            "server".to_string(),
            server,
        )
        .decode_track(
            &plan,
            None,
            &Vocabulary::default(),
            &TranscribeOptions::default(),
            Heard::default(),
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap()
    }

    #[test]
    fn a_server_that_times_words_hears_turns_together_and_splits_them_by_word() {
        let dir = tempfile::tempdir().unwrap();
        let server = Arc::new(TimingServer {
            times_words: true,
            clips: Mutex::new(Vec::new()),
        });
        let transcript = traded_turns(server.clone(), &dir);
        assert_eq!(*server.clips.lock(), [10 * SAMPLE_RATE]);
        let rows: Vec<(&str, &str)> = transcript
            .segments
            .iter()
            .map(|s| (s.speaker.as_str(), s.text.as_str()))
            .collect();
        assert_eq!(rows, [("them 1", "First"), ("them 2", "second")]);
        assert!(
            transcript
                .segments
                .iter()
                .all(|s| s.timing_precision == Some(TimingPrecision::Token))
        );
        assert_eq!(transcript.segments[0].end, 5.0);
        assert_eq!(transcript.segments[1].start, 5.0);
    }

    #[test]
    fn a_server_that_doesnt_time_words_keeps_clips_cut_at_speaker_turns() {
        let dir = tempfile::tempdir().unwrap();
        let server = Arc::new(TimingServer {
            times_words: false,
            clips: Mutex::new(Vec::new()),
        });
        let transcript = traded_turns(server.clone(), &dir);
        let mut clips = server.clips.lock().clone();
        clips.sort_unstable();
        assert_eq!(clips, [5 * SAMPLE_RATE, 5 * SAMPLE_RATE]);
        assert_eq!(transcript.segments.len(), 2);
        assert_eq!(transcript.segments[0].speaker, "them 1");
        assert_eq!(transcript.segments[1].speaker, "them 2");
        assert_eq!(
            transcript.segments[0].timing_precision,
            Some(TimingPrecision::Span)
        );
    }

    #[test]
    fn a_meeting_goes_to_the_server_three_clips_at_a_time() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("system.wav");
        lokalbot_audio::write_wav_16k(&wav, &speech_with_pauses(7)).unwrap();
        let server = FakeServer::new("Hello there", false);
        let transcript = transcriber(&dir, server.clone())
            .transcribe_meeting(
                None,
                Some(&wav),
                &TranscribeOptions {
                    language: Some("de".to_string()),
                    vocabulary_prompt: Some("  Kubernetes, Ana \n".to_string()),
                    ..Default::default()
                },
                &mut |_| {},
            )
            .unwrap();
        assert_eq!(transcript.engine, "whisper-1 (remote https://x.example)");
        assert_eq!(server.calls.load(Ordering::Relaxed), 7);
        assert!(server.most_at_once.load(Ordering::Relaxed) <= SERVER_UPLOADS);
        assert_eq!(transcript.segments.len(), 7);
        assert!(
            transcript
                .segments
                .windows(2)
                .all(|pair| pair[0].start < pair[1].start)
        );
        assert!(transcript.segments.iter().all(|s| s.text == "Hello there"));
        for (samples, language, prompt) in server.seen.lock().iter() {
            assert!(*samples <= 15 * SAMPLE_RATE);
            assert_eq!(language.as_deref(), Some("de"));
            assert_eq!(prompt.as_deref(), Some("Kubernetes, Ana"));
        }
    }

    #[test]
    fn a_failed_clip_fails_the_track_and_stops_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("system.wav");
        lokalbot_audio::write_wav_16k(&wav, &speech_with_pauses(20)).unwrap();
        let server = FakeServer::new("", true);
        let error = transcriber(&dir, server.clone())
            .transcribe_meeting(None, Some(&wav), &TranscribeOptions::default(), &mut |_| {})
            .unwrap_err();
        assert_eq!(error.to_string(), "server refused");
        assert!(server.calls.load(Ordering::Relaxed) <= SERVER_UPLOADS);
    }

    #[test]
    fn replies_that_only_repeat_the_vocabulary_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let server = FakeServer::new("Kubernetes, Ana.", false);
        let segments = transcriber(&dir, server.clone())
            .transcribe_samples(&speech_with_pauses(1), None, Some("Kubernetes, Ana."))
            .unwrap();
        assert_eq!(server.calls.load(Ordering::Relaxed), 1);
        assert!(segments.is_empty());
    }

    #[test]
    fn dictation_retries_without_the_vocabulary() {
        let dir = tempfile::tempdir().unwrap();
        let server = FakeServer::new("Kubernetes, Ana.", false);
        let retried = transcriber(&dir, server.clone())
            .transcribe_dictation_with_prompt_outcome(
                &speech_with_pauses(1),
                Some("en"),
                Some("Kubernetes, Ana."),
            )
            .unwrap();
        assert_eq!(retried.text, "Kubernetes, Ana.");
        assert!(!retried.used_prompt);
        let seen = server.seen.lock();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0].2.as_deref(), Some("Kubernetes, Ana."));
        assert_eq!(seen[1].2, None);
        drop(seen);

        let prompted_server = FakeServer::new("Send it to Nadja.", false);
        let prompted = transcriber(&dir, prompted_server)
            .transcribe_dictation_with_prompt_outcome(
                &speech_with_pauses(1),
                Some("en"),
                Some("Nadja"),
            )
            .unwrap();
        assert_eq!(prompted.text, "Send it to Nadja.");
        assert!(prompted.used_prompt);
    }

    #[test]
    fn a_server_may_be_told_ukrainian() {
        let dir = tempfile::tempdir().unwrap();
        let server = FakeServer::new("Привіт", false);
        let text = transcriber(&dir, server.clone())
            .transcribe_dictation_with_prompt(&speech_with_pauses(1), Some("uk"), None)
            .unwrap();
        assert_eq!(text, "Привіт");
        assert_eq!(server.seen.lock()[0].1.as_deref(), Some("uk"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_range_silences_before_and_drops_after() {
        let mut samples = vec![1.0_f32; SAMPLE_RATE * 10];
        limit_to_range(&mut samples, (2.0, 7.5));
        assert_eq!(samples.len(), SAMPLE_RATE * 15 / 2);
        let start = SAMPLE_RATE * 2;
        assert!(samples[..start].iter().all(|s| *s == 0.0));
        assert!(samples[start..].iter().all(|s| *s == 1.0));

        let mut untouched = vec![1.0_f32; 100];
        limit_to_range(&mut untouched, (5.0, 1.0));
        limit_to_range(&mut untouched, (f64::NAN, 1.0));
        assert_eq!(untouched, vec![1.0_f32; 100]);
    }
    use lokalbot_core::SpeakerAttribution;

    fn span(start: f64, end: f64) -> Span {
        Span {
            start,
            end,
            precision: TimingPrecision::Span,
        }
    }

    fn region(start: f64, end: f64, speaker: &str) -> Region {
        let method = match speaker {
            "them" => AttributionMethod::Track,
            "them unclear" => AttributionMethod::OverlappingSpeech,
            _ => AttributionMethod::Diarization,
        };
        Region {
            start,
            end,
            speaker: speaker.into(),
            attribution: SpeakerAttribution {
                method,
                ..SpeakerAttribution::system_other()
            },
        }
    }

    #[test]
    fn spans_are_cut_at_speaker_changes_without_slivers() {
        let regions = [
            region(0.0, 4.0, "them 1"),
            region(4.0, 4.2, "them unclear"),
            region(4.2, 10.0, "them 2"),
        ];
        let cut = pieces(&[span(1.0, 9.0)], Some(&regions), 15.0);
        let got: Vec<(f64, f64, Option<usize>)> = cut
            .iter()
            .map(|p| (p.span.start, p.span.end, p.region))
            .collect();
        assert_eq!(got.len(), 2);
        assert_eq!((got[0].0, got[0].2), (1.0, Some(0)));
        assert!((got[0].1 - 4.0).abs() < 1e-9);
        assert!(
            (got[1].0 - 4.0).abs() < 1e-9 && got[1].1 == 9.0 && got[1].2 == Some(2),
            "{got:?}"
        );
    }

    #[test]
    fn padding_outside_turns_joins_the_voice() {
        let regions = [
            region(0.0, 1.2, "them"),
            region(1.2, 5.0, "them 1"),
            region(5.0, 6.0, "them"),
            region(6.0, 9.0, "them 2"),
        ];
        let cut = pieces(&[span(1.0, 5.6), span(5.8, 9.0)], Some(&regions), 15.0);
        let got: Vec<(f64, f64, Option<usize>)> = cut
            .iter()
            .map(|p| (p.span.start, p.span.end, p.region))
            .collect();
        assert_eq!(got, vec![(1.0, 5.6, Some(1)), (5.8, 9.0, Some(3))]);
        let alone = pieces(&[span(5.1, 5.9)], Some(&regions), 15.0);
        assert_eq!(alone.len(), 1);
        assert_eq!(alone[0].region, Some(2));
    }

    #[test]
    fn dictation_windows_join_short_pauses() {
        let merged = merge_spans(
            &[span(0.2, 2.0), span(3.0, 5.0), span(9.0, 10.0)],
            2.0,
            15.0,
        );
        assert_eq!(
            merged.iter().map(|s| (s.start, s.end)).collect::<Vec<_>>(),
            vec![(0.2, 5.0), (9.0, 10.0)]
        );
    }

    #[test]
    fn token_rows_split_on_long_pauses() {
        let decoded = Decoded {
            text: "Hello there. How are you?".into(),
            tokens: vec![
                "▁Hello".into(),
                "▁there.".into(),
                "▁How".into(),
                "▁are".into(),
                "▁you?".into(),
            ],
            timestamps: vec![0.0, 0.4, 2.0, 2.2, 2.4],
            words: Vec::new(),
        };
        let rows = token_rows(&decoded, span(10.0, 13.0)).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].2, "Hello there.");
        assert!((rows[0].0 - 10.0).abs() < 1e-9);
        assert_eq!(rows[1].2, "How are you?");
        assert!((rows[1].0 - 12.0).abs() < 1e-6 && rows[1].1 == 13.0);
        let mismatched = Decoded {
            text: "Different".into(),
            ..decoded
        };
        assert!(token_rows(&mismatched, span(0.0, 3.0)).is_none());
    }

    struct CaptureCall {
        samples: usize,
        language: Option<String>,
        prompt: Option<String>,
    }

    struct CaptureServer {
        seen: Mutex<Vec<CaptureCall>>,
    }

    impl SpeechServer for CaptureServer {
        fn transcribe(
            &self,
            samples: &[f32],
            language: Option<&str>,
            prompt: Option<&str>,
            _cancel: &AtomicBool,
        ) -> Result<String> {
            self.seen.lock().push(CaptureCall {
                samples: samples.len(),
                language: language.map(str::to_string),
                prompt: prompt.map(str::to_string),
            });
            Ok("hello world".into())
        }
    }

    #[test]
    fn local_server_transcriber_enforces_qwen_language_windows_and_padding() {
        let root = tempfile::tempdir().unwrap();
        let paths = LibraryPaths::new(root.path());
        let model = models::find(models::DEFAULT_TRANSCRIPTION_MODEL).unwrap();
        let server = Arc::new(CaptureServer {
            seen: Mutex::new(Vec::new()),
        });
        let transcriber = Transcriber::with_local_server(&paths, 1, model, server.clone(), 3);
        assert_eq!(transcriber.display_name(), "Qwen3-ASR 1.7B (LokalBot v5)");
        assert_eq!(transcriber.max_span(), 30.0);
        assert!(transcriber.check_language(Some("sr")).is_ok());
        let uk = transcriber.check_language(Some("uk")).unwrap_err();
        assert!(uk.to_string().contains("Qwen3-ASR 1.7B (LokalBot v5)"));
        let vocab = transcriber.vocabulary(Some("  Mila Novak, Orion  "));
        let decoded = transcriber
            .decode(
                &[0.1; 11],
                Some("sr"),
                &vocab,
                false,
                &AtomicBool::new(false),
            )
            .unwrap();
        assert_eq!(decoded.text, "hello world");
        let seen = server.seen.lock();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].samples, LOCAL_SERVER_MINIMUM_SAMPLES);
        assert_eq!(seen[0].language.as_deref(), Some("sr"));
        assert_eq!(seen[0].prompt.as_deref(), Some("Mila Novak, Orion"));
    }

    struct FailingServer {
        seen_samples: Mutex<Vec<usize>>,
    }

    impl SpeechServer for FailingServer {
        fn transcribe(
            &self,
            samples: &[f32],
            _language: Option<&str>,
            _prompt: Option<&str>,
            _cancel: &AtomicBool,
        ) -> Result<String> {
            self.seen_samples.lock().push(samples.len());
            anyhow::bail!("llama-server unavailable")
        }
    }

    #[test]
    fn local_server_propagates_errors_on_short_spans_for_gpu_and_cpu() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("system.wav");
        let mut short_speech: Vec<f32> = (0..(SAMPLE_RATE * 11 / 20))
            .map(|i| {
                0.4 * (2.0 * std::f32::consts::PI * 220.0 * i as f32 / SAMPLE_RATE as f32).sin()
            })
            .collect();
        short_speech.extend(std::iter::repeat_n(0.0, SAMPLE_RATE));
        lokalbot_audio::write_wav_16k(&wav, &short_speech).unwrap();
        let paths = LibraryPaths::new(dir.path());
        let model = models::find(models::DEFAULT_TRANSCRIPTION_MODEL).unwrap();
        for workers in [3usize, 1usize] {
            let server = Arc::new(FailingServer {
                seen_samples: Mutex::new(Vec::new()),
            });
            let transcriber =
                Transcriber::with_local_server(&paths, 1, model, server.clone(), workers);
            let error = transcriber
                .transcribe_meeting(None, Some(&wav), &TranscribeOptions::default(), &mut |_| {})
                .unwrap_err();
            assert_eq!(
                error.to_string(),
                "llama-server unavailable",
                "workers={workers}"
            );
            let seen = server.seen_samples.lock();
            assert_eq!(seen.len(), 1, "workers={workers}");
            assert!(
                seen[0] < SAMPLE_RATE,
                "expected a <1.0s span, got {} samples (workers={workers})",
                seen[0]
            );
        }
    }

    #[test]
    fn per_request_cancellation_is_isolated_across_concurrent_jobs() {
        struct GatedServer {
            entered: std::sync::mpsc::Sender<()>,
            release: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
        }

        impl SpeechServer for GatedServer {
            fn transcribe(
                &self,
                _samples: &[f32],
                _language: Option<&str>,
                prompt: Option<&str>,
                cancel: &AtomicBool,
            ) -> Result<String> {
                if prompt == Some("job-a") {
                    let _ = self.entered.send(());
                    if let Some(rx) = self.release.lock().take() {
                        let _ = rx.recv();
                    }
                    if cancel.load(Ordering::Relaxed) {
                        return Err(SpeechError::Cancelled.into());
                    }
                    return Ok("job-a done".into());
                }
                if cancel.load(Ordering::Relaxed) {
                    return Err(SpeechError::Cancelled.into());
                }
                Ok("job-b done".into())
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let paths = LibraryPaths::new(dir.path());
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let server = Arc::new(GatedServer {
            entered: entered_tx,
            release: Mutex::new(Some(release_rx)),
        });
        let transcriber = Arc::new(Transcriber::with_server(
            &paths,
            1,
            "test-server".into(),
            server,
        ));
        let mut speech: Vec<f32> = (0..SAMPLE_RATE)
            .map(|i| {
                0.4 * (2.0 * std::f32::consts::PI * 220.0 * i as f32 / SAMPLE_RATE as f32).sin()
            })
            .collect();
        speech.extend(std::iter::repeat_n(0.0, SAMPLE_RATE));

        let cancel_a = Arc::new(AtomicBool::new(false));
        let cancel_b = Arc::new(AtomicBool::new(false));
        let t_a = Arc::clone(&transcriber);
        let c_a = Arc::clone(&cancel_a);
        let samples_a = speech.clone();
        let handle_a = std::thread::spawn(move || {
            t_a.transcribe_dictation_with_prompt_cancellable(&samples_a, None, Some("job-a"), &c_a)
        });
        entered_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("job-a entered server");

        cancel_a.store(true, Ordering::SeqCst);
        let res_b = transcriber
            .transcribe_dictation_with_prompt_cancellable(&speech, None, Some("job-b"), &cancel_b)
            .unwrap();
        assert_eq!(res_b, "job-b done");

        release_tx.send(()).unwrap();
        let err_a = handle_a.join().unwrap().unwrap_err();
        assert!(matches!(
            err_a.downcast_ref::<SpeechError>(),
            Some(SpeechError::Cancelled)
        ));
    }

    #[test]
    fn word_rows_preserves_joined_cjk_text_from_decoded_output() {
        let joined = crate::tinyasr_engine::decoded_from_words(&[
            tinyasr::Word {
                text: "你".into(),
                start: 0.1,
                end: 0.3,
                join: false,
            },
            tinyasr::Word {
                text: "好".into(),
                start: 0.3,
                end: 0.5,
                join: true,
            },
            tinyasr::Word {
                text: "世界".into(),
                start: 0.5,
                end: 0.9,
                join: true,
            },
            tinyasr::Word {
                text: "！".into(),
                start: 0.9,
                end: 1.0,
                join: true,
            },
        ]);
        let span = Span {
            start: 10.0,
            end: 15.0,
            precision: TimingPrecision::Token,
        };
        let single = word_rows(&joined, span).unwrap();
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].2, "你好世界！");

        let split = crate::tinyasr_engine::decoded_from_words(&[
            tinyasr::Word {
                text: "你".into(),
                start: 0.1,
                end: 0.3,
                join: false,
            },
            tinyasr::Word {
                text: "好".into(),
                start: 0.3,
                end: 0.5,
                join: true,
            },
            tinyasr::Word {
                text: "世界！".into(),
                start: 2.0,
                end: 2.5,
                join: true,
            },
        ]);
        let rows = word_rows(&split, span).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].2, "你好");
        assert_eq!(rows[1].2, "世界！");
    }
}
