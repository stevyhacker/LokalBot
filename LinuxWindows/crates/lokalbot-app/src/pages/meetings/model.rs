use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, Local, NaiveDate, Utc};
use gpui_kit::SharedString;
use lokalbot_core::{
    ActionReference, ActionStatus, Decision, Library, Meeting, MeetingOutcomes,
    OutcomeSourceCitation, Transcript,
};

pub struct MeetingDoc {
    pub meeting: Meeting,
    pub folder: PathBuf,
    pub transcript: Option<Transcript>,
    pub summary: Option<String>,
    pub notes: String,
    pub outcomes: Option<MeetingOutcomes>,
    pub has_audio: bool,
    pub mic: Option<PathBuf>,
    pub system: Option<PathBuf>,
    pub peaks: Option<Arc<[f32]>>,
    pub actions: Vec<MeetingAction>,
    pub decisions: Vec<Decision>,
    pub questions: Vec<String>,
    pub has_projection: bool,
    pub recap: Vec<String>,
    pub summary_meta: Option<String>,
    pub summary_body: String,
    pub rows: Vec<TranscriptRow>,
    pub review: Vec<ReviewSpeaker>,
    pub identity: Option<lokalbot_core::voice::IdentityState>,
    pub speaker_notice: Option<String>,
    pub recognized: Vec<(String, lokalbot_core::voice::NameMatch)>,
    pub notes_need_refresh: bool,
    pub partial_progress: Option<SharedString>,
    pub previous_actions: Vec<MeetingAction>,
    pub previous_decisions: Vec<Decision>,
    pub previous_questions: Vec<String>,
    pub has_previous_projection: bool,
    pub speakers: super::presentation::SpeakerLists,
    pub stored_names: HashMap<String, String>,
    pub suggestions: Vec<lokalbot_core::calendar::SpeakerSuggestion>,
    pub invited: Vec<String>,
    pub recognized_before: HashSet<String>,
    pub unmatched_edits: Vec<(String, String)>,
    pub capture_needs_attention: bool,
    pub recovery_needs_attention: bool,
    pub additional_audio: f64,
    pub screen: lokalbot_core::meeting_screen::MeetingScreenContext,
}

impl MeetingDoc {
    pub fn shows_previous(&self) -> bool {
        !self.has_projection && self.has_previous_projection
    }

    pub fn shown_actions(&self) -> &[MeetingAction] {
        if self.shows_previous() {
            &self.previous_actions
        } else {
            &self.actions
        }
    }

    pub fn shown_decisions(&self) -> &[Decision] {
        if self.shows_previous() {
            &self.previous_decisions
        } else {
            &self.decisions
        }
    }

    pub fn shown_questions(&self) -> &[String] {
        if self.shows_previous() {
            &self.previous_questions
        } else {
            &self.questions
        }
    }

    pub fn has_summary_content(&self) -> bool {
        self.has_summary() || self.has_projection || self.has_previous_projection
    }

    pub fn unnamed(&self) -> impl Iterator<Item = &super::presentation::Speaker> {
        self.speakers.header.iter().filter(|s| s.needs_name)
    }

    pub fn has_summary(&self) -> bool {
        self.summary
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
    }

    pub fn has_transcript(&self) -> bool {
        self.transcript
            .as_ref()
            .is_some_and(|t| !t.segments.is_empty())
    }

    pub fn row_at(&self, seconds: f64) -> Option<usize> {
        self.rows
            .iter()
            .position(|row| seconds >= row.start && seconds < row.end.max(row.start + 0.5))
            .or_else(|| self.rows.iter().rposition(|row| row.start <= seconds))
    }
}

#[derive(Clone, Debug)]
pub struct MeetingAction {
    pub id: String,
    pub text: String,
    pub original_text: String,
    pub owner: Option<String>,
    pub owner_label: Option<String>,
    pub due: Option<String>,
    pub due_label: Option<String>,
    pub resolved_due_date: Option<NaiveDate>,
    pub status: ActionStatus,
    pub citation: Option<OutcomeSourceCitation>,
    pub is_for_user: bool,
}

