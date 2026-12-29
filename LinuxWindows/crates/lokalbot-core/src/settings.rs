use std::{collections::HashSet, path::Path};

use serde::{Deserialize, Serialize};

use crate::model::activity::ScreenContextMode;

const DREAMING_FIRST_ELIGIBLE_KEY: &str = "dreamingFirstEligibleDayKey";

pub const DEFAULT_START_CONFIRMATION_SECONDS: i64 = 12;
pub const MIN_START_CONFIRMATION_SECONDS: i64 = 3;
pub const MAX_START_CONFIRMATION_SECONDS: i64 = 30;

pub fn normalize_start_confirmation_seconds(seconds: i64) -> i64 {
    seconds.clamp(
        MIN_START_CONFIRMATION_SECONDS,
        MAX_START_CONFIRMATION_SECONDS,
    )
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub launch_at_login: bool,
    #[serde(rename = "menuBarOnly")]
    pub run_in_tray: bool,
    pub app_theme: AppTheme,
    pub app_language: String,
    pub text_size: TextSize,
    pub quick_recall_enabled: bool,
    pub quick_recall_shortcut: String,
    pub check_for_updates: bool,
    pub onboarding_completed: bool,
    pub getting_started_dismissed: bool,

    pub auto_record_mode: AutoRecordMode,
    pub detect_other_browser_calls: bool,
    #[serde(deserialize_with = "deserialize_call_apps")]
    pub additional_call_apps: Vec<AdditionalCallApp>,
    pub start_confirmation_seconds: i64,
    pub stop_debounce_seconds: f64,
    pub record_system_audio: bool,
    pub microphone_device: String,
    pub auto_transcribe: bool,
    pub auto_summarize: bool,
    pub note_template: NoteTemplate,
    pub summary_language: String,
    pub multi_speaker_diarization: bool,
    #[serde(default = "default_true")]
    pub remember_speaker_voices: bool,
    pub microphone_is_user: bool,
    pub suggest_action_completion: bool,
    pub generation_budget_preset: GenerationBudget,
    pub meeting_note_export_enabled: bool,
    pub meeting_note_export_folder: String,
    pub meeting_note_export_format: ExportFormat,
    pub meeting_note_export_includes_transcript: bool,

    pub tracking_enabled: bool,
    pub screen_context_capture_mode: ScreenContextMode,
    pub screenshot_interval_minutes: f64,
    pub day_digest_auto_enabled: bool,
    pub day_digest_hour: u32,
    pub day_digest_custom_prompt: String,
    pub coding_agent_evidence_enabled: bool,
    pub coding_agent_reads_claude_code: bool,
    pub coding_agent_reads_codex: bool,
    pub coding_agent_reads_antigravity: bool,
    pub coding_agent_reads_t3_code: bool,
    pub coding_agent_evidence_confirmed: bool,

    pub excluded_apps: String,
    pub excluded_screen_domains: String,
    pub retention_days: u32,
    #[serde(rename = "keepOCRTextForever")]
    pub keep_ocr_text_forever: bool,
    pub approved_remote_inference_origins: Vec<String>,
    pub approved_remote_transcription_origins: Vec<String>,
    pub approved_remote_autocomplete_origins: Vec<String>,

    pub transcription_model: String,
    pub transcription_language: String,
    pub transcription_prompt: String,
    pub auto_transcription_vocabulary: bool,
    pub summarizer_backend: SummarizerBackend,
    #[serde(rename = "builtInModelID")]
    pub built_in_model_id: String,
    #[serde(rename = "ollamaBaseURL")]
    pub ollama_base_url: String,
    pub ollama_model: String,
    #[serde(rename = "openAIBaseURL")]
    pub openai_base_url: String,
    #[serde(rename = "openAIModel")]
    pub openai_model: String,
    pub open_router_data_policy: OpenRouterDataPolicy,
    #[serde(rename = "chatGPTPlanModel")]
    pub chatgpt_plan_model: String,
    pub claude_plan_model: String,
    pub antigravity_plan_model: String,
    pub gemini_plan_model: String,
    #[serde(rename = "chatGPTPlanNoticeAcknowledged")]
    pub chatgpt_plan_notice_acknowledged: bool,
    pub think_reasoning_level: ReasoningLevel,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_reasoning_level: Option<ReasoningLevel>,
    pub semantic_search_enabled: bool,
    pub llama_backend: String,
    pub unified_inference_enabled: bool,

    pub dictation_enabled: bool,
    pub dictation_intent: DictationIntent,
    pub dictation_trigger_mode: DictationTriggerMode,
    pub dictation_shortcut: String,
    pub dictation_output_mode: DictationOutputMode,
    pub dictation_show_overlay: bool,
    pub dictation_plays_start_sound: bool,
    #[serde(rename = "dictationMicrophoneID")]
    pub dictation_microphone_id: String,
    pub dictation_retain_audio: bool,

    pub cotyping_enabled: bool,
    pub cotyping_user_name: String,
    pub cotyping_style_note: String,
    pub cotyping_max_words: u32,
    pub cotyping_current_word_only: bool,
    pub cotyping_debounce_ms: u32,
    pub cotyping_multi_line: bool,
    pub cotyping_accept_granularity: AcceptGranularity,
    #[serde(rename = "cotypingBuiltInModelID")]
    pub cotyping_built_in_model_id: String,
    pub cotyping_excluded_apps: String,
    pub cotyping_excluded_domains: String,
    pub cotyping_app_overrides: Vec<CotypingAppOverride>,
    pub cotyping_use_visible_context: bool,
    pub cotyping_use_meeting_memory: bool,

    pub calendar_detection_enabled: bool,
    pub use_calendar_titles: bool,
    pub require_calendar_for_browser: bool,
    pub use_calendar_agenda: bool,
    pub meeting_notes_use_calendar_context: bool,
    pub calendar_evolution_enabled: bool,
    pub calendar_my_email_addresses: String,

    pub shadow_local_enabled: bool,
    pub shadow_live_enabled: bool,
    pub shadow_live_model: ShadowLiveModel,
    pub shadow_control_enabled: bool,
    pub shadow_meetings_enabled: bool,
    pub selection_actions_enabled: bool,
    pub selection_actions_shortcut: String,
    pub ask_memory_enabled: bool,
    pub personal_learning_enabled: bool,
    pub personal_learning_from_dictation: bool,

    pub echo_cancellation: bool,
    pub meeting_notes_use_screen_titles: bool,
    pub diarization_model: String,

    pub meeting_visual_context_enabled: bool,
    pub coding_agent_excluded_folders: String,
    pub coding_agent_notes_enabled: bool,
    pub daily_memory_export_enabled: bool,
    pub daily_memory_export_folder: String,
    pub daily_memory_export_format: DailyMemoryExportFormat,
    pub daily_memory_export_hour: u32,
    pub dreaming_enabled: bool,
    pub dreaming_hour: u32,
    pub memory_routines_enabled: bool,
    pub memory_routine_folder: String,
    pub enabled_memory_routines: Vec<MemoryRoutineKind>,
    pub memory_routine_hour: u32,
    pub memory_routine_weekday: u32,

    pub file_search_enabled: bool,
    pub file_search_folders: Vec<String>,
    pub file_search_includes_media: bool,
    pub file_search_reads_on_battery: bool,

    pub companion_sharing_enabled: bool,
    pub companion_share_meetings: bool,
    pub companion_share_transcripts: bool,
    pub companion_share_digests: bool,
    pub companion_share_timeline: bool,
    pub companion_share_window_titles: bool,
    pub companion_share_people: bool,
    pub companion_share_projects: bool,
    pub companion_history: u32,
    pub companion_answers_questions: bool,
    pub companion_accepts_recordings: bool,
    pub companion_port: u16,
    pub companion_advertises_on_bonjour: bool,

    #[serde(rename = "remoteTranscriptionBaseURL")]
    pub remote_transcription_base_url: String,
    pub remote_transcription_model: String,
    pub speech_voice: String,
    pub speech_speed: f64,
    pub custom_built_in_models: Vec<serde_json::Value>,
    pub model_download_source: ModelDownloadSource,

    pub cotyping_backend: CotypingBackend,
    #[serde(rename = "cotypingServerBaseURL")]
    pub cotyping_server_base_url: String,
    pub cotyping_server_model: String,
    pub cotyping_think_server_model: String,
    pub cotyping_server_request_style: CotypingServerRequestStyle,
    pub cotyping_languages: String,
    pub cotyping_extended_context: String,
    pub cotyping_accept_key: CotypingAcceptKey,
    pub cotyping_full_accept_key: CotypingFullAcceptKey,
    pub cotyping_tab_moves_to_next_field: bool,
    pub cotyping_auto_accept_trailing_punctuation: bool,
    pub cotyping_escape_behavior: CotypingEscapeBehavior,
    pub cotyping_add_space_after_accept: bool,
    pub cotyping_pause_in_low_power_mode: bool,
    pub cotyping_suggest_in_integrated_terminals: bool,
    pub cotyping_use_app_context: bool,
    pub cotyping_use_clipboard: bool,
    pub cotyping_use_window_text: bool,
    pub cotyping_use_screen_memory: bool,
    pub cotyping_use_local_learning: bool,
    pub cotyping_learning_examples_in_prompt: u32,
    pub cotyping_match_host_style: bool,
    pub cotyping_autocorrect: bool,
    pub cotyping_emoji: bool,
    pub cotyping_macros: bool,
    pub cotyping_selection_synonyms: bool,
    pub cotyping_selection_synonyms_delay_ms: u32,
    pub cotyping_force_activate_enabled: bool,
    pub cotyping_force_activate_shortcut: String,

    pub dictation_live_preview: bool,
    pub dictation_use_screen_context: bool,
    pub dictation_use_visible_context: bool,
    pub dictation_use_meeting_memory: bool,
    pub dictation_use_screen_memory: bool,
    #[serde(rename = "dictationCompositionBuiltInModelID")]
    pub dictation_composition_built_in_model_id: String,

    pub github_star_dismissed: bool,
    pub github_star_summary_completed: bool,
    pub github_star_active_days: Vec<String>,
    pub autocomplete_default_adopted: bool,
    pub dismissed_default_model_upgrade_key: String,
    pub pane_widths: std::collections::BTreeMap<String, f64>,
    pub settings_page: String,

    #[serde(flatten)]
    pub other: serde_json::Map<String, serde_json::Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            launch_at_login: false,
            run_in_tray: true,
            app_theme: AppTheme::System,
            app_language: "system".into(),
            text_size: TextSize::Standard,
            quick_recall_enabled: false,
            quick_recall_shortcut: "Ctrl+Shift+Space".into(),
            check_for_updates: true,
            onboarding_completed: false,
            getting_started_dismissed: false,

            auto_record_mode: AutoRecordMode::Ask,
            detect_other_browser_calls: false,
            additional_call_apps: Vec::new(),
            start_confirmation_seconds: DEFAULT_START_CONFIRMATION_SECONDS,
            stop_debounce_seconds: 15.0,
            record_system_audio: true,
            microphone_device: String::new(),
            auto_transcribe: true,
            auto_summarize: true,
            note_template: NoteTemplate::Meeting,
            summary_language: "match".into(),
            multi_speaker_diarization: true,
            remember_speaker_voices: true,
            microphone_is_user: true,
            suggest_action_completion: true,
            generation_budget_preset: GenerationBudget::Standard,
            meeting_note_export_enabled: false,
            meeting_note_export_folder: String::new(),
            meeting_note_export_format: ExportFormat::Markdown,
            meeting_note_export_includes_transcript: true,

            tracking_enabled: true,
            screen_context_capture_mode: ScreenContextMode::ActivityOnly,
            screenshot_interval_minutes: 3.0,
            day_digest_auto_enabled: true,
            day_digest_hour: 18,
            day_digest_custom_prompt: String::new(),
            coding_agent_evidence_enabled: true,
            coding_agent_reads_claude_code: true,
            coding_agent_reads_codex: true,
            coding_agent_reads_antigravity: true,
            coding_agent_reads_t3_code: true,
            coding_agent_evidence_confirmed: false,

            excluded_apps: "1Password, Bitwarden, KeePassXC, KeePass, Proton Pass, Dashlane, Ghostty, Warp, WezTerm, Alacritty, Kitty".into(),
            excluded_screen_domains: String::new(),
            retention_days: 14,
            keep_ocr_text_forever: false,
            approved_remote_inference_origins: Vec::new(),
            approved_remote_transcription_origins: Vec::new(),
            approved_remote_autocomplete_origins: Vec::new(),

            transcription_model: "qwen3-asr-1.7b-lokalbot-v5".into(),
            transcription_language: "auto".into(),
            transcription_prompt: String::new(),
            auto_transcription_vocabulary: true,
            summarizer_backend: SummarizerBackend::BuiltIn,
            built_in_model_id: "qwen3.5-4b-lokalbot-v4".into(),
            ollama_base_url: "http://localhost:11434".into(),
            ollama_model: String::new(),
            openai_base_url: "http://localhost:1234/v1".into(),
            openai_model: String::new(),
            open_router_data_policy: OpenRouterDataPolicy::PrivateOnly,
            chatgpt_plan_model: String::new(),
            claude_plan_model: String::new(),
            antigravity_plan_model: String::new(),
            gemini_plan_model: String::new(),
            chatgpt_plan_notice_acknowledged: false,
            think_reasoning_level: ReasoningLevel::Automatic,
            agent_reasoning_level: None,
            semantic_search_enabled: true,
            llama_backend: "auto".into(),
            unified_inference_enabled: true,

            dictation_enabled: false,
            dictation_intent: DictationIntent::Transcribe,
            dictation_trigger_mode: DictationTriggerMode::PushToTalk,
            dictation_shortcut: "Alt+Space".into(),
            dictation_output_mode: DictationOutputMode::Paste,
            dictation_show_overlay: true,
            dictation_plays_start_sound: true,
            dictation_microphone_id: String::new(),
            dictation_retain_audio: false,

            cotyping_enabled: false,
            cotyping_user_name: String::new(),
            cotyping_style_note: String::new(),
            cotyping_max_words: 4,
            cotyping_current_word_only: false,
            cotyping_debounce_ms: 160,
            cotyping_multi_line: false,
            cotyping_accept_granularity: AcceptGranularity::Word,
            cotyping_built_in_model_id: "gemma4-e2b-lokalbot-v4-q5".into(),
            cotyping_excluded_apps: "1Password, Bitwarden, KeePassXC, KeePass, Proton Pass, Dashlane, Ghostty, Warp, WezTerm, Alacritty, Kitty".into(),
            cotyping_excluded_domains: String::new(),
            cotyping_app_overrides: Vec::new(),
            cotyping_use_visible_context: true,
            cotyping_use_meeting_memory: false,

            calendar_detection_enabled: false,
            use_calendar_titles: true,
            require_calendar_for_browser: false,
            use_calendar_agenda: false,
            meeting_notes_use_calendar_context: true,
            calendar_evolution_enabled: true,
            calendar_my_email_addresses: String::new(),
            shadow_local_enabled: false,
            shadow_live_enabled: false,
            shadow_live_model: ShadowLiveModel::Automatic,
            shadow_control_enabled: false,
            shadow_meetings_enabled: false,
            selection_actions_enabled: false,
            selection_actions_shortcut: "Ctrl+Alt+Space".into(),
            ask_memory_enabled: true,
            personal_learning_enabled: true,
            personal_learning_from_dictation: false,
            echo_cancellation: false,
            meeting_notes_use_screen_titles: true,
            diarization_model: "community1".into(),
            meeting_visual_context_enabled: false,
            coding_agent_excluded_folders: String::new(),
            coding_agent_notes_enabled: false,
            daily_memory_export_enabled: false,
            daily_memory_export_folder: String::new(),
            daily_memory_export_format: DailyMemoryExportFormat::default(),
            daily_memory_export_hour: 18,
            dreaming_enabled: true,
            dreaming_hour: 4,
            memory_routines_enabled: false,
            memory_routine_folder: String::new(),
            enabled_memory_routines: MemoryRoutineKind::ALL.to_vec(),
            memory_routine_hour: 8,
            memory_routine_weekday: 6,
            file_search_enabled: false,
            file_search_folders: Vec::new(),
            file_search_includes_media: true,
            file_search_reads_on_battery: false,
            companion_sharing_enabled: false,
            companion_share_meetings: true,
            companion_share_transcripts: true,
            companion_share_digests: true,
            companion_share_timeline: true,
            companion_share_window_titles: false,
            companion_share_people: true,
            companion_share_projects: true,
            companion_history: 90,
            companion_answers_questions: true,
            companion_accepts_recordings: true,
            companion_port: 17890,
            companion_advertises_on_bonjour: true,
            remote_transcription_base_url: String::new(),
            remote_transcription_model: String::new(),
            speech_voice: "af_heart".into(),
            speech_speed: 1.0,
            custom_built_in_models: Vec::new(),
            model_download_source: ModelDownloadSource::default(),
            cotyping_backend: CotypingBackend::default(),
            cotyping_server_base_url: String::new(),
            cotyping_server_model: String::new(),
            cotyping_think_server_model: String::new(),
            cotyping_server_request_style: CotypingServerRequestStyle::default(),
            cotyping_languages: String::new(),
            cotyping_extended_context: String::new(),
            cotyping_accept_key: CotypingAcceptKey::default(),
            cotyping_full_accept_key: CotypingFullAcceptKey::default(),
            cotyping_tab_moves_to_next_field: false,
            cotyping_auto_accept_trailing_punctuation: false,
            cotyping_escape_behavior: CotypingEscapeBehavior::default(),
            cotyping_add_space_after_accept: false,
            cotyping_pause_in_low_power_mode: true,
            cotyping_suggest_in_integrated_terminals: false,
            cotyping_use_app_context: true,
            cotyping_use_clipboard: false,
            cotyping_use_window_text: true,
            cotyping_use_screen_memory: false,
            cotyping_use_local_learning: true,
            cotyping_learning_examples_in_prompt: 3,
            cotyping_match_host_style: true,
            cotyping_autocorrect: true,
            cotyping_emoji: true,
            cotyping_macros: true,
            cotyping_selection_synonyms: false,
            cotyping_selection_synonyms_delay_ms: 600,
            cotyping_force_activate_enabled: false,
            cotyping_force_activate_shortcut: "Ctrl+Shift+Tab".into(),
            dictation_live_preview: true,
            dictation_use_screen_context: false,
            dictation_use_visible_context: false,
            dictation_use_meeting_memory: false,
            dictation_use_screen_memory: false,
            dictation_composition_built_in_model_id: String::new(),
            github_star_dismissed: false,
            github_star_summary_completed: false,
            github_star_active_days: Vec::new(),
            autocomplete_default_adopted: false,
            dismissed_default_model_upgrade_key: String::new(),
            pane_widths: Default::default(),
            settings_page: String::new(),
            other: serde_json::Map::new(),
        }
    }
}

