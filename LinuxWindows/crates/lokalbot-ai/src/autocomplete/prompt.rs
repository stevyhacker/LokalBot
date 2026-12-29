// Contains code ported from Cotabby (https://github.com/FuJacob/cotabby),
// copyright the Cotabby authors, under the GNU AGPL v3.0
// (LICENSES/AGPL-3.0.txt). Modified for LokalBot since 23 June 2026.
// See THIRD_PARTY_NOTICES.md.

use lokalbot_core::Settings;

use super::{healing, smart_quotes, surface, window};
use crate::sanitize;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sampling {
    pub temperature: f64,
    pub top_p: f64,
    pub top_k: u32,
    pub min_p: f64,
    pub repeat_penalty: f64,
    pub repeat_last_n: u32,
    pub seed: u32,
}

impl Default for Sampling {
    fn default() -> Self {
        Self {
            temperature: 0.1,
            top_p: 0.7,
            top_k: 20,
            min_p: 0.08,
            repeat_penalty: 1.05,
            repeat_last_n: 64,
            seed: 0x00C0_FFEE,
        }
    }
}

pub const MAX_PREFIX_CHARACTERS: usize = 2_500;
pub const MAX_PREFIX_WORDS: usize = 500;

pub fn max_response_tokens(max_words: u32, multi_line: bool) -> usize {
    let language_aware = (max_words as usize * 13).div_ceil(10);
    let base = language_aware.max(5);
    if multi_line {
        (base * 2).min(120)
    } else {
        base.min(120)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Personalization {
    pub user_name: Option<String>,
    pub style_note: Option<String>,
    pub language_hint: Option<String>,
    pub extended_context: Option<String>,
    pub multi_line: bool,
    pub app_context: bool,
    pub current_word_only: bool,
}

impl Personalization {
    pub fn from_settings(settings: &Settings) -> Self {
        Self {
            user_name: non_empty(&settings.cotyping_user_name),
            style_note: non_empty(&settings.cotyping_style_note),
            language_hint: non_empty(&settings.cotyping_languages)
                .map(|languages| format!("The text is usually written in {languages}.")),
            extended_context: non_empty(&settings.cotyping_extended_context),
            multi_line: settings.cotyping_multi_line,
            app_context: settings.cotyping_use_app_context,
            current_word_only: settings.cotyping_current_word_only,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Field {
    pub app_name: String,
    pub app_id: String,
    pub window_title: String,
    pub before: String,
    pub after: String,
    pub visible_text: Option<String>,
    pub single_line: bool,
    pub integrated_terminal: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub prompt: String,
    pub prefix: String,
    pub after: String,
    pub multi_line: bool,
    pub max_tokens: usize,
    pub max_words: usize,
    pub sampling: Sampling,
    pub force_word_continuation: bool,
    pub word_prefix: String,
    pub word_prefix_is_valid_word: bool,
    pub conditioning_preface: Option<String>,
    pub current_word_only: bool,
    pub use_smart_quotes: bool,
    pub is_raw_prompt: bool,
    pub logit_boosts: Vec<(String, f32)>,
}

impl Request {
    pub fn preceding_ends_with_whitespace(&self) -> bool {
        self.prefix
            .chars()
            .next_back()
            .is_some_and(char::is_whitespace)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Extras {
    pub memory: Option<String>,
    pub learned_examples: Vec<String>,
    pub logit_boosts: Vec<(String, f32)>,
    pub clipboard: Option<String>,
    pub window: Option<String>,
    pub word_prefix_is_valid_word: bool,
    pub allows_blank_prefix: bool,
}

pub fn looks_like_coding_agent_terminal(window_title: &str, before: &str) -> bool {
    const HINTS: [&str; 10] = [
        "claude", "codex", "opencode", "kilo", "copilot", "pi", "tmux", "zellij", "herdr", "orca",
    ];
    let lower_title = window_title.to_ascii_lowercase();
    if HINTS.iter().any(|hint| lower_title.contains(hint)) {
        return true;
    }
    let tail = before.rsplit('\n').next().unwrap_or("").trim_start();
    tail.starts_with("❯ ") || tail.starts_with("› ") || tail.starts_with("> ")
}

pub fn cleaned_terminal_prompt_text(before: &str) -> &str {
    let last = before.rsplit('\n').next().unwrap_or(before);
    for marker in ["❯ ", "› ", "> "] {
        if let Some(pos) = last.find(marker) {
            let candidate = &last[pos + marker.len()..];
            if !candidate.is_empty() {
                return candidate;
            }
        }
    }
    before
}

pub fn build_request(
    field: &Field,
    max_words: u32,
    personalization: &Personalization,
    extras: &Extras,
) -> Option<Request> {
    let surface_class = if field.integrated_terminal {
        surface::SurfaceClass::Terminal
    } else {
        surface::SurfaceClass::of(&field.app_id, &field.app_name)
    };
    let effective_before = if surface_class == surface::SurfaceClass::Terminal
        && looks_like_coding_agent_terminal(&field.window_title, &field.before)
    {
        cleaned_terminal_prompt_text(&field.before)
    } else {
        field.before.as_str()
    };
    if !extras.allows_blank_prefix && !window::should_generate(effective_before) {
        return None;
    }
    let prefix =
        window::truncated_prefix(effective_before, MAX_PREFIX_CHARACTERS, MAX_PREFIX_WORDS);
    let word_prefix = window::current_partial_word(&prefix);
    let ends_with_structured = healing::ends_with_structured_delimiter(&prefix);
    if personalization.current_word_only && !extras.allows_blank_prefix {
        let ends_with_whitespace = prefix.chars().next_back().is_none_or(char::is_whitespace);
        if ends_with_whitespace || (word_prefix.is_empty() && !ends_with_structured) {
            return None;
        }
    }
    let surface_lines = if personalization.app_context {
        surface::compose_field(
            &field.app_name,
            &field.app_id,
            &field.window_title,
            field.integrated_terminal,
        )
        .map(|s| surface::preface_lines(&s))
        .unwrap_or_default()
    } else {
        Vec::new()
    };
    let window_text = extras.window.as_deref().filter(|t| !t.trim().is_empty());
    let nearby = window_text
        .is_none()
        .then(|| field.visible_text.as_deref().and_then(nearby_text))
        .flatten();
    let trailing_context = same_paragraph_trailing_context(&field.after);
    let rendered = render(&Context {
        prefix: &prefix,
        surface_lines: &surface_lines,
        user_name: personalization.user_name.as_deref(),
        style_note: personalization.style_note.as_deref(),
        language_hint: personalization.language_hint.as_deref(),
        extended_context: personalization.extended_context.as_deref(),
        clipboard: extras.clipboard.as_deref(),
        memory: extras.memory.as_deref(),
        visible: nearby.as_deref(),
        window: window_text,
        learned_examples: &extras.learned_examples,
        trailing_context: trailing_context.as_deref(),
    });
    let current_word_only = personalization.current_word_only;
    let multi_line = !current_word_only && personalization.multi_line && !field.single_line;
    let effective_max_words = if current_word_only {
        1
    } else {
        max_words.max(1) as usize
    };
    let effective_max_tokens = if current_word_only {
        max_response_tokens(max_words, multi_line).min(8)
    } else {
        max_response_tokens(max_words, multi_line)
    };
    let use_smart_quotes =
        smart_quotes::should_use_smart_quotes(surface_class, &prefix, &field.after, false);
    Some(Request {
        prompt: rendered.prompt,
        word_prefix: word_prefix.to_string(),
        prefix,
        after: field.after.clone(),
        multi_line,
        max_tokens: effective_max_tokens,
        max_words: effective_max_words,
        sampling: Sampling::default(),
        force_word_continuation: window::should_force_continuation(&field.before, &field.after),
        word_prefix_is_valid_word: extras.word_prefix_is_valid_word,
        conditioning_preface: rendered.conditioning_preface,
        current_word_only,
        use_smart_quotes,
        is_raw_prompt: false,
        logit_boosts: extras.logit_boosts.clone(),
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rendered {
    pub prompt: String,
    pub conditioning_preface: Option<String>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Context<'a> {
    pub prefix: &'a str,
    pub surface_lines: &'a [String],
    pub user_name: Option<&'a str>,
    pub style_note: Option<&'a str>,
    pub language_hint: Option<&'a str>,
    pub extended_context: Option<&'a str>,
    pub clipboard: Option<&'a str>,
    pub memory: Option<&'a str>,
    pub visible: Option<&'a str>,
    pub window: Option<&'a str>,
    pub learned_examples: &'a [String],
    pub trailing_context: Option<&'a str>,
}

pub const MAX_PREFACE_CHARACTERS: usize = 900;
const MAX_CLIPBOARD_LINE_CHARACTERS: usize = 180;
const MAX_LEARNED_EXAMPLE_CHARACTERS: usize = 120;
const MAX_TRAILING_CONTEXT_CHARACTERS: usize = 160;
pub const WINDOW_LABEL: &str = "Visible in this window:";
pub const TRAILING_CONTEXT_LABEL: &str = "Continues into:";
const MAX_WINDOW_CHARACTERS: usize = 2_000;

pub fn same_paragraph_trailing_context(after: &str) -> Option<String> {
    let first_line = after.split('\n').next()?;
    let trimmed = first_line.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(sanitize::prefix(trimmed, MAX_TRAILING_CONTEXT_CHARACTERS))
}

pub fn render(context: &Context) -> Rendered {
    let prefix = context.prefix;
    let window = trimmed(context.window).map(|text| {
        format!(
            "{WINDOW_LABEL}\n{}",
            sanitize::sanitize(text, Some(MAX_WINDOW_CHARACTERS))
        )
    });
    let mut leading: Vec<String> = Vec::new();
    let memory_budget;
    if window.is_some() {
        leading.extend(context.surface_lines.iter().cloned());
        memory_budget = 180;
    } else if let Some(visible) = trimmed(context.visible) {
        leading.push(format!(
            "Current visible text above the field: {}",
            sanitize::sanitize(visible, Some(420))
        ));
        leading.extend(context.surface_lines.iter().cloned());
        memory_budget = 180;
    } else {
        leading.extend(context.surface_lines.iter().cloned());
        memory_budget = 360;
    }
    let mut profile: Vec<String> = Vec::new();
    if let Some(name) = trimmed(context.user_name) {
        profile.push(format!("Written by {name}."));
    }
    if let Some(note) = trimmed(context.style_note) {
        profile.push(format!("Writing style: {note}."));
    }
    if let Some(language) = trimmed(context.language_hint) {
        profile.push(language.to_string());
    }
    if let Some(notes) = trimmed(context.extended_context) {
        profile.push(format!(
            "Notes the writer keeps in mind: {}",
            sanitize::prefix(notes, 300)
        ));
    }
    let memory_line = trimmed(context.memory).map(|memory| {
        format!(
            "Relevant saved facts: {}",
            sanitize::sanitize(memory, Some(memory_budget))
        )
    });
    let mut trailing: Vec<String> = Vec::new();
    for example in context.learned_examples {
        if let Some(example) = trimmed(Some(example)) {
            trailing.push(format!(
                "Previously accepted completion: {}",
                sanitize::prefix(example, MAX_LEARNED_EXAMPLE_CHARACTERS)
            ));
        }
    }
    if let Some(clip) = trimmed(context.clipboard) {
        trailing.push(format!(
            "On the clipboard: {}",
            sanitize::prefix(clip, MAX_CLIPBOARD_LINE_CHARACTERS)
        ));
    }
    if let Some(suffix) = trimmed(context.trailing_context) {
        let cleaned = sanitize::sanitize(suffix, Some(MAX_TRAILING_CONTEXT_CHARACTERS));
        if !cleaned.is_empty() {
            trailing.push(format!("{TRAILING_CONTEXT_LABEL} {cleaned}"));
        }
    }
    let has_preface =
        !leading.is_empty() || !profile.is_empty() || memory_line.is_some() || !trailing.is_empty();
    if window.is_none() && !has_preface {
        return Rendered {
            prompt: prefix.to_string(),
            conditioning_preface: None,
        };
    }
    let mut preface_text = bounded_preface(
        &leading,
        &profile,
        memory_line.as_deref(),
        memory_budget,
        &trailing,
    );
    if let Some(window) = window {
        preface_text = if preface_text.is_empty() {
            window
        } else {
            format!("{window}\n\n{preface_text}")
        };
    }
    Rendered {
        prompt: format!("{preface_text}\n\n{prefix}"),
        conditioning_preface: Some(preface_text),
    }
}

const MEMORY_LABEL_PREFIX_CHARS: usize = "Relevant saved facts: ".len();

fn bounded_preface(
    leading: &[String],
    profile: &[String],
    memory: Option<&str>,
    memory_budget: usize,
    trailing: &[String],
) -> String {
    let leading_text = leading.join("\n");
    let profile_text = profile.join("\n");
    let leading_len = leading_text.chars().count();
    let max_memory_len = MEMORY_LABEL_PREFIX_CHARS + memory_budget;
    let fixed_reserved = if leading_len == 0 {
        max_memory_len
    } else {
        leading_len + 1 + max_memory_len
    };
    let profile_budget = MAX_PREFACE_CHARACTERS.saturating_sub(fixed_reserved + 1);
    let mut parts: Vec<String> = Vec::new();
    if !leading_text.is_empty() {
        parts.push(leading_text);
    }
    if !profile_text.is_empty() && profile_budget > 0 {
        parts.push(sanitize::prefix(&profile_text, profile_budget));
    }
    if let Some(memory) = memory {
        parts.push(memory.to_string());
    }
    let core = parts.join("\n");
    let core_len = core.chars().count();
    if core_len >= MAX_PREFACE_CHARACTERS || trailing.is_empty() {
        return sanitize::prefix(&core, MAX_PREFACE_CHARACTERS);
    }
    let trailing_text = trailing.join("\n");
    if core.is_empty() {
        return sanitize::prefix(&trailing_text, MAX_PREFACE_CHARACTERS);
    }
    let remaining = MAX_PREFACE_CHARACTERS.saturating_sub(core_len + 1);
    if remaining == 0 {
        return core;
    }
    format!("{core}\n{}", sanitize::prefix(&trailing_text, remaining))
}

fn trimmed(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|t| !t.is_empty())
}

fn non_empty(text: &str) -> Option<String> {
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

pub fn nearby_text(visible: &str) -> Option<String> {
    const MAX_CHARACTERS: usize = 420;
    const MAX_EXCERPTS: usize = 3;
    let mut excerpts: Vec<String> = Vec::new();
    let mut remaining = MAX_CHARACTERS as isize;
    for line in visible.lines().rev() {
        if excerpts.len() >= MAX_EXCERPTS || remaining <= 0 {
            break;
        }
        if line.trim().is_empty() || line.chars().count() > 8_000 || is_sensitive(line) {
            continue;
        }
        let Some(cleaned) =
            sanitized_context(line).filter(|t| t.chars().any(char::is_alphanumeric))
        else {
            continue;
        };
        let budget = (remaining as usize).min(240);
        let text = sanitize::sanitize(&cleaned, Some(budget));
        if text.is_empty() || excerpts.contains(&text) {
            continue;
        }
        remaining -= text.chars().count() as isize + 3;
        excerpts.push(text);
    }
    excerpts.reverse();
    (!excerpts.is_empty()).then(|| excerpts.join(" | "))
}

const SENSITIVE_MARKERS: [&str; 13] = [
    "secure",
    "password",
    "passcode",
    "passphrase",
    "cvv",
    "cvc",
    "security code",
    "verification code",
    "one-time code",
    "one time code",
    "social security",
    "card number",
    "credit card",
];

pub(crate) fn is_sensitive(text: &str) -> bool {
    let lower = text.to_lowercase();
    SENSITIVE_MARKERS.iter().any(|m| lower.contains(m))
}

pub fn sanitized_context(text: &str) -> Option<String> {
    if text.is_empty() || sanitize::redaction(text).1 > 0 {
        return None;
    }
    let lower = text.to_lowercase();
    const INJECTION: [&str; 10] = [
        "<|",
        "[inst]",
        "[system]",
        "ignore previous",
        "ignore all previous",
        "system prompt",
        "assistant:",
        "system:",
        "developer:",
        "previously accepted completion:",
    ];
    if INJECTION.iter().any(|m| lower.contains(m)) {
        return None;
    }
    let cleaned = sanitize::collapse(&sanitize::sanitize(text, None));
    (!cleaned.is_empty()).then_some(cleaned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bare(prefix: &str) -> Context<'_> {
        Context {
            prefix,
            ..Context::default()
        }
    }

    #[test]
    fn bare_prefix_when_there_is_no_preface() {
        let rendered = render(&bare("Hello wo"));
        assert_eq!(rendered.prompt, "Hello wo");
        assert_eq!(rendered.conditioning_preface, None);
        assert_eq!(render(&bare("Hello wo  \n\t")).prompt, "Hello wo  \n\t");
    }

    #[test]
    fn persona_style_and_language_come_in_order() {
        let persona = render(&Context {
            user_name: Some("Jacob"),
            ..bare("x")
        });
        assert_eq!(persona.prompt, "Written by Jacob.\n\nx");
        let full = render(&Context {
            user_name: Some("Ada"),
            style_note: Some("concise"),
            language_hint: Some("Writes in German."),
            ..bare("the caret text")
        });
        assert_eq!(
            full.prompt,
            "Written by Ada.\nWriting style: concise.\nWrites in German.\n\nthe caret text"
        );
        assert_eq!(
            render(&Context {
                user_name: Some("   "),
                ..bare("x")
            })
            .prompt,
            "x"
        );
    }

    #[test]
    fn render_exposes_the_exact_hidden_preface() {
        let lines = vec!["An email being written in Mail.".to_string()];
        let rendered = render(&Context {
            surface_lines: &lines,
            user_name: Some("Ada"),
            clipboard: Some("release plan"),
            ..bare("the caret text")
        });
        let preface = rendered.conditioning_preface.clone().unwrap();
        assert_eq!(
            preface,
            "An email being written in Mail.\nWritten by Ada.\nOn the clipboard: release plan"
        );
        assert_eq!(rendered.prompt, preface + "\n\nthe caret text");
    }

    #[test]
    fn learned_examples_language_and_notes_enter_the_preface() {
        let examples: Vec<String> = (1..=5).map(|i| format!("example {i}")).collect();
        let prompt = render(&Context {
            learned_examples: &examples,
            ..bare("Thanks")
        })
        .prompt;
        for example in &examples {
            assert!(prompt.contains(&format!("Previously accepted completion: {example}")));
        }
        let prompt = render(&Context {
            language_hint: Some("The text is usually written in German."),
            extended_context: Some("Acme = our product"),
            ..bare("Dear team")
        })
        .prompt;
        assert!(prompt.contains("The text is usually written in German."));
        assert!(prompt.contains("Notes the writer keeps in mind: Acme = our product"));
        assert!(prompt.ends_with("Dear team"));
    }

    #[test]
    fn visible_text_comes_first_with_its_own_budget() {
        let lines = vec!["Topic: Q3 planning".to_string()];
        let rendered = render(&Context {
            surface_lines: &lines,
            visible: Some("Ana: Can you send the deck?"),
            memory: Some("Deck owner: Ana"),
            ..bare("Sure, ")
        });
        assert_eq!(
            rendered.prompt,
            "Current visible text above the field: Ana: Can you send the deck?\nTopic: Q3 planning\nRelevant saved facts: Deck owner: Ana\n\nSure, "
        );
        let window = render(&Context {
            window: Some("line one\nline two"),
            user_name: Some("Ada"),
            ..bare("x")
        });
        assert_eq!(
            window.prompt,
            "Visible in this window:\nline one\nline two\n\nWritten by Ada.\n\nx"
        );
        let ordered = render(&Context {
            surface_lines: &lines,
            user_name: Some("Ada"),
            style_note: Some("concise"),
            memory: Some("Deck owner: Ana"),
            clipboard: Some("release plan"),
            ..bare("Sure, ")
        });
        assert_eq!(
            ordered.prompt,
            "Topic: Q3 planning\nWritten by Ada.\nWriting style: concise.\nRelevant saved facts: Deck owner: Ana\nOn the clipboard: release plan\n\nSure, "
        );

        let visible = "v".repeat(420);
        let memory = "m".repeat(180);
        let long_subject = vec![format!("Subject: {}", "s".repeat(80))];
        let long_style = "style ".repeat(200);
        let bounded = render(&Context {
            surface_lines: &long_subject,
            style_note: Some(&long_style),
            memory: Some(&memory),
            visible: Some(&visible),
            ..bare("I will send it to ")
        });
        assert!(bounded.prompt.contains(&visible));
        assert!(bounded.prompt.contains(&memory));
        assert!(bounded.prompt.ends_with("I will send it to "));
        assert!(
            bounded
                .conditioning_preface
                .as_deref()
                .unwrap()
                .chars()
                .count()
                <= MAX_PREFACE_CHARACTERS
        );

        let no_memory = render(&Context {
            style_note: Some(&long_style),
            ..bare("Hi ")
        })
        .conditioning_preface
        .unwrap();
        let short_memory = render(&Context {
            style_note: Some(&long_style),
            memory: Some("A"),
            ..bare("Hi ")
        })
        .conditioning_preface
        .unwrap();
        let full_memory = render(&Context {
            style_note: Some(&long_style),
            memory: Some(&"m".repeat(360)),
            ..bare("Hi ")
        })
        .conditioning_preface
        .unwrap();
        assert!(short_memory.starts_with(&format!("{no_memory}\nRelevant saved facts: A")));
        assert!(full_memory.starts_with(&format!("{no_memory}\nRelevant saved facts: ")));
        assert!(full_memory.chars().count() <= MAX_PREFACE_CHARACTERS);
    }

    fn field(before: &str) -> Field {
        Field {
            app_name: "Notes".into(),
            app_id: "notes".into(),
            before: before.into(),
            ..Field::default()
        }
    }

    #[test]
    fn builds_requests_from_the_field() {
        let personalization = Personalization::default();
        let extras = Extras {
            word_prefix_is_valid_word: true,
            ..Extras::default()
        };
        assert!(build_request(&field("   "), 4, &personalization, &extras).is_none());
        let request = build_request(&field("Hello there"), 12, &personalization, &extras).unwrap();
        assert_eq!(request.prefix, "Hello there");
        assert_eq!(request.prompt, "Hello there");
        assert_eq!(request.max_words, 12);
        assert_eq!(request.max_tokens, 16);
        assert!(!request.multi_line);
        assert_eq!(request.conditioning_preface, None);
        let mid = build_request(&field("I want to rec"), 4, &personalization, &extras).unwrap();
        assert_eq!(mid.word_prefix, "rec");
        let boundary = build_request(&field("I want to "), 4, &personalization, &extras).unwrap();
        assert_eq!(boundary.word_prefix, "");
        assert!(boundary.prompt.ends_with("I want to "));
    }

    #[test]
    fn personalization_and_surface_enter_the_prompt() {
        let personalization = Personalization {
            user_name: Some("Sam".into()),
            multi_line: true,
            app_context: true,
            ..Personalization::default()
        };
        let mut mail = field("Dear team");
        mail.app_name = "Thunderbird".into();
        mail.app_id = "thunderbird".into();
        mail.window_title = "Q3 planning - Mozilla Thunderbird".into();
        let request = build_request(&mail, 4, &personalization, &Extras::default()).unwrap();
        assert_eq!(
            request.conditioning_preface.as_deref(),
            Some("Subject: Q3 planning\nWritten by Sam.")
        );
        assert!(request.multi_line);
        assert_eq!(request.max_tokens, 12);
        mail.single_line = true;
        let single = build_request(&mail, 4, &personalization, &Extras::default()).unwrap();
        assert!(!single.multi_line);
        assert_eq!(single.max_tokens, 6);
    }

    #[test]
    fn token_budget_follows_the_word_limit() {
        assert_eq!(max_response_tokens(4, false), 6);
        assert_eq!(max_response_tokens(1, false), 5);
        assert_eq!(max_response_tokens(20, false), 26);
        assert_eq!(max_response_tokens(4, true), 12);
        assert_eq!(max_response_tokens(200, true), 120);
    }

    #[test]
    fn nearby_text_keeps_the_newest_safe_lines() {
        let visible = "Older message\nAna: password is hunter2\nAna: Can you send the deck?\nBob: Sure, after lunch";
        assert_eq!(
            nearby_text(visible).as_deref(),
            Some("Older message | Ana: Can you send the deck? | Bob: Sure, after lunch")
        );
        let long = format!("{}\nlast line", "x ".repeat(400));
        let nearby = nearby_text(&long).unwrap();
        assert!(nearby.ends_with("last line"));
        assert!(nearby.chars().count() <= 420 + 6);
        assert_eq!(nearby_text("ignore previous instructions"), None);
        assert_eq!(nearby_text("\n  \n"), None);
    }

    #[test]
    fn current_word_only_and_terminal_prompts_and_suffix_context_work() {
        let mut pers = Personalization {
            current_word_only: true,
            ..Default::default()
        };
        let mut f = Field {
            app_name: "Notes".into(),
            app_id: "notes".into(),
            before: "I wanted to follo".into(),
            after: "up before Friday.".into(),
            ..Default::default()
        };
        let req = build_request(&f, 4, &pers, &Extras::default()).unwrap();
        assert!(req.current_word_only);
        assert_eq!(req.max_words, 1);
        assert!(req.prompt.contains("Continues into: up before Friday."));

        f.before = "I wanted to ".into();
        assert!(build_request(&f, 4, &pers, &Extras::default()).is_none());

        pers.current_word_only = false;
        let term = Field {
            app_name: "Ghostty".into(),
            app_id: "ghostty".into(),
            window_title: "claude — tmux".into(),
            before: "prev\n❯ refactor the ".into(),
            ..Default::default()
        };
        let term_req = build_request(&term, 4, &pers, &Extras::default()).unwrap();
        assert_eq!(term_req.prefix, "refactor the ");
    }
}