#[derive(Clone, Debug)]
pub struct TranscriptRow {
    pub start: f64,
    pub end: f64,
    pub speaker: String,
    pub name: SharedString,
    pub color: usize,
    pub text: SharedString,
    pub begins_turn: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SpeakerSample {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

impl SpeakerSample {
    fn from_segment(segment: &lokalbot_core::Segment) -> Option<Self> {
        let (start, end) = (segment.start, segment.end);
        if !start.is_finite() || !end.is_finite() || start < 0. || end <= start {
            return None;
        }
        let text = Transcript::display_text(&segment.text);
        text.chars()
            .any(char::is_alphanumeric)
            .then_some(Self { start, end, text })
    }

    fn score(&self) -> (bool, f64, f64) {
        let words = self.text.split_whitespace().take(25).count();
        (
            words >= 3,
            words as f64 + (self.end - self.start).min(12.),
            -self.start,
        )
    }

    pub fn playback_range(&self, duration: f64) -> Option<(f64, f64)> {
        let end = self.end.min(self.start + 12.).min(duration);
        (end > self.start).then_some((self.start, end))
    }
}

#[derive(Clone, Debug)]
pub struct ReviewSpeaker {
    pub key: String,
    pub name: String,
    pub is_user: bool,
    pub is_named: bool,
    pub sample: Option<SpeakerSample>,
    pub speech_seconds: f64,
    pub action_count: usize,
}

#[derive(Default, Clone, Debug)]
pub struct Speakers {
    pub(super) order: Vec<String>,
    pub(super) unnamed: HashSet<String>,
    colors: HashMap<String, usize>,
    names: HashMap<String, String>,
    users: HashSet<String>,
    owner_users: HashSet<String>,
}

impl Speakers {
    pub fn new(transcript: Option<&Transcript>) -> Self {
        let mut this = Self::default();
        let Some(transcript) = transcript else {
            return this;
        };
        for segment in &transcript.segments {
            let key = Transcript::canonical_speaker_key(&segment.speaker);
            let remote = key.starts_with("them")
                || Transcript::resolved_attribution(segment).source
                    == lokalbot_core::AttributionSource::System;
            if remote && !transcript.speaker_aliases.contains_key(&key) {
                this.unnamed.insert(key.clone());
            }
            if !this.order.contains(&key) {
                this.order.push(key);
            }
        }
        let mut next = 1;
        for key in &this.order {
            let is_user = transcript.speaker_identity(key) == lokalbot_core::SpeakerIdentity::User;
            let color = if is_user {
                this.unnamed.remove(key);
                this.users.insert(key.clone());
                0
            } else {
                next += 1;
                next - 1
            };
            this.colors.insert(key.clone(), color);
            let name = transcript.speaker_name(key);
            if is_user {
                this.owner_users.insert(name.to_lowercase());
            }
            this.names
                .insert(key.clone(), display_label(&name, is_user));
        }
        this
    }

    pub fn name(&self, speaker: &str) -> String {
        let key = Transcript::canonical_speaker_key(speaker);
        self.names
            .get(&key)
            .cloned()
            .unwrap_or_else(|| display_label(&Transcript::default_speaker_name(&key), false))
    }

    pub fn color_index(&self, speaker: &str) -> usize {
        self.colors
            .get(&Transcript::canonical_speaker_key(speaker))
            .copied()
            .unwrap_or(1)
    }

    pub fn owner(&self, value: &str, is_for_user: bool) -> String {
        display_label(
            value,
            is_for_user || self.owner_users.contains(&value.trim().to_lowercase()),
        )
    }
}

pub fn display_label(name: &str, is_user: bool) -> String {
    let trimmed = name.trim();
    let lower = trimmed.to_lowercase();
    if lower == "me" {
        return if is_user {
            lokalbot_i18n::tr("You").into()
        } else {
            trimmed.to_string()
        };
    }
    if lower == "them" {
        return lokalbot_i18n::tr("Other speaker").into();
    }
    if lower == "unresolved speaker" {
        return lokalbot_i18n::tr("Unresolved speaker").into();
    }
    if let Some(n) = lower
        .strip_prefix("them ")
        .filter(|n| n.chars().all(|c| c.is_ascii_digit()) && !n.is_empty())
    {
        return lokalbot_i18n::format("Speaker {n}", &[("n", n.to_string())]);
    }
    trimmed.to_string()
}

fn is_placeholder_name(name: &str) -> bool {
    let lower = name.trim().to_lowercase();
    lower.is_empty()
        || [
            "me",
            "them",
            "you",
            "other speaker",
            "local speaker",
            "speaker unclear",
            "remote speaker",
        ]
        .contains(&lower.as_str())
        || lower
            .strip_prefix("speaker ")
            .is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()))
        || lower
            .strip_prefix("them ")
            .is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()))
}