impl Settings {
    pub fn learns_from_dictation(&self) -> bool {
        self.ask_memory_enabled
            && self.personal_learning_enabled
            && self.personal_learning_from_dictation
    }

    pub fn dreaming_first_eligible_day_key(&self) -> Option<&str> {
        self.other
            .get(DREAMING_FIRST_ELIGIBLE_KEY)
            .and_then(serde_json::Value::as_str)
            .filter(|key| !key.is_empty())
    }

    pub fn set_dreaming_first_eligible_day_key(&mut self, key: Option<String>) {
        match key {
            Some(key) => {
                self.other.insert(
                    DREAMING_FIRST_ELIGIBLE_KEY.to_string(),
                    serde_json::Value::String(key),
                );
            }
            None => {
                self.other.remove(DREAMING_FIRST_ELIGIBLE_KEY);
            }
        }
    }

    pub fn normalize_dreaming_boundary(&mut self, today: chrono::NaiveDate) -> bool {
        if self.dreaming_enabled {
            if self.dreaming_first_eligible_day_key().is_some() {
                return false;
            }
            let yesterday = today - chrono::Duration::days(1);
            self.set_dreaming_first_eligible_day_key(Some(
                yesterday.format("%Y-%m-%d").to_string(),
            ));
            true
        } else {
            if self.dreaming_first_eligible_day_key().is_none()
                && !self.other.contains_key(DREAMING_FIRST_ELIGIBLE_KEY)
            {
                return false;
            }
            self.set_dreaming_first_eligible_day_key(None);
            true
        }
    }