pub fn meeting_action(reference: ActionReference, speakers: &Speakers) -> MeetingAction {
    let owner_label = reference
        .owner
        .as_deref()
        .filter(|o| !o.trim().is_empty())
        .map(|o| speakers.owner(o, reference.is_for_user));
    let due_label = reference
        .due
        .as_deref()
        .map(|due| lokalbot_core::due::label(due, reference.due_reference_date()));
    MeetingAction {
        citation: reference.citations.first().cloned(),
        id: reference.action_id,
        text: reference.text,
        original_text: reference.original_text,
        owner: reference.owner,
        owner_label,
        due: reference.due,
        due_label,
        resolved_due_date: reference.resolved_due_date,
        status: reference.status,
        is_for_user: reference.is_for_user,
    }
}

pub fn load(library: &Library, meeting: Meeting) -> MeetingDoc {
    let folder = library.meeting_dir(&meeting);
    let transcript = library.transcript(&meeting).unwrap_or_else(|err| {
        log::warn!("transcript for {}: {err:#}", meeting.id);
        None
    });
    let partial = transcript
        .as_ref()
        .and_then(|t| lokalbot_ai::notes::partial::MeetingNotesPartial::load(&folder, t));
    let summary = match &partial {
        Some(partial) => Some(lokalbot_ai::notes::render::synchronize(
            &partial.summary,
            &partial.outcomes,
            partial.template,
        )),
        None => library.summary(&meeting).ok().flatten(),
    };
    let notes = library.notes(&meeting).unwrap_or_default();
    let outcomes = match &partial {
        Some(partial) => Some(partial.outcomes.clone()),
        None => library.outcomes(&meeting).ok().flatten(),
    };
    let audio = library.audio(&meeting);
    let mic = audio.mic.clone();
    let system = audio.system.clone();
    let has_audio = mic.is_some() || system.is_some();
    let tracks: Vec<&Path> = [mic.as_deref(), system.as_deref()]
        .into_iter()
        .flatten()
        .collect();
    let peaks = (!tracks.is_empty())
        .then(|| lokalbot_audio::waveform_peaks(&tracks, 720))
        .and_then(|result| {
            result
                .map_err(|err| log::warn!("waveform for {}: {err:#}", meeting.id))
                .ok()
        })
        .map(Arc::from);

    let speakers = Speakers::new(transcript.as_ref());
    let references = match &partial {
        Some(partial) => {
            let previous = library
                .outcomes(&meeting)
                .ok()
                .flatten()
                .or_else(|| library.previous_outcomes(&meeting).ok().flatten());
            let saved = library.outcome_state(&meeting).unwrap_or_default();
            let state = match &previous {
                Some(previous) => lokalbot_core::meeting_review::reconcile_state(
                    &saved,
                    previous,
                    &partial.outcomes,
                ),
                None => saved,
            };
            lokalbot_core::OutcomeProjection {
                meeting: meeting.clone(),
                outcomes: partial.outcomes.clone(),
                state,
            }
            .action_references()
        }
        None => library.meeting_actions(&meeting).unwrap_or_else(|err| {
            log::warn!("actions for {}: {err:#}", meeting.id);
            Vec::new()
        }),
    };
    let actions: Vec<MeetingAction> = references
        .into_iter()
        .map(|reference| meeting_action(reference, &speakers))
        .collect();
    let decisions = outcomes
        .as_ref()
        .map(|o| o.decision_records.clone())
        .unwrap_or_default();
    let questions = outcomes
        .as_ref()
        .map(|o| o.open_questions.clone())
        .unwrap_or_default();
    let (summary_meta, summary_body) = summary
        .as_deref()
        .map(split_summary)
        .unwrap_or((None, String::new()));
    let recap = summary
        .as_deref()
        .and_then(recap)
        .map(|text| recap_points(&text))
        .unwrap_or_default();
    let rows = transcript
        .as_ref()
        .map(|t| transcript_rows(t, &speakers))
        .unwrap_or_default();
    let previous = if outcomes.is_none() {
        library.previous_outcome_projection(&meeting).ok().flatten()
    } else {
        None
    };
    let has_previous_projection = previous.is_some();
    let (previous_actions, previous_decisions, previous_questions) = previous
        .map(|projection| {
            (
                projection
                    .action_references()
                    .into_iter()
                    .map(|reference| meeting_action(reference, &speakers))
                    .collect(),
                projection.outcomes.decision_records.clone(),
                projection.outcomes.open_questions.clone(),
            )
        })
        .unwrap_or_default();
    let review = transcript
        .as_ref()
        .map(|t| {
            let linked = if actions.is_empty() {
                &previous_actions
            } else {
                &actions
            };
            review_speakers(t, &speakers, linked)
        })
        .unwrap_or_default();

    let memory = lokalbot_engine::voice::memory(library);
    let identity = folder
        .join(lokalbot_core::voice::EVIDENCE_FOLDER)
        .join(lokalbot_core::voice::IDENTITY_FILE)
        .is_file()
        .then(|| memory.state(&meeting).ok())
        .flatten();
    let recognized = transcript
        .as_ref()
        .map(|t| lokalbot_core::voice::recognized_speakers(identity.as_ref(), t))
        .unwrap_or_default();
    let speaker_summary_stale = identity.as_ref().is_some_and(|state| {
        let modified = std::fs::metadata(folder.join(lokalbot_core::library::SUMMARY_FILE))
            .and_then(|meta| meta.modified())
            .ok()
            .map(DateTime::<Utc>::from);
        lokalbot_core::voice::summary_needs_refresh(state, modified)
    });
    let notes_need_refresh = speaker_summary_stale || library.notes_marked_stale(&meeting);
    let speaker_notice = memory.notice_for(meeting.id);
    let unmatched_edits = library
        .outcome_state(&meeting)
        .map(|state| lokalbot_core::meeting_review::unmatched_edits(&state))
        .unwrap_or_default();
    let capture_needs_attention =
        lokalbot_core::meeting_review::RecordingHealthReport::load(&folder)
            .is_some_and(|report| report.has_capture_issues());
    let recovery_needs_attention = lokalbot_core::audio_files::recovery_needs_attention(&folder);
    let additional_audio = meeting.additional_saved_audio_duration();
    let screen = library.meeting_screen_context(&meeting);
    let speakers = super::presentation::speakers(transcript.as_ref(), &speakers, &review);
    let stored_names =
        super::presentation::stored_speaker_names(transcript.as_ref(), &speakers.owners);
    let guests = lokalbot_core::calendar::resolved_meeting_identities(&meeting);
    let hints = meeting.participant_name_hints.clone().unwrap_or_default();
    let suggestions = lokalbot_core::calendar::SpeakerSuggestion::choices(&guests, &hints);
    let invited = guests
        .iter()
        .filter_map(|guest| guest.suggested_speaker_name())
        .collect();
    let recognized_before = identity
        .as_ref()
        .map(|state| {
            state
                .assignments
                .iter()
                .filter(|a| {
                    a.origin == lokalbot_core::voice::Origin::ProfileAutomatic && a.name.is_some()
                })
                .map(|a| a.label.clone())
                .collect()
        })
        .unwrap_or_default();
    let has_projection = outcomes.is_some();
    let partial_progress = partial.as_ref().map(|partial| {
        SharedString::from(lokalbot_i18n::format(
            "Partial notes · {completed} of {total} parts complete",
            &[
                ("completed", partial.completed_parts.to_string()),
                ("total", partial.total_parts.to_string()),
            ],
        ))
    });
    MeetingDoc {
        has_projection,
        previous_decisions,
        previous_questions,
        has_previous_projection,
        speakers,
        stored_names,
        suggestions,
        invited,
        recognized_before,
        identity,
        speaker_notice,
        recognized,
        notes_need_refresh,
        partial_progress,
        previous_actions,
        unmatched_edits,
        capture_needs_attention,
        recovery_needs_attention,
        additional_audio,
        screen,
        meeting,
        folder,
        transcript,
        summary,
        notes,
        outcomes,
        has_audio,
        mic,
        system,
        peaks,
        actions,
        decisions,
        questions,
        recap,
        summary_meta,
        summary_body,
        rows,
        review,
    }
}

fn transcript_rows(transcript: &Transcript, speakers: &Speakers) -> Vec<TranscriptRow> {
    let mut rows: Vec<TranscriptRow> = Vec::with_capacity(transcript.segments.len());
    for segment in &transcript.segments {
        let text = Transcript::display_text(&segment.text);
        if text.is_empty() {
            continue;
        }
        let key = Transcript::canonical_speaker_key(&segment.speaker);
        let begins_turn = rows.last().is_none_or(|last| last.speaker != key);
        rows.push(TranscriptRow {
            start: segment.start,
            end: segment.end,
            name: speakers.name(&key).into(),
            color: speakers.color_index(&key),
            speaker: key,
            text: text.into(),
            begins_turn,
        });
    }
    rows
}

fn review_speakers(
    transcript: &Transcript,
    speakers: &Speakers,
    actions: &[MeetingAction],
) -> Vec<ReviewSpeaker> {
    let mut samples = HashMap::<String, (SpeakerSample, f64)>::new();
    for segment in &transcript.segments {
        let Some(sample) = SpeakerSample::from_segment(segment) else {
            continue;
        };
        let key = Transcript::canonical_speaker_key(&segment.speaker);
        let duration = sample.end - sample.start;
        match samples.get_mut(&key) {
            Some((best, seconds)) => {
                *seconds += duration;
                if sample.score() > best.score() {
                    *best = sample;
                }
            }
            None => {
                samples.insert(key, (sample, duration));
            }
        }
    }
    let mut items: Vec<ReviewSpeaker> = speakers
        .order
        .iter()
        .map(|key| {
            let (sample, speech_seconds) = samples.remove(key).unzip();
            let name = speakers.name(key);
            let alias = transcript
                .speaker_aliases
                .get(key)
                .filter(|a| !a.trim().is_empty());
            let action_count = actions
                .iter()
                .filter(|a| {
                    a.owner
                        .as_deref()
                        .is_some_and(|o| Transcript::canonical_speaker_key(o) == *key || o == name)
                        || a.citation
                            .as_ref()
                            .is_some_and(|c| Transcript::canonical_speaker_key(&c.speaker) == *key)
                })
                .count();
            ReviewSpeaker {
                key: key.clone(),
                is_user: speakers.users.contains(key),
                is_named: alias.is_some() && !is_placeholder_name(&name),
                sample,
                speech_seconds: speech_seconds.unwrap_or_default(),
                action_count,
                name,
            }
        })
        .collect();
    items.sort_by_key(|item| std::cmp::Reverse(item.action_count));
    items
}