    pub fn load(path: &Path) -> Self {
        let Ok(bytes) = std::fs::read(path) else {
            return Self::default();
        };
        let raw_keys: Option<HashSet<String>> = serde_json::from_slice::<serde_json::Value>(&bytes)
            .ok()
            .and_then(|value| value.as_object().map(|obj| obj.keys().cloned().collect()));
        let mut settings = match serde_json::from_slice::<Settings>(&bytes) {
            Ok(settings) => settings,
            Err(_) => Self::load_field_by_field(&bytes),
        };
        if let Some(keys) = raw_keys {
            if !keys.contains("cotypingUseVisibleContext") {
                settings.cotyping_use_visible_context = false;
            }
            if !keys.contains("cotypingUseWindowText") {
                settings.cotyping_use_window_text = false;
            }
        }
        settings.retention_days = if settings.retention_days == 0 {
            14
        } else {
            settings.retention_days.clamp(1, 3650)
        };
        settings.screenshot_interval_minutes =
            settings.screenshot_interval_minutes.clamp(0.5, 60.0);
        settings.cotyping_selection_synonyms_delay_ms = settings
            .cotyping_selection_synonyms_delay_ms
            .clamp(200, 2_000);
        settings
    }

    fn load_field_by_field(bytes: &[u8]) -> Self {
        let Ok(serde_json::Value::Object(stored)) =
            serde_json::from_slice::<serde_json::Value>(bytes)
        else {
            return Self::default();
        };
        let serde_json::Value::Object(mut merged) =
            serde_json::to_value(Self::default()).expect("settings serialize")
        else {
            return Self::default();
        };
        for (key, value) in stored {
            let mut candidate = merged.clone();
            candidate.insert(key.clone(), value.clone());
            if serde_json::from_value::<Settings>(serde_json::Value::Object(candidate)).is_ok() {
                merged.insert(key, value);
            } else {
                log::warn!("settings.json: ignoring unreadable value for {key}");
            }
        }
        serde_json::from_value(serde_json::Value::Object(merged)).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let json = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        crate::library::write_atomic(path, &json)
    }