pub fn split_summary(markdown: &str) -> (Option<String>, String) {
    let lines: Vec<&str> = markdown.lines().collect();
    for (index, line) in lines.iter().enumerate().take(4) {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some(items) = metadata_items(trimmed).filter(|items| items.len() >= 2) else {
            break;
        };
        let shown: Vec<String> = items
            .into_iter()
            .filter(|(label, value)| {
                label != "Sources" && !(label == "App" && value == "Merged meetings")
            })
            .map(|(label, value)| format!("{label} {value}"))
            .collect();
        let body = lines
            .iter()
            .enumerate()
            .filter(|(ix, _)| *ix != index)
            .map(|(_, l)| *l)
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_string();
        return ((!shown.is_empty()).then(|| shown.join("  ·  ")), body);
    }
    (None, markdown.trim().to_string())
}

fn metadata_items(line: &str) -> Option<Vec<(String, String)>> {
    let mut items = Vec::new();
    for piece in line.split(" · ") {
        let piece = piece.trim();
        let rest = piece.strip_prefix("**")?;
        let (label, value) = rest.split_once(":**")?;
        let (label, value) = (label.trim(), value.trim());
        if label.is_empty() || value.is_empty() {
            return None;
        }
        items.push((label.to_string(), value.to_string()));
    }
    (!items.is_empty()).then_some(items)
}

pub fn recap(markdown: &str) -> Option<String> {
    let (_, body) = split_summary(markdown);
    let lines: Vec<&str> = body.lines().collect();
    if let Some(heading) = lines
        .iter()
        .position(|l| l.trim().eq_ignore_ascii_case("## tl;dr"))
    {
        let section = lines[heading + 1..]
            .iter()
            .take_while(|l| !l.trim_start().starts_with('#'))
            .copied()
            .collect::<Vec<_>>()
            .join("\n");
        let section = section.trim();
        if !section.is_empty() && !section.eq_ignore_ascii_case("none") {
            return recap_text(section);
        }
    }
    body.split("\n\n").find_map(|paragraph| {
        let content = paragraph
            .lines()
            .filter(|l| !l.trim_start().starts_with('#'))
            .collect::<Vec<_>>()
            .join("\n");
        let content = content.trim();
        if content.is_empty()
            || content.eq_ignore_ascii_case("none")
            || content.starts_with("- ")
            || content.starts_with("* ")
            || content.starts_with('|')
        {
            return None;
        }
        recap_text(content)
    })
}

fn recap_text(section: &str) -> Option<String> {
    let text = section
        .lines()
        .map(|line| {
            let trimmed = line.trim_start();
            let mut out = line.to_string();
            for bullet in ["- ", "* ", "• "] {
                if let Some(rest) = trimmed.strip_prefix(bullet) {
                    let rest = rest.trim_start();
                    let rest = rest
                        .strip_prefix("**")
                        .and_then(|r| r.split_once(":**").map(|(_, after)| after.trim_start()))
                        .unwrap_or(rest);
                    out = format!("• {rest}");
                    break;
                }
            }
            strip_trailing_stamp(&out)
        })
        .collect::<Vec<_>>()
        .join("\n");
    let text = text.trim().to_string();
    (!text.is_empty()).then_some(text)
}

fn strip_trailing_stamp(line: &str) -> String {
    let trimmed = line.trim_end();
    if let Some(open) = trimmed.rfind('[')
        && trimmed.ends_with(']')
    {
        let inner = &trimmed[open + 1..trimmed.len() - 1];
        if lokalbot_core::time::parse_stamp(inner).is_some() {
            let before = trimmed[..open].trim_end();
            let before = before.trim_end_matches(['—', '–', '-']).trim_end();
            return before.to_string();
        }
    }
    trimmed.to_string()
}