    pub fn effective_agent_reasoning_level(&self) -> ReasoningLevel {
        self.agent_reasoning_level
            .unwrap_or(self.think_reasoning_level)
    }

    pub fn think_is_local(&self) -> bool {
        match self.summarizer_backend {
            SummarizerBackend::BuiltIn => true,
            SummarizerBackend::Ollama => crate::access::is_loopback_url(&self.ollama_base_url),
            SummarizerBackend::OpenAICompatible => {
                crate::access::is_loopback_url(&self.openai_base_url)
            }
            SummarizerBackend::ChatGptPlan
            | SummarizerBackend::ClaudePlan
            | SummarizerBackend::AntigravityPlan
            | SummarizerBackend::GeminiPlan => false,
        }
    }

    pub fn think_plan(&self) -> Option<SubscriptionPlan> {
        SubscriptionPlan::for_backend(self.summarizer_backend)
    }

    pub fn excluded_app_list(&self) -> Vec<String> {
        split_list(&self.excluded_apps)
    }

    pub fn coding_agent_excluded_folder_list(&self) -> Vec<String> {
        self.coding_agent_excluded_folders
            .split(',')
            .map(str::trim)
            .filter(|folder| !folder.is_empty())
            .map(str::to_string)
            .collect()
    }

    pub fn coding_agent_evidence_active(&self) -> bool {
        self.coding_agent_evidence_enabled && self.coding_agent_evidence_confirmed
    }

    pub fn enabled_coding_agents(&self) -> Vec<crate::coding_agents::CodingAgentKind> {
        use crate::coding_agents::CodingAgentKind::{Antigravity, ClaudeCode, Codex, T3Code};
        if !self.coding_agent_evidence_active() {
            return Vec::new();
        }
        [
            (ClaudeCode, self.coding_agent_reads_claude_code),
            (Codex, self.coding_agent_reads_codex),
            (Antigravity, self.coding_agent_reads_antigravity),
            (T3Code, self.coding_agent_reads_t3_code),
        ]
        .into_iter()
        .filter_map(|(agent, reads)| reads.then_some(agent))
        .collect()
    }

    pub fn coding_agent_note_agents(&self) -> Vec<crate::coding_agents::CodingAgentKind> {
        use crate::coding_agents::CodingAgentKind::{ClaudeCode, Codex};
        if !self.coding_agent_notes_enabled {
            return Vec::new();
        }
        [
            (ClaudeCode, self.coding_agent_reads_claude_code),
            (Codex, self.coding_agent_reads_codex),
        ]
        .into_iter()
        .filter_map(|(agent, reads)| reads.then_some(agent))
        .collect()
    }

    pub fn excluded_domain_list(&self) -> Vec<String> {
        split_list(&self.excluded_screen_domains)
    }

    pub fn cotyping_excluded_app_list(&self) -> Vec<String> {
        split_list(&self.cotyping_excluded_apps)
    }

    pub fn cotyping_excluded_domain_list(&self) -> Vec<String> {
        split_list(&self.cotyping_excluded_domains)
    }
}