pub fn recap_points(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

pub fn date_label(at: DateTime<Utc>) -> String {
    at.with_timezone(&Local)
        .format_localized(
            lokalbot_i18n::date_pattern("%b %-d, %Y at %-I:%M %p"),
            lokalbot_i18n::date_locale(),
        )
        .to_string()
}

pub fn duration_label(meeting: &Meeting) -> String {
    let minutes = (meeting.duration_seconds() / 60.).floor() as u64;
    if minutes >= 60 {
        lokalbot_i18n::format(
            "{0} hr {1} min",
            &[
                ("0", format!("{}", minutes / 60)),
                ("1", format!("{}", minutes % 60)),
            ],
        )
    } else {
        lokalbot_i18n::format("{minutes} min", &[("minutes", format!("{}", minutes))])
    }
}

pub fn row_detail(meeting: &Meeting, live: bool) -> String {
    let time = if live {
        lokalbot_i18n::tr("in progress").to_string()
    } else {
        lokalbot_core::time::clock_time(meeting.started_at)
    };
    let duration = if live {
        lokalbot_i18n::format(
            "{minutes} min",
            &[(
                "minutes",
                ((Utc::now() - meeting.started_at).num_seconds().max(60) / 60).to_string(),
            )],
        )
    } else {
        duration_label(meeting)
    };
    let source = if meeting.is_merged_meeting() {
        None
    } else if meeting.is_sample() {
        Some(lokalbot_i18n::tr("Sample").to_string())
    } else {
        Some(meeting.app_name.to_string())
    };
    super::presentation::row_subtitle(&time, &duration, source.as_deref())
}

pub fn meeting_markdown(doc: &MeetingDoc) -> String {
    let meeting = &doc.meeting;
    let mut out = format!("# {}\n\n", meeting.display_title());
    let mut meta = vec![
        format!("**Date:** {}", date_label(meeting.started_at)),
        format!("**Duration:** {}", duration_label(meeting)),
    ];
    if !meeting.is_merged_meeting() {
        meta.push(format!("**App:** {}", meeting.app_name));
    }
    out.push_str(&meta.join(" · "));
    out.push_str("\n\n");
    if !doc.notes.trim().is_empty() {
        out.push_str("## Your notes\n\n");
        out.push_str(doc.notes.trim());
        out.push_str("\n\n");
    }
    if let Some(summary) = doc.summary.as_deref().filter(|s| !s.trim().is_empty()) {
        out.push_str(summary.trim());
        out.push_str("\n\n");
    }
    if let Some(transcript) = doc.transcript.as_ref().filter(|t| !t.segments.is_empty()) {
        out.push_str("## Transcript\n\n");
        out.push_str(&transcript.markdown());
        out.push('\n');
    }
    out
}

pub fn transcript_text(doc: &MeetingDoc) -> String {
    doc.rows
        .iter()
        .map(|row| {
            format!(
                "[{}] {}: {}",
                lokalbot_core::time::stamp(row.start),
                row.name,
                row.text
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn deletable(ids: Vec<uuid::Uuid>, recording: Option<uuid::Uuid>) -> Vec<uuid::Uuid> {
    ids.into_iter()
        .filter(|id| Some(*id) != recording)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::presentation;
    use super::*;
    use lokalbot_core::{Segment, SpeakerAttribution};

    fn turn(speaker: &str, start: f64, end: f64, text: &str) -> Segment {
        Segment {
            speaker: speaker.into(),
            start,
            end,
            text: text.into(),
            confidence: None,
            timing_precision: None,
            attribution: Some(if speaker.starts_with("local") {
                SpeakerAttribution::microphone_user()
            } else {
                SpeakerAttribution::system_other()
            }),
        }
    }

    #[test]
    fn a_named_owner_remains_selectable_without_a_voice_sample() {
        let t = Transcript {
            segments: vec![turn("them 1", 1., 1., "Maya"), turn("them 2", 2., 4., " ")],
            speaker_aliases: [("them 1".into(), "Maya".into())].into(),
            ..Default::default()
        };
        let names = Speakers::new(Some(&t));
        let review = review_speakers(&t, &names, &[]);
        let speakers = presentation::speakers(Some(&t), &names, &review);
        let stored = presentation::stored_speaker_names(Some(&t), &speakers.owners);
        let options =
            presentation::owner_options(Some("Maya"), false, &speakers.owners, &stored, &[]);
        assert!(options.iter().any(|o| o.value == "Maya" && o.is_selected));
        assert!(speakers.header.is_empty());
    }

    #[test]
    fn speaker_header_groups_people_without_losing_transcript_keys() {
        let t = Transcript {
            segments: vec![
                turn("them 1", 0., 1., "One more thing"),
                turn("local 1", 1., 2., "I can help"),
                turn("local 2", 2., 3., "Leave it here"),
                turn("them 2", 3., 4., "See you tomorrow"),
                turn("them 3", 4., 5., "Let's do that"),
                turn("them 4", 5., 6., "I can help"),
                turn("them 5", 6., 7., "Send me that"),
            ],
            speaker_aliases: [
                ("them 1", "Ana"),
                ("them 2", "ana"),
                ("them 3", "Sam"),
                ("them 4", "Sam"),
                ("them 5", "Sam"),
            ]
            .map(|(key, name)| (key.into(), name.into()))
            .into(),
            speaker_calendar_identity_ids: [
                ("them 3", "guest-1"),
                ("them 4", "guest-2"),
                ("them 5", "guest-1"),
            ]
            .map(|(key, id)| (key.into(), id.into()))
            .into(),
            ..Default::default()
        };
        let names = Speakers::new(Some(&t));
        let review = review_speakers(&t, &names, &[]);
        let header = presentation::speakers(Some(&t), &names, &review).header;
        assert_eq!(
            header.iter().map(|s| s.key.as_str()).collect::<Vec<_>>(),
            ["local 1", "them 1", "them 3", "them 4"]
        );
        assert_eq!(review.len(), 7);
        assert_eq!(transcript_rows(&t, &names)[3].speaker, "them 2");
        let (_, known) =
            presentation::naming_lists(&header, &review, &HashMap::new(), &HashSet::new());
        assert_eq!(
            known.iter().map(|s| s.key.as_str()).collect::<Vec<_>>(),
            ["them 1", "them 3", "them 4"]
        );
    }

    #[test]
    fn speaker_naming_offers_short_turns_and_skips_empty_or_invalid_voices() {
        let t = Transcript {
            segments: vec![
                turn("them 1", 0., 1., "Yes"),
                turn("them 1", 1., 3., "Thank you"),
                turn("them 2", 3., 4., "我听到了"),
                turn("them 3", 4., 5., "<|empty|> ..."),
                turn("them 4", -1., 2., "Before the recording"),
                turn("them 5", 4., f64::INFINITY, "Invalid end time"),
                turn("them 6", 5., 5., "Zero length turn"),
                turn("them 7", 5., 16., "Okay"),
                turn("them 7", 16., 34., "This is clearer"),
            ],
            ..Default::default()
        };
        let names = Speakers::new(Some(&t));
        let review = review_speakers(&t, &names, &[]);
        let header = presentation::speakers(Some(&t), &names, &review).header;
        let (voices, _) =
            presentation::naming_lists(&header, &review, &HashMap::new(), &HashSet::new());
        assert_eq!(header.iter().filter(|s| s.needs_name).count(), 3);
        assert_eq!(
            voices.iter().map(|v| v.key.as_str()).collect::<Vec<_>>(),
            ["them 1", "them 2", "them 7"]
        );
        assert_eq!(voices[0].speech_seconds, 3.);
        assert_eq!(voices[0].sample.text, "Thank you");
        assert_eq!(voices[0].sample.playback_range(30.), Some((1., 3.)));
        assert_eq!(voices[1].sample.text, "我听到了");
        assert_eq!(voices[2].sample.text, "This is clearer");
        assert_eq!(voices[2].sample.playback_range(40.), Some((16., 28.)));
        assert_eq!(voices[2].sample.playback_range(17.), Some((16., 17.)));
        assert_eq!(voices[2].sample.playback_range(16.), None);
    }

    #[test]
    fn the_meeting_being_recorded_is_never_deleted() {
        let (live, other) = (uuid::Uuid::from_u128(1), uuid::Uuid::from_u128(2));
        assert_eq!(deletable(vec![live, other], Some(live)), [other]);
        assert!(deletable(vec![live], Some(live)).is_empty());
        assert_eq!(deletable(vec![live, other], None), [live, other]);
    }

    #[test]
    fn recap_prefers_the_tldr_section() {
        let summary = "## TL;DR\nThe team chose Redis.\n\n## Decisions\n- Adopt Redis";
        assert_eq!(recap(summary).as_deref(), Some("The team chose Redis."));
    }

    #[test]
    fn recap_bullets_drop_labels_and_stamps() {
        let summary = "## TL;DR\n- **Caching:** Redis wins — [00:12]\n- Ship Friday";
        assert_eq!(
            recap_points(&recap(summary).unwrap()),
            vec!["• Redis wins", "• Ship Friday"]
        );
    }

    #[test]
    fn provenance_line_is_split_out() {
        let (meta, body) = split_summary("# Sync\n**Duration:** 32m · **App:** Zoom\n\nBody");
        assert_eq!(meta.as_deref(), Some("Duration 32m  ·  App Zoom"));
        assert_eq!(body, "# Sync\n\nBody");
    }

    #[test]
    fn speaker_labels_match_the_mac() {
        assert_eq!(display_label("Me", true), "You");
        assert_eq!(display_label("Them", false), "Other speaker");
        assert_eq!(display_label("Them 2", false), "Speaker 2");
        assert_eq!(
            display_label("unresolved speaker", false),
            "Unresolved speaker"
        );
        assert_eq!(display_label("Maya", false), "Maya");
    }
}