pub fn split_list(raw: &str) -> Vec<String> {
    raw.split([',', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdditionalCallApp {
    pub identifier: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl AdditionalCallApp {
    pub fn detector_key(&self) -> Option<String> {
        let identifier = self.identifier.trim();
        let key = normalized_executable_name(identifier);
        (!identifier.contains(['/', '\\'])
            && !key.is_empty()
            && key != "lokalbot"
            && !starts_other_apps(&key))
        .then_some(key)
    }

    pub fn display_name(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.identifier)
    }
}

pub fn starts_other_apps(key: &str) -> bool {
    matches!(
        key,
        "explorer"
            | "cmd"
            | "powershell"
            | "powershell_ise"
            | "pwsh"
            | "windowsterminal"
            | "wt"
            | "conhost"
            | "openconsole"
            | "svchost"
            | "services"
            | "wininit"
            | "winlogon"
            | "userinit"
            | "sihost"
            | "runtimebroker"
            | "dllhost"
            | "rundll32"
            | "taskhostw"
            | "taskmgr"
            | "applicationframehost"
            | "startmenuexperiencehost"
            | "shellexperiencehost"
            | "searchhost"
            | "wsl"
            | "wslhost"
            | "bash"
            | "sh"
            | "dash"
            | "zsh"
            | "fish"
            | "mintty"
            | "systemd"
            | "init"
            | "sshd"
            | "sudo"
            | "gnome-shell"
            | "gnome-session-binary"
            | "gnome-terminal-server"
            | "plasmashell"
            | "kwin_x11"
            | "kwin_wayland"
            | "krunner"
            | "konsole"
            | "kitty"
            | "alacritty"
            | "xterm"
            | "wezterm-gui"
            | "tmux"
            | "screen"
    )
}

pub fn normalized_executable_name(name: &str) -> String {
    let lower = name.to_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_string()
}

fn deserialize_call_apps<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<AdditionalCallApp>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum SavedApps {
        List(Vec<AdditionalCallApp>),
        Legacy(String),
    }

    let mut apps = match SavedApps::deserialize(deserializer)? {
        SavedApps::List(apps) => apps,
        SavedApps::Legacy(raw) => split_list(&raw)
            .into_iter()
            .map(|identifier| AdditionalCallApp {
                identifier,
                name: None,
            })
            .collect(),
    };
    let mut seen = HashSet::new();
    apps.retain(|app| app.detector_key().is_some_and(|key| seen.insert(key)));
    Ok(apps)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShadowLiveModel {
    #[serde(rename = "qwen3.5-2b")]
    Compact,
    #[serde(rename = "qwen4-35b-a3b")]
    Qwen4,
    #[default]
    #[serde(rename = "automatic", other)]
    Automatic,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppTheme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextSize {
    Small,
    #[default]
    Standard,
    Large,
    Larger,
    Largest,
}

impl TextSize {
    pub fn scale(self) -> f32 {
        match self {
            TextSize::Small => 0.93,
            TextSize::Standard => 1.0,
            TextSize::Large => 1.1,
            TextSize::Larger => 1.2,
            TextSize::Largest => 1.35,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutoRecordMode {
    #[serde(rename = "Record automatically")]
    Automatic,
    #[default]
    #[serde(rename = "Ask via notification")]
    Ask,
    #[serde(rename = "Never auto-record")]
    Manual,
}

impl AutoRecordMode {
    pub const ALL: [AutoRecordMode; 3] = [Self::Automatic, Self::Ask, Self::Manual];

    pub fn label(self) -> &'static str {
        match self {
            Self::Automatic => "Record automatically",
            Self::Ask => "Ask via notification",
            Self::Manual => "Never auto-record",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NoteTemplate {
    #[default]
    Meeting,
    Lecture,
    StudyGuide,
    Podcast,
    Freeform,
}

impl NoteTemplate {
    pub const ALL: [NoteTemplate; 5] = [
        Self::Meeting,
        Self::Lecture,
        Self::StudyGuide,
        Self::Podcast,
        Self::Freeform,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Meeting => "Meeting",
            Self::Lecture => "Lecture",
            Self::StudyGuide => "Study guide",
            Self::Podcast => "Podcast / interview",
            Self::Freeform => "Free-form",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GenerationBudget {
    Conservative,
    #[default]
    Standard,
    Generous,
    Unlimited,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExportFormat {
    #[default]
    Markdown,
    Obsidian,
    Logseq,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SummarizerBackend {
    #[default]
    #[serde(rename = "Built-in (no setup)")]
    BuiltIn,
    #[serde(rename = "Ollama")]
    Ollama,
    #[serde(rename = "OpenAI-compatible server")]
    OpenAICompatible,
    #[serde(rename = "ChatGPT plan")]
    ChatGptPlan,
    #[serde(rename = "Claude plan")]
    ClaudePlan,
    #[serde(rename = "Antigravity plan")]
    AntigravityPlan,
    #[serde(rename = "Gemini plan")]
    GeminiPlan,
}

impl SummarizerBackend {
    pub const ALL: [SummarizerBackend; 7] = [
        Self::BuiltIn,
        Self::Ollama,
        Self::OpenAICompatible,
        Self::ChatGptPlan,
        Self::ClaudePlan,
        Self::AntigravityPlan,
        Self::GeminiPlan,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::BuiltIn => "Built-in (no setup)",
            Self::Ollama => "Ollama",
            Self::OpenAICompatible => "OpenAI-compatible server",
            Self::ChatGptPlan => "ChatGPT plan",
            Self::ClaudePlan => "Claude plan",
            Self::AntigravityPlan => "Antigravity plan",
            Self::GeminiPlan => "Gemini plan",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SubscriptionPlan {
    ChatGpt,
    Claude,
    Antigravity,
    Gemini,
}

impl SubscriptionPlan {
    pub const ALL: [SubscriptionPlan; 4] =
        [Self::ChatGpt, Self::Claude, Self::Antigravity, Self::Gemini];

    pub fn for_backend(backend: SummarizerBackend) -> Option<Self> {
        match backend {
            SummarizerBackend::ChatGptPlan => Some(Self::ChatGpt),
            SummarizerBackend::ClaudePlan => Some(Self::Claude),
            SummarizerBackend::AntigravityPlan => Some(Self::Antigravity),
            SummarizerBackend::GeminiPlan => Some(Self::Gemini),
            SummarizerBackend::BuiltIn
            | SummarizerBackend::Ollama
            | SummarizerBackend::OpenAICompatible => None,
        }
    }

    pub fn backend(self) -> SummarizerBackend {
        match self {
            Self::ChatGpt => SummarizerBackend::ChatGptPlan,
            Self::Claude => SummarizerBackend::ClaudePlan,
            Self::Antigravity => SummarizerBackend::AntigravityPlan,
            Self::Gemini => SummarizerBackend::GeminiPlan,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::ChatGpt => "ChatGPT plan",
            Self::Claude => "Claude plan",
            Self::Antigravity => "Antigravity plan",
            Self::Gemini => "Gemini plan",
        }
    }

    pub fn provider_name(self) -> &'static str {
        match self {
            Self::ChatGpt => "OpenAI",
            Self::Claude => "Anthropic",
            Self::Antigravity | Self::Gemini => "Google",
        }
    }

    pub fn destination_host(self) -> &'static str {
        match self {
            Self::ChatGpt => "api.openai.com",
            Self::Claude => "api.anthropic.com",
            Self::Antigravity => "antigravity.google",
            Self::Gemini => "cloudcode-pa.googleapis.com",
        }
    }

    pub fn consent_key(self) -> &'static str {
        match self {
            Self::ChatGpt => "chatgpt-plan://api.openai.com",
            Self::Claude => "claude-plan://api.anthropic.com",
            Self::Antigravity => "antigravity-plan://antigravity.google",
            Self::Gemini => "gemini-plan://cloudcode-pa.googleapis.com",
        }
    }

    pub fn manage_usage_url(self) -> &'static str {
        match self {
            Self::ChatGpt => "https://chatgpt.com/settings/usage",
            Self::Claude => "https://claude.ai/settings/usage",
            Self::Antigravity => "https://antigravity.google/docs/plans",
            Self::Gemini => "https://one.google.com/ai",
        }
    }

    pub fn for_consent_key(key: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|plan| plan.consent_key().eq_ignore_ascii_case(key.trim()))
    }

    pub fn is_approved(self, settings: &Settings) -> bool {
        settings
            .approved_remote_inference_origins
            .iter()
            .any(|entry| entry.eq_ignore_ascii_case(self.consent_key()))
    }

    pub fn set_approved(self, settings: &mut Settings, approved: bool) {
        settings
            .approved_remote_inference_origins
            .retain(|entry| !entry.eq_ignore_ascii_case(self.consent_key()));
        if approved {
            settings
                .approved_remote_inference_origins
                .push(self.consent_key().to_string());
        }
    }

    pub fn model(self, settings: &Settings) -> &str {
        match self {
            Self::ChatGpt => settings.chatgpt_plan_model.trim(),
            Self::Claude => settings.claude_plan_model.trim(),
            Self::Antigravity => settings.antigravity_plan_model.trim(),
            Self::Gemini => settings.gemini_plan_model.trim(),
        }
    }

    pub fn approval_required_message(self) -> String {
        format!(
            "Allow sending context to {} with your {} under Settings → Models → Think before Think uses it.",
            self.provider_name(),
            self.title()
        )
    }

    pub fn approval_display_name(entry: &str) -> String {
        match Self::for_consent_key(entry) {
            Some(plan) => format!("{} · {}", plan.title(), plan.destination_host()),
            None => entry.to_string(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OpenRouterDataPolicy {
    #[default]
    PrivateOnly,
    AccountPolicy,
}

impl OpenRouterDataPolicy {
    pub const ALL: [OpenRouterDataPolicy; 2] = [Self::PrivateOnly, Self::AccountPolicy];

    pub fn data_collection(self) -> &'static str {
        match self {
            Self::PrivateOnly => "deny",
            Self::AccountPolicy => "allow",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::PrivateOnly => "Private endpoints only (Recommended)",
            Self::AccountPolicy => "Follow my OpenRouter privacy settings",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReasoningLevel {
    #[default]
    Automatic,
    Off,
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

impl ReasoningLevel {
    pub fn budget_tokens(self) -> Option<u32> {
        match self {
            Self::Automatic => None,
            Self::Off => Some(0),
            Self::Minimal => Some(256),
            Self::Low => Some(512),
            Self::Medium => Some(4096),
            Self::High => Some(8192),
            Self::Xhigh => Some(16_384),
            Self::Max => Some(24_576),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DictationIntent {
    #[default]
    Transcribe,
    Compose,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DictationTriggerMode {
    #[default]
    #[serde(rename = "Push to talk")]
    PushToTalk,
    Toggle,
    #[serde(rename = "Tap or hold")]
    TapOrHold,
}

impl DictationTriggerMode {
    pub const ALL: [DictationTriggerMode; 3] = [Self::PushToTalk, Self::Toggle, Self::TapOrHold];

    pub fn label(self) -> &'static str {
        match self {
            Self::PushToTalk => "Push to talk",
            Self::Toggle => "Toggle",
            Self::TapOrHold => "Tap or hold",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DictationOutputMode {
    #[default]
    #[serde(rename = "Paste into focused app")]
    Paste,
    #[serde(rename = "Copy to clipboard")]
    Clipboard,
    #[serde(rename = "Show in LokalBot")]
    ShowInApp,
}

impl DictationOutputMode {
    pub const ALL: [DictationOutputMode; 3] = [Self::Paste, Self::Clipboard, Self::ShowInApp];

    pub fn label(self) -> &'static str {
        match self {
            Self::Paste => "Paste into focused app",
            Self::Clipboard => "Copy to clipboard",
            Self::ShowInApp => "Show in LokalBot",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AcceptGranularity {
    #[default]
    Word,
    Phrase,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DailyMemoryExportFormat {
    #[default]
    Markdown,
    Obsidian,
    Logseq,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MemoryRoutineKind {
    PostMeetingFollowUp,
    DailyStandup,
    WeeklyWorkLog,
    UnfinishedActions,
    LocalJournal,
}

impl MemoryRoutineKind {
    pub const ALL: [MemoryRoutineKind; 5] = [
        Self::PostMeetingFollowUp,
        Self::DailyStandup,
        Self::WeeklyWorkLog,
        Self::UnfinishedActions,
        Self::LocalJournal,
    ];
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModelDownloadSource {
    #[default]
    HuggingFace,
    HfMirror,
    ModelScope,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CotypingBackend {
    #[default]
    OnDevice,
    ThinkServer,
    Server,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CotypingServerRequestStyle {
    #[default]
    Automatic,
    TextCompletion,
    Chat,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "i32", into = "i32")]
pub enum CotypingAcceptKey {
    #[default]
    Tab,
    RightArrow,
}

impl From<CotypingAcceptKey> for i32 {
    fn from(key: CotypingAcceptKey) -> i32 {
        match key {
            CotypingAcceptKey::Tab => 48,
            CotypingAcceptKey::RightArrow => 124,
        }
    }
}

impl TryFrom<i32> for CotypingAcceptKey {
    type Error = String;

    fn try_from(code: i32) -> Result<Self, String> {
        match code {
            48 => Ok(Self::Tab),
            124 => Ok(Self::RightArrow),
            other => Err(format!("unknown accept key {other}")),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "i32", into = "i32")]
pub enum CotypingFullAcceptKey {
    Backtick,
    RightArrow,
    #[default]
    DoubleTap,
    Off,
}

impl From<CotypingFullAcceptKey> for i32 {
    fn from(key: CotypingFullAcceptKey) -> i32 {
        match key {
            CotypingFullAcceptKey::Backtick => 50,
            CotypingFullAcceptKey::RightArrow => 124,
            CotypingFullAcceptKey::DoubleTap => -2,
            CotypingFullAcceptKey::Off => -1,
        }
    }
}

impl TryFrom<i32> for CotypingFullAcceptKey {
    type Error = String;

    fn try_from(code: i32) -> Result<Self, String> {
        match code {
            50 => Ok(Self::Backtick),
            124 => Ok(Self::RightArrow),
            -2 => Ok(Self::DoubleTap),
            -1 => Ok(Self::Off),
            other => Err(format!("unknown full-accept key {other}")),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CotypingEscapeBehavior {
    #[default]
    Pause,
    PassThrough,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CotypingAppMode {
    #[default]
    Default,
    Enabled,
    Disabled,
}

impl CotypingAppMode {
    pub const ALL: [CotypingAppMode; 3] = [Self::Default, Self::Enabled, Self::Disabled];

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Enabled => "Enabled",
            Self::Disabled => "Disabled",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CotypingAppOverride {
    pub app_identifier: String,
    pub display_name: String,
    #[serde(default)]
    pub mode: CotypingAppMode,
    #[serde(default)]
    pub complete_in_code_editors: bool,
    #[serde(default)]
    pub complete_in_terminal: bool,
}

impl CotypingAppOverride {
    pub fn matches(&self, app_name: &str, app_id: &str) -> bool {
        let needle = self.app_identifier.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return false;
        }
        let id = app_id.trim().to_ascii_lowercase();
        if !id.is_empty()
            && (id == needle
                || id.starts_with(&format!("{needle}."))
                || normalized_executable_name(&id) == normalized_executable_name(&needle))
        {
            return true;
        }
        let name = app_name.trim().to_ascii_lowercase();
        !name.is_empty()
            && (name == needle
                || normalized_executable_name(&name) == normalized_executable_name(&needle))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shadow_live_model_round_trips_without_enabling_access() {
        for data in [r#"{}"#, r#"{"shadowLiveModel":"future"}"#] {
            let settings: Settings = serde_json::from_str(data).unwrap();
            assert_eq!(settings.shadow_live_model, ShadowLiveModel::Automatic);
        }
        for key in ["automatic", "qwen3.5-2b", "qwen4-35b-a3b"] {
            let settings: Settings =
                serde_json::from_value(serde_json::json!({"shadowLiveModel":key})).unwrap();
            assert!(!settings.shadow_live_enabled && !settings.shadow_local_enabled);
            assert!(!settings.shadow_control_enabled && !settings.shadow_meetings_enabled);
            assert_eq!(
                serde_json::to_value(settings).unwrap()["shadowLiveModel"],
                key
            );
        }
    }

    #[test]
    fn migrates_legacy_call_apps_and_round_trips_selected_names() {
        let mut settings: Settings = serde_json::from_str(
            r#"{"additionalCallApps":"Brand Client.exe, BRAND CLIENT, Bad/Client.exe, OldClient.exe"}"#,
        ).unwrap();
        assert_eq!(settings.additional_call_apps.len(), 2);
        assert_eq!(
            settings.additional_call_apps[0].display_name(),
            "Brand Client.exe"
        );
        settings
            .additional_call_apps
            .retain(|app| app.detector_key().as_deref() != Some("oldclient"));
        settings.additional_call_apps.push(AdditionalCallApp {
            identifier: "Other, Client.exe".into(),
            name: Some("Corporate Calls".into()),
        });
        let restored: Settings =
            serde_json::from_value(serde_json::to_value(&settings).unwrap()).unwrap();
        assert_eq!(restored.additional_call_apps, settings.additional_call_apps);
        assert_eq!(
            restored.additional_call_apps[1].detector_key().as_deref(),
            Some("other, client")
        );
    }

    #[test]
    fn shells_and_system_hosts_never_become_call_apps() {
        let settings: Settings = serde_json::from_str(
            r#"{"additionalCallApps":[{"identifier":"explorer.exe"},{"identifier":"CMD.EXE"},{"identifier":"pwsh.exe"},{"identifier":"WindowsTerminal.exe"},{"identifier":"bash"},{"identifier":"eXpressHelper.exe"}]}"#,
        )
        .unwrap();
        let keys: Vec<_> = settings
            .additional_call_apps
            .iter()
            .filter_map(AdditionalCallApp::detector_key)
            .collect();
        assert_eq!(keys, ["expresshelper"]);
    }

    #[test]
    fn each_enabled_period_of_the_overnight_review_has_a_start() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 10, 20).unwrap();
        let mut settings = Settings::default();
        assert!(settings.dreaming_enabled, "on by default, as on the Mac");
        assert!(settings.normalize_dreaming_boundary(today));
        assert_eq!(
            settings.dreaming_first_eligible_day_key(),
            Some("2026-10-19")
        );
        assert!(!settings.normalize_dreaming_boundary(today));
        let json = serde_json::to_value(&settings).unwrap();
        assert_eq!(json["dreamingFirstEligibleDayKey"], "2026-10-19");

        settings.dreaming_enabled = false;
        assert!(settings.normalize_dreaming_boundary(today));
        assert_eq!(settings.dreaming_first_eligible_day_key(), None);
        assert!(
            serde_json::to_value(&settings)
                .unwrap()
                .get("dreamingFirstEligibleDayKey")
                .is_none()
        );
        assert!(!settings.normalize_dreaming_boundary(today));
    }

    #[test]
    fn the_macs_boundary_is_read_and_kept() {
        let settings: Settings =
            serde_json::from_str(r#"{"dreamingFirstEligibleDayKey":"2026-09-01"}"#).unwrap();
        assert_eq!(
            settings.dreaming_first_eligible_day_key(),
            Some("2026-09-01")
        );
    }

    #[test]
    fn dictation_reads_no_window_until_the_person_chooses_it() {
        assert!(!Settings::default().dictation_use_screen_context);
        let missing: Settings = serde_json::from_str("{}").unwrap();
        assert!(!missing.dictation_use_screen_context);
        for saved in [true, false] {
            let json = format!(r#"{{"dictationUseScreenContext":{saved}}}"#);
            let settings: Settings = serde_json::from_str(&json).unwrap();
            assert_eq!(settings.dictation_use_screen_context, saved);
        }
    }

    #[test]
    fn defaults_round_trip() {
        let json = serde_json::to_string(&Settings::default()).unwrap();
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back, Settings::default());
        assert!(json.contains("\"autoRecordMode\":\"Ask via notification\""));
        assert!(json.contains("\"builtInModelID\":\"qwen3.5-4b-lokalbot-v4\""));
        assert!(json.contains("\"unifiedInferenceEnabled\":true"));
    }

    #[test]
    fn unified_inference_defaults_on_and_preserves_opt_out_with_the_mac_key() {
        let older: Settings = serde_json::from_str("{}").unwrap();
        assert!(older.unified_inference_enabled);
        for saved in [false, true] {
            let json = serde_json::json!({"unifiedInferenceEnabled": saved});
            let settings: Settings = serde_json::from_value(json).unwrap();
            assert_eq!(settings.unified_inference_enabled, saved);
            assert_eq!(
                serde_json::to_value(&settings).unwrap()["unifiedInferenceEnabled"],
                saved
            );
        }
    }

    #[test]
    fn one_unreadable_value_does_not_reset_the_other_settings() {
        let stored = serde_json::json!({
            "agentReasoningLevel": "a level from a newer build",
            "semanticSearchEnabled": !Settings::default().semantic_search_enabled,
            "companionAcceptsRecordings": "not a bool",
            "aKeyOnlyTheMacWrites": {"kept": true},
        });
        let loaded = Settings::load_field_by_field(&serde_json::to_vec(&stored).unwrap());

        assert_eq!(loaded.agent_reasoning_level, None);
        assert_eq!(
            loaded.semantic_search_enabled,
            !Settings::default().semantic_search_enabled,
            "a readable setting beside the unreadable ones still loads"
        );
        assert_eq!(
            loaded.companion_accepts_recordings,
            Settings::default().companion_accepts_recordings
        );
        assert_eq!(
            loaded.other.get("aKeyOnlyTheMacWrites"),
            Some(&serde_json::json!({"kept": true})),
            "keys this port doesn't model survive"
        );
    }

    #[test]
    fn accepting_recordings_is_on_by_default_and_round_trips_with_the_mac_key() {
        let older: Settings = serde_json::from_str("{}").unwrap();
        assert!(older.companion_accepts_recordings);

        let off = Settings {
            companion_accepts_recordings: false,
            ..Settings::default()
        };
        let json = serde_json::to_value(&off).unwrap();
        assert_eq!(json["companionAcceptsRecordings"], false);
        let back: Settings = serde_json::from_value(json).unwrap();
        assert!(!back.companion_accepts_recordings);
    }

    #[test]
    fn provider_choices_round_trip_with_the_mac_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            r#"{"summarizerBackend":"Claude plan","claudePlanModel":"sonnet","chatGPTPlanModel":"gpt-5.5","chatGPTPlanNoticeAcknowledged":true,"openRouterDataPolicy":"accountPolicy","approvedRemoteInferenceOrigins":["claude-plan://api.anthropic.com","https://openrouter.ai"],"diarizationModel":"nemotron3"}"#,
        )
        .unwrap();
        let settings = Settings::load(&path);
        assert_eq!(settings.summarizer_backend, SummarizerBackend::ClaudePlan);
        assert_eq!(settings.claude_plan_model, "sonnet");
        assert_eq!(settings.chatgpt_plan_model, "gpt-5.5");
        assert!(settings.chatgpt_plan_notice_acknowledged);
        assert_eq!(
            settings.open_router_data_policy,
            OpenRouterDataPolicy::AccountPolicy
        );
        assert_eq!(settings.think_plan(), Some(SubscriptionPlan::Claude));
        assert!(!settings.think_is_local());
        assert!(SubscriptionPlan::Claude.is_approved(&settings));
        assert!(!SubscriptionPlan::ChatGpt.is_approved(&settings));
        settings.save(&path).unwrap();
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["summarizerBackend"], "Claude plan");
        assert_eq!(saved["claudePlanModel"], "sonnet");
        assert_eq!(saved["chatGPTPlanModel"], "gpt-5.5");
        assert_eq!(saved["chatGPTPlanNoticeAcknowledged"], true);
        assert_eq!(saved["openRouterDataPolicy"], "accountPolicy");

        let fresh = serde_json::to_value(Settings::default()).unwrap();
        assert_eq!(fresh["openRouterDataPolicy"], "privateOnly");
        assert_eq!(
            Settings::default()
                .open_router_data_policy
                .data_collection(),
            "deny"
        );
        std::fs::write(&path, r#"{"summarizerBackend":"ChatGPT plan"}"#).unwrap();
        let older = Settings::load(&path);
        assert_eq!(older.summarizer_backend, SummarizerBackend::ChatGptPlan);
        assert_eq!(
            older.open_router_data_policy,
            OpenRouterDataPolicy::PrivateOnly
        );
        std::fs::write(&path, r#"{"openRouterDataPolicy":"sometimes"}"#).unwrap();
        assert_eq!(
            Settings::load(&path).open_router_data_policy,
            OpenRouterDataPolicy::PrivateOnly
        );

        std::fs::write(
            &path,
            r#"{"summarizerBackend":"Antigravity plan","antigravityPlanModel":"gemini-4-neon","geminiPlanModel":"gemini-2.5-pro","approvedRemoteInferenceOrigins":["antigravity-plan://antigravity.google"]}"#,
        )
        .unwrap();
        let agy = Settings::load(&path);
        assert_eq!(agy.summarizer_backend, SummarizerBackend::AntigravityPlan);
        assert_eq!(agy.antigravity_plan_model, "gemini-4-neon");
        assert_eq!(agy.gemini_plan_model, "gemini-2.5-pro");
        assert_eq!(agy.think_plan(), Some(SubscriptionPlan::Antigravity));
        assert!(!agy.think_is_local());
        assert!(SubscriptionPlan::Antigravity.is_approved(&agy));
        assert!(!SubscriptionPlan::Gemini.is_approved(&agy));
        assert_eq!(SubscriptionPlan::Antigravity.model(&agy), "gemini-4-neon");
        assert_eq!(SubscriptionPlan::Gemini.model(&agy), "gemini-2.5-pro");
        agy.save(&path).unwrap();
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["summarizerBackend"], "Antigravity plan");
        assert_eq!(saved["antigravityPlanModel"], "gemini-4-neon");
        assert_eq!(saved["geminiPlanModel"], "gemini-2.5-pro");

        std::fs::write(&path, r#"{"summarizerBackend":"Gemini plan"}"#).unwrap();
        let gemini = Settings::load(&path);
        assert_eq!(gemini.summarizer_backend, SummarizerBackend::GeminiPlan);
        assert_eq!(gemini.think_plan(), Some(SubscriptionPlan::Gemini));
        assert!(!gemini.think_is_local());
    }

    #[test]
    fn plan_approval_is_its_own_entry() {
        let mut settings = Settings {
            approved_remote_inference_origins: vec!["https://api.openai.com".into()],
            ..Settings::default()
        };
        assert!(!SubscriptionPlan::ChatGpt.is_approved(&settings));
        SubscriptionPlan::ChatGpt.set_approved(&mut settings, true);
        SubscriptionPlan::ChatGpt.set_approved(&mut settings, true);
        assert_eq!(
            settings.approved_remote_inference_origins,
            vec![
                "https://api.openai.com".to_string(),
                "chatgpt-plan://api.openai.com".to_string()
            ]
        );
        assert!(
            crate::access::remote_block_reason(
                "https://api.openai.com/v1",
                &["chatgpt-plan://api.openai.com".to_string()]
            )
            .is_some()
        );
        assert_eq!(
            SubscriptionPlan::approval_display_name("chatgpt-plan://api.openai.com"),
            "ChatGPT plan · api.openai.com"
        );
        assert_eq!(
            SubscriptionPlan::approval_display_name("https://openrouter.ai"),
            "https://openrouter.ai"
        );
        SubscriptionPlan::ChatGpt.set_approved(&mut settings, false);
        assert_eq!(
            settings.approved_remote_inference_origins,
            vec!["https://api.openai.com".to_string()]
        );
        for plan in SubscriptionPlan::ALL {
            assert_eq!(SubscriptionPlan::for_backend(plan.backend()), Some(plan));
            assert_eq!(
                SubscriptionPlan::for_consent_key(plan.consent_key()),
                Some(plan)
            );
            assert!(
                crate::access::remote_block_reason(
                    &format!("https://{}", plan.destination_host()),
                    &[plan.consent_key().to_string()]
                )
                .is_some(),
                "plan approval must not cover HTTPS API requests to {}",
                plan.destination_host()
            );
        }
        assert_eq!(
            SubscriptionPlan::approval_display_name("antigravity-plan://antigravity.google"),
            "Antigravity plan · antigravity.google"
        );
        assert_eq!(
            SubscriptionPlan::approval_display_name("gemini-plan://cloudcode-pa.googleapis.com"),
            "Gemini plan · cloudcode-pa.googleapis.com"
        );
    }

    #[test]
    fn a_bad_field_does_not_reset_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            r#"{"retentionDays": "fourteen", "trackingEnabled": false, "dayDigestHour": 9}"#,
        )
        .unwrap();
        let settings = Settings::load(&path);
        assert_eq!(settings.retention_days, 14);
        assert!(!settings.tracking_enabled);
        assert_eq!(settings.day_digest_hour, 9);
    }

    #[test]
    fn interface_language_survives_an_existing_library_upgrade() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, r#"{"appLanguage":"sr-Latn","summaryLanguage":"de","trackingEnabled":false,"recordSystemAudio":false,"quickRecallShortcut":"Ctrl+Shift+Space"}"#).unwrap();
        let settings = Settings::load(&path);
        settings.save(&path).unwrap();
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["appLanguage"], "sr-Latn");
        assert_eq!(saved["summaryLanguage"], "de");
        assert_eq!(saved["trackingEnabled"], false);
        assert_eq!(saved["recordSystemAudio"], false);
        assert_eq!(saved["quickRecallShortcut"], "Ctrl+Shift+Space");

        std::fs::write(&path, r#"{"summaryLanguage":"ja","trackingEnabled":false}"#).unwrap();
        let older = Settings::load(&path);
        let upgraded = serde_json::to_value(&older).unwrap();
        assert_eq!(upgraded["appLanguage"], "system");
        assert_eq!(upgraded["summaryLanguage"], "ja");
        assert_eq!(upgraded["trackingEnabled"], false);
        assert_eq!(
            Settings::load(&path),
            older,
            "loading does not rewrite an older library"
        );
    }

    #[test]
    fn saving_keeps_keys_this_port_does_not_model() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        for raw in [
            r#"{"graniteSpeechModel":{"repository":"ibm/granite"},"cotypingInProcessRuntime":false}"#,
            r#"{"graniteSpeechModel":{"repository":"ibm/granite"},"cotypingInProcessRuntime":false,"retentionDays":"soon"}"#,
        ] {
            std::fs::write(&path, raw).unwrap();
            Settings::load(&path).save(&path).unwrap();
            let saved: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(saved["graniteSpeechModel"]["repository"], "ibm/granite");
            assert_eq!(saved["cotypingInProcessRuntime"], false);
        }
    }

    #[test]
    fn the_macs_key_codes_and_enums_decode() {
        let settings: Settings = serde_json::from_str(
            r#"{"cotypingAcceptKey":124,"cotypingFullAcceptKey":-1,"cotypingEscapeBehavior":"passThrough","cotypingBackend":"thinkServer","modelDownloadSource":"hfMirror","dailyMemoryExportFormat":"Logseq","enabledMemoryRoutines":["dailyStandup"],"remoteTranscriptionBaseURL":"http://127.0.0.1:9000/v1"}"#,
        )
        .unwrap();
        assert_eq!(settings.cotyping_accept_key, CotypingAcceptKey::RightArrow);
        assert_eq!(
            settings.cotyping_full_accept_key,
            CotypingFullAcceptKey::Off
        );
        assert_eq!(
            settings.cotyping_escape_behavior,
            CotypingEscapeBehavior::PassThrough
        );
        assert_eq!(settings.cotyping_backend, CotypingBackend::ThinkServer);
        assert_eq!(
            settings.model_download_source,
            ModelDownloadSource::HfMirror
        );
        assert_eq!(
            settings.daily_memory_export_format,
            DailyMemoryExportFormat::Logseq
        );
        assert_eq!(
            settings.enabled_memory_routines,
            vec![MemoryRoutineKind::DailyStandup]
        );
        assert_eq!(
            settings.remote_transcription_base_url,
            "http://127.0.0.1:9000/v1"
        );

        let defaults = Settings::default();
        assert!(!defaults.cotyping_tab_moves_to_next_field);
        assert!(defaults.cotyping_pause_in_low_power_mode);

        let custom: Settings = serde_json::from_str(
            r#"{"cotypingFullAcceptKey":-2,"cotypingTabMovesToNextField":true,"cotypingPauseInLowPowerMode":false}"#,
        )
        .unwrap();
        assert_eq!(
            custom.cotyping_full_accept_key,
            CotypingFullAcceptKey::DoubleTap
        );
        assert!(custom.cotyping_tab_moves_to_next_field);
        assert!(!custom.cotyping_pause_in_low_power_mode);
        let roundtrip = serde_json::to_value(&custom).unwrap();
        assert_eq!(roundtrip["cotypingFullAcceptKey"], -2);
        assert_eq!(roundtrip["cotypingTabMovesToNextField"], true);
        assert_eq!(roundtrip["cotypingPauseInLowPowerMode"], false);
        assert!(defaults.remember_speaker_voices);
        let missing_voices: Settings = serde_json::from_str("{}").unwrap();
        assert!(missing_voices.remember_speaker_voices);
        let opted_out: Settings =
            serde_json::from_str(r#"{"rememberSpeakerVoices":false}"#).unwrap();
        assert!(!opted_out.remember_speaker_voices);
        assert_eq!(
            serde_json::to_value(&opted_out).unwrap()["rememberSpeakerVoices"],
            false
        );
    }
}
