// Contains code ported from Cotabby (https://github.com/FuJacob/cotabby),
// copyright the Cotabby authors, under the GNU AGPL v3.0
// (LICENSES/AGPL-3.0.txt). Modified for LokalBot since 23 June 2026.
// See THIRD_PARTY_NOTICES.md.

use std::sync::OnceLock;

use super::prompt::{Request, WINDOW_LABEL};
use super::smart_quotes;
use super::text::{
    self, char_at, char_before, is_control, is_letter, is_newline, is_non_text_glyph,
    is_url_domain_or_file, is_url_like, is_word_char,
};
use super::window;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Suppression {
    EmptyGeneration,
    NormalizedToEmpty,
    DuplicatesTrailingText,
    EchoesPrecedingText,
    PlaceholderText,
    QuestionContinuation,
    UnsafeToInsert,
    PromptContextLeak,
    WordCompletionMismatch,
    LowConfidence,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Normalized {
    pub text: String,
    pub suppression: Option<Suppression>,
}

impl Normalized {
    pub fn shown(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            suppression: None,
        }
    }

    pub fn suppressed(reason: Suppression) -> Self {
        Self {
            text: String::new(),
            suppression: Some(reason),
        }
    }
}

pub fn normalize(raw: &str, request: &Request) -> String {
    normalize_detailed(raw, request).text
}

pub fn normalize_healed(raw: &str, required_prefix: &str, request: &Request) -> Normalized {
    if required_prefix.is_empty() {
        return normalize_detailed(raw, request);
    }
    match raw.strip_prefix(required_prefix) {
        Some(rest) => normalize_detailed(rest, request),
        None if raw.is_empty() => Normalized::suppressed(Suppression::EmptyGeneration),
        None => Normalized::suppressed(Suppression::WordCompletionMismatch),
    }
}

pub fn normalize_detailed(raw: &str, request: &Request) -> Normalized {
    let raw_had_content = !raw.trim().is_empty();
    let mut normalized = raw.replace('\r', "");

    normalized = sanitize_control_tokens(&normalized);
    normalized = strip_think_blocks(&normalized);

    if !request.prompt.is_empty()
        && let Some(rest) = normalized.strip_prefix(request.prompt.as_str())
    {
        normalized = trim_controls_and_newlines(rest).to_string();
    }
    if !request.prefix.is_empty()
        && let Some(rest) = normalized.strip_prefix(request.prefix.as_str())
    {
        normalized = rest.to_string();
    }

    let began_on_new_line = normalized
        .chars()
        .take_while(|c| c.is_whitespace())
        .any(is_newline);
    normalized = trim_controls_and_newlines(&normalized).to_string();
    normalized = normalized.trim_matches(is_newline).to_string();
    normalized = strip_leading_scaffolding_labels(&normalized);
    normalized = strip_benign_inline_markup(&normalized);
    normalized = normalized.trim_matches(is_newline).to_string();

    if detects_prompt_leak(&normalized, request.conditioning_preface.as_deref()) {
        return Normalized::suppressed(Suppression::PromptContextLeak);
    }

    if request.multi_line {
        if let Some(blank) = normalized.find("\n\n") {
            normalized.truncate(blank);
        }
        let trimmed_len = normalized.trim_end().len();
        normalized.truncate(trimmed_len);
    } else if let Some(line_end) = normalized.find('\n') {
        normalized.truncate(line_end);
    }

    let partial = window::current_partial_word(&request.prefix);
    let partial_chars = partial.chars().count();
    if partial_chars >= 2
        && normalized.chars().count() > partial_chars
        && let Some(rest) = strip_prefix_ignoring_case(&normalized, partial)
    {
        normalized = rest.to_string();
    }
    if request.force_word_continuation {
        normalized = normalized.trim_start().to_string();
        if !is_plausible_mid_word_continuation(&normalized, &request.after) {
            return Normalized::suppressed(Suppression::UnsafeToInsert);
        }
    }
    if !request.force_word_continuation
        && request.word_prefix.chars().count() >= 2
        && !request.word_prefix_is_valid_word
        && normalized.chars().next().is_some_and(char::is_whitespace)
    {
        return Normalized::suppressed(Suppression::WordCompletionMismatch);
    }

    if !request.force_word_continuation && duplicates_trailing_text(&normalized, &request.after) {
        return Normalized::suppressed(Suppression::DuplicatesTrailingText);
    }

    let before_echo_strip = normalized.clone();
    normalized = strip_echo_prefix(&normalized, &request.prefix);
    let collapsed_by_echo = !before_echo_strip.is_empty() && normalized.is_empty();

    normalized = strip_stylistic_ellipses(&normalized);

    if request.preceding_ends_with_whitespace() {
        normalized = normalized.trim_start().to_string();
    }
    let extends_fragment =
        request.word_prefix.chars().count() >= 2 && !request.word_prefix_is_valid_word;
    if began_on_new_line
        && !request.force_word_continuation
        && !extends_fragment
        && !request.preceding_ends_with_whitespace()
        && !request.prefix.is_empty()
        && normalized.chars().next().is_some_and(is_word_char)
    {
        normalized.insert(0, ' ');
    }
    normalized = insert_missing_sentence_boundary_spaces(&normalized, &request.prefix);

    if request.current_word_only {
        normalized = truncate_to_current_word(&normalized);
    }

    if begins_new_question(&normalized, &request.prefix) {
        return Normalized::suppressed(Suppression::QuestionContinuation);
    }
    normalized = conservative_single_line_continuation(&normalized, request);
    if !request.force_word_continuation && !request.current_word_only && !request.after.is_empty() {
        normalized = trim_trailing_context_overlap(&normalized, &request.after);
    }
    if request.use_smart_quotes {
        normalized = smart_quotes::apply(&normalized, &request.prefix);
    }
    if contains_placeholder_text(&normalized) {
        return Normalized::suppressed(Suppression::PlaceholderText);
    }

    if !is_safe_to_insert(&normalized) {
        let reason = if collapsed_by_echo {
            Suppression::EchoesPrecedingText
        } else if !normalized.trim().is_empty() {
            Suppression::UnsafeToInsert
        } else if raw_had_content {
            Suppression::NormalizedToEmpty
        } else {
            Suppression::EmptyGeneration
        };
        return Normalized::suppressed(reason);
    }
    Normalized::shown(normalized)
}

fn trim_controls_and_newlines(text: &str) -> &str {
    text.trim_matches(|c: char| is_control(c) || is_newline(c))
}

fn strip_prefix_ignoring_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let mut rest = text;
    for expected in prefix.chars() {
        let mut chars = rest.chars();
        let actual = chars.next()?;
        if !actual.to_lowercase().eq(expected.to_lowercase()) {
            return None;
        }
        rest = chars.as_str();
    }
    Some(rest)
}

fn conservative_single_line_continuation(text: &str, request: &Request) -> String {
    if request.multi_line {
        return text.to_string();
    }
    let mut working = text;
    if let Some(end) = first_sentence_boundary_before_new_thought(text) {
        working = &text[..end];
    }
    limit_words(working, request.max_words.clamp(1, 30))
}

fn first_sentence_boundary_before_new_thought(text: &str) -> Option<usize> {
    for (i, c) in text.char_indices() {
        if !matches!(c, '.' | '!' | '?') {
            continue;
        }
        let next = i + c.len_utf8();
        if !char_at(text, next).is_some_and(char::is_whitespace) {
            continue;
        }
        if c == '.' && is_non_terminal_sentence_period(text, i) {
            continue;
        }
        return Some(next);
    }
    None
}

fn is_non_terminal_sentence_period(text: &str, period: usize) -> bool {
    let Some(before) = char_before(text, period) else {
        return false;
    };
    if before.is_numeric() {
        return true;
    }
    if is_letter(before) {
        let prior_is_letter = char_before(text, period - before.len_utf8()).is_some_and(is_letter);
        if !prior_is_letter {
            return true;
        }
        let word = text::trailing_letters(text, period).to_lowercase();
        if text::ABBREVIATIONS.contains(&word.as_str()) {
            return true;
        }
    }
    false
}

fn is_suggestion_word_char(c: char) -> bool {
    is_word_char(c) || c == '\'' || c == '\u{2019}'
}

fn limit_words(text: &str, max_words: usize) -> String {
    if max_words == 0 {
        return String::new();
    }
    let mut words = 0;
    let mut in_word = false;
    for (i, c) in text.char_indices() {
        let is_word = is_suggestion_word_char(c);
        if is_word && !in_word {
            words += 1;
            if words > max_words {
                return trim_trailing_limit_boundary(&text[..i]);
            }
            in_word = true;
        } else if !is_word {
            in_word = false;
        }
    }
    text.trim_end().to_string()
}

fn trim_trailing_limit_boundary(text: &str) -> String {
    let mut result = text.trim_end();
    while let Some(stripped) = result.strip_suffix('.') {
        result = stripped.trim_end();
    }
    result.to_string()
}

fn is_plausible_mid_word_continuation(text: &str, after: &str) -> bool {
    let trailing = window::leading_word_run(after);
    if trailing.is_empty() {
        return true;
    }
    let candidate = window::leading_word_run(text);
    if candidate.is_empty() {
        return false;
    }
    let candidate = candidate.to_lowercase();
    let trailing = trailing.to_lowercase();
    trailing.starts_with(&candidate) || candidate.starts_with(&trailing)
}

fn strip_stylistic_ellipses(text: &str) -> String {
    let leading = strip_leading_stylistic_ellipsis(text);
    strip_trailing_stylistic_ellipsis(&leading)
}

fn stylistic_ellipsis_end(text: &str, index: usize) -> Option<usize> {
    let c = char_at(text, index)?;
    if c == '…' {
        return Some(index + c.len_utf8());
    }
    if c != '.' {
        return None;
    }
    let dots = text[index..].chars().take_while(|c| *c == '.').count();
    (dots >= 3).then_some(index + dots)
}

fn strip_leading_stylistic_ellipsis(text: &str) -> String {
    let cursor = text.len() - text.trim_start_matches([' ', '\t']).len();
    let Some(end) = stylistic_ellipsis_end(text, cursor) else {
        return text.to_string();
    };
    if !(end == text.len() || char_at(text, end).is_some_and(char::is_whitespace)) {
        return text.to_string();
    }
    let rest_start = if cursor > 0 {
        end + (text[end..].len() - text[end..].trim_start().len())
    } else {
        end
    };
    format!("{}{}", &text[..cursor], &text[rest_start..])
}

fn strip_trailing_stylistic_ellipsis(text: &str) -> String {
    let end = text.trim_end().len();
    if end == 0 {
        return text.to_string();
    }
    let body = &text[..end];
    let start = if body.ends_with('…') {
        end - '…'.len_utf8()
    } else {
        let dots = body.chars().rev().take_while(|c| *c == '.').count();
        if dots < 3 {
            return text.to_string();
        }
        end - dots
    };
    text[..start].trim_end().to_string()
}

fn truncate_to_current_word(text: &str) -> String {
    let Some(first) = text.chars().next() else {
        return String::new();
    };
    if first.is_whitespace() {
        return String::new();
    }
    let end = text
        .char_indices()
        .find(|(_, c)| !(is_word_char(*c) || matches!(*c, '\'' | '\u{2019}' | '-' | '_' | '.')))
        .map_or(text.len(), |(i, _)| i);
    text[..end]
        .trim_end_matches(['\'', '\u{2019}', '-', '.'])
        .to_string()
}

fn trim_trailing_context_overlap(completion: &str, trailing: &str) -> String {
    let trailing_line = trailing.split('\n').next().unwrap_or("");
    let trailing_words = word_spans(trailing_line);
    if trailing_words.is_empty() {
        return completion.to_string();
    }
    let completion_words = word_spans(completion);
    if completion_words.is_empty() {
        return completion.to_string();
    }
    let max_depth = completion_words.len().min(trailing_words.len()).min(8);
    let mut overlap = 0;
    for count in 1..=max_depth {
        let tail = &completion_words[completion_words.len() - count..];
        let head = &trailing_words[..count];
        let matches = tail.iter().zip(head).all(|((cs, ce), (ts, te))| {
            completion[*cs..*ce].to_lowercase() == trailing_line[*ts..*te].to_lowercase()
        });
        if matches {
            overlap = count;
        }
    }
    if overlap == 0 {
        return completion.to_string();
    }
    if overlap >= completion_words.len() {
        return String::new();
    }
    let cut = completion_words[completion_words.len() - overlap].0;
    let mut trimmed = completion[..cut].to_string();
    if trailing_line
        .chars()
        .next()
        .is_some_and(char::is_whitespace)
    {
        trimmed = trimmed.trim_end().to_string();
    } else if !trimmed.is_empty() && !trimmed.chars().next_back().is_some_and(char::is_whitespace) {
        trimmed.push(' ');
    }
    trimmed
}

fn insert_missing_sentence_boundary_spaces(text: &str, prefix: &str) -> String {
    if !text.contains(['.', '!', '?']) {
        return text.to_string();
    }
    let mut repaired = String::with_capacity(text.len() + 4);
    for (i, c) in text.char_indices() {
        repaired.push(c);
        let next = i + c.len_utf8();
        if next < text.len() && should_insert_sentence_space(text, c, i, next, prefix) {
            repaired.push(' ');
        }
    }
    repaired
}

fn should_insert_sentence_space(
    text: &str,
    c: char,
    index: usize,
    next: usize,
    prefix: &str,
) -> bool {
    let Some(next_char) = char_at(text, next) else {
        return false;
    };
    if next_char.is_whitespace() || !is_word_char(next_char) {
        return false;
    }
    if c == '!' || c == '?' {
        return true;
    }
    if c != '.' {
        return false;
    }
    let Some(previous) = char_before(text, index) else {
        if prefix.chars().next_back().is_some_and(char::is_numeric) && next_char.is_numeric() {
            return false;
        }
        let prefix_tail = trailing_url_token(prefix);
        if !prefix_tail.is_empty() {
            let combined = format!("{prefix_tail}{}", token_around(text, index));
            if is_url_domain_or_file(&combined) {
                return false;
            }
        }
        return true;
    };
    if previous.is_numeric() && next_char.is_numeric() {
        return false;
    }
    if previous == '.' || next_char == '.' {
        return false;
    }
    if is_continuing_dotted_initialism(text, index, next) {
        return false;
    }
    !is_url_domain_or_file(token_around(text, index))
}

fn trailing_url_token(text: &str) -> &str {
    let start = text
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_url_like(*c))
        .last()
        .map_or(text.len(), |(i, _)| i);
    &text[start..]
}

fn is_continuing_dotted_initialism(text: &str, period: usize, next: usize) -> bool {
    let (Some(before), Some(next_char)) = (char_before(text, period), char_at(text, next)) else {
        return false;
    };
    if !is_letter(before) || !is_letter(next_char) {
        return false;
    }
    let segment = text::trailing_letters(text, period);
    if segment.chars().count() != 1 {
        return false;
    }
    let after_next = next + next_char.len_utf8();
    if char_at(text, after_next) == Some('.') {
        return true;
    }
    next_char.is_uppercase() && dotted_letter_run_precedes(text, period - segment.len())
}

fn dotted_letter_run_precedes(text: &str, index: usize) -> bool {
    let mut saw_dot = false;
    for c in text[..index].chars().rev() {
        if c.is_whitespace() {
            break;
        }
        if c == '.' {
            saw_dot = true;
        } else if !is_letter(c) {
            break;
        }
    }
    saw_dot
}

fn token_around(text: &str, index: usize) -> &str {
    let start = text[..index]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_url_like(*c))
        .last()
        .map_or(index, |(i, _)| i);
    let after = index + 1;
    let end = text[after..]
        .char_indices()
        .find(|(_, c)| !is_url_like(*c))
        .map_or(text.len(), |(i, _)| after + i);
    &text[start..end]
}

fn contains_placeholder_text(text: &str) -> bool {
    let trimmed = text.trim();
    !trimmed.is_empty()
        && (contains_delimited_placeholder(trimmed, '[', ']')
            || contains_delimited_placeholder(trimmed, '<', '>'))
}

fn contains_delimited_placeholder(text: &str, open: char, close: char) -> bool {
    let mut rest = text;
    while let Some(open_at) = rest.find(open) {
        let inner = &rest[open_at + open.len_utf8()..];
        let Some(close_at) = inner.find(close) else {
            return false;
        };
        let content = &inner[..close_at];
        if content.chars().count() <= 60 && content.chars().any(is_letter) {
            return true;
        }
        rest = &inner[close_at + close.len_utf8()..];
    }
    false
}

fn strip_benign_inline_markup(text: &str) -> String {
    static MARKUP: OnceLock<regex::Regex> = OnceLock::new();
    let markup = MARKUP.get_or_init(|| {
        regex::Regex::new(r"</?(?:b|br|code|em|i|kbd|samp|span|strong|u|var)(?:\s+[^>]*)?>")
            .expect("markup pattern compiles")
    });
    markup.replace_all(text, "").into_owned()
}

fn begins_new_question(text: &str, prefix: &str) -> bool {
    if prefix.trim().ends_with('?') {
        return false;
    }
    let lowered = text
        .trim()
        .trim_matches(['"', '\'', '“', '”', '‘', '’'])
        .to_lowercase();
    if lowered.is_empty() {
        return false;
    }
    const QUESTION_PREFIXES: [&str; 12] = [
        "what ",
        "why ",
        "how ",
        "when ",
        "where ",
        "who ",
        "would you ",
        "could you ",
        "can you ",
        "do you ",
        "are you ",
        "is there ",
    ];
    QUESTION_PREFIXES.iter().any(|p| lowered.starts_with(p)) && lowered.contains('?')
}

fn strip_think_blocks(text: &str) -> String {
    if !text.contains("<think>") {
        return text.to_string();
    }
    let mut result = text.to_string();
    if let Some(open) = result.find("<think>")
        && let Some(close) = result[open..].find("</think>")
    {
        result.replace_range(open..open + close + "</think>".len(), "");
    }
    if let Some(open) = result.find("<think>") {
        result.truncate(open);
    }
    result
}

fn strip_echo_prefix(suggestion: &str, preceding: &str) -> String {
    let suggestion_words = word_spans(suggestion);
    if suggestion_words.is_empty() {
        return suggestion.to_string();
    }
    let preceding_words = word_spans(preceding);
    if preceding_words.is_empty() {
        return suggestion.to_string();
    }
    let depth = preceding_words.len().min(15);
    let mut best = 0;
    for overlap in 1..=depth {
        if overlap > suggestion_words.len() {
            continue;
        }
        let tail = &preceding_words[preceding_words.len() - overlap..];
        let head = &suggestion_words[..overlap];
        let matches = tail.iter().zip(head).all(|((ts, te), (hs, he))| {
            preceding[*ts..*te].to_lowercase() == suggestion[*hs..*he].to_lowercase()
        });
        if matches {
            best = overlap;
        }
    }
    if best == 0 {
        return suggestion.to_string();
    }
    if best >= suggestion_words.len() {
        return String::new();
    }
    suggestion[suggestion_words[best - 1].1..].to_string()
}

fn word_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut start = None;
    for (i, c) in text.char_indices() {
        if c.is_whitespace() {
            if let Some(s) = start.take() {
                spans.push((s, i));
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(s) = start {
        spans.push((s, text.len()));
    }
    spans
}

const SCAFFOLDING_LABELS: [&str; 15] = [
    "Text before the caret:",
    "Text before caret:",
    "Text after the caret:",
    "Text after caret:",
    "User Profile Context:",
    "Your style preferences:",
    "Final instruction:",
    "Screen context:",
    "Screen content:",
    "User's clipboard:",
    "Continuation:",
    "Continues into:",
    "Application:",
    "Task:",
    "App:",
];

fn strip_leading_scaffolding_labels(text: &str) -> String {
    let mut labels = SCAFFOLDING_LABELS;
    labels.sort_by_key(|l| std::cmp::Reverse(l.chars().count()));
    let mut working = text.to_string();
    loop {
        let leading = working.trim_start();
        match labels
            .iter()
            .find_map(|label| strip_prefix_ignoring_case(leading, label))
        {
            Some(rest) => working = rest.to_string(),
            None => return working,
        }
    }
}

const RENDERER_MARKER_STEMS: [&str; 15] = [
    "an email being written in",
    "a chat message being typed in",
    "text being typed in",
    "the window is titled",
    "the text field is labeled",
    "written by",
    "writing style",
    "the text is usually written in",
    "notes the writer keeps in mind",
    "relevant saved facts",
    "current visible text above the field",
    "visible in this window",
    "previously accepted completion",
    "on the clipboard",
    "continues into",
];

const LEGACY_MARKER_STEMS: [&str; 10] = [
    "text before the caret",
    "text before caret",
    "text after the caret",
    "text after caret",
    "user profile context",
    "your style preferences",
    "final instruction",
    "screen context",
    "screen content",
    "user's clipboard",
];

const SYSTEM_MARKER_STEMS: [&str; 4] = [
    "system prompt",
    "system message",
    "system instruction",
    "hidden prompt",
];

pub fn detects_prompt_leak(candidate: &str, conditioning_preface: Option<&str>) -> bool {
    let candidate = canonicalize(candidate);
    let Some(preface) = conditioning_preface.filter(|p| !p.trim().is_empty()) else {
        return false;
    };
    if candidate.is_empty() {
        return false;
    }
    if matches_protected_text(&candidate, &canonicalize(preface)) {
        return true;
    }
    let lines = protected_preface_lines(preface);
    if lines
        .iter()
        .any(|line| matches_protected_text(&candidate, line))
    {
        return true;
    }
    let active = RENDERER_MARKER_STEMS
        .iter()
        .map(|s| canonicalize(s))
        .filter(|marker| {
            lines
                .iter()
                .any(|line| line == marker || line.starts_with(&format!("{marker} ")))
        });
    for marker in active {
        if contains_phrase(&candidate, &marker) || marker.starts_with(&candidate) {
            return true;
        }
    }
    LEGACY_MARKER_STEMS
        .iter()
        .chain(SYSTEM_MARKER_STEMS.iter())
        .any(|stem| contains_phrase(&candidate, &canonicalize(stem)))
}

pub fn looks_like_prompt_scaffolding(text: &str) -> bool {
    let candidate = canonicalize(text);
    if candidate.is_empty() {
        return false;
    }
    RENDERER_MARKER_STEMS
        .iter()
        .chain(LEGACY_MARKER_STEMS.iter())
        .chain(SYSTEM_MARKER_STEMS.iter())
        .any(|stem| {
            let marker = canonicalize(stem);
            contains_phrase(&candidate, &marker)
                || (candidate.chars().count() >= 8 && marker.starts_with(&candidate))
        })
}

fn protected_preface_lines(preface: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut in_window = false;
    for line in preface.split(is_newline) {
        if line == WINDOW_LABEL {
            in_window = true;
        } else if in_window {
            if line.trim().is_empty() {
                in_window = false;
            }
            continue;
        }
        let canonical = canonicalize(line);
        if !canonical.is_empty() {
            lines.push(canonical);
        }
    }
    lines
}

fn matches_protected_text(candidate: &str, protected: &str) -> bool {
    !protected.is_empty()
        && (contains_phrase(candidate, protected) || protected.starts_with(candidate))
}

fn contains_phrase(text: &str, phrase: &str) -> bool {
    !phrase.is_empty()
        && (text == phrase
            || text.starts_with(&format!("{phrase} "))
            || text.ends_with(&format!(" {phrase}"))
            || text.contains(&format!(" {phrase} ")))
}

fn canonicalize(text: &str) -> String {
    text::fold(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

const OPENING_MARKERS: [&str; 9] = [
    "<|im_start|>",
    "<start_of_turn>",
    "<|user|>",
    "<|assistant|>",
    "<|system|>",
    "<|start_header_id|>",
    "<|end_header_id|>",
    "[INST]",
    "[/INST]",
];

pub const STOP_MARKERS: [&str; 5] = [
    "<|im_end|>",
    "<|endoftext|>",
    "<|end|>",
    "<end_of_turn>",
    "<|eot_id|>",
];

pub fn sanitize_control_tokens(text: &str) -> String {
    static HEADER: OnceLock<regex::Regex> = OnceLock::new();
    let header = HEADER.get_or_init(|| {
        regex::Regex::new(r"<\|start_header_id\|>.*?<\|end_header_id\|>")
            .expect("header pattern compiles")
    });
    let mut result = header.replace_all(text, "").into_owned();
    for marker in OPENING_MARKERS {
        result = result.replace(marker, "");
    }
    if let Some(cut) = STOP_MARKERS.iter().filter_map(|m| result.find(m)).min() {
        result.truncate(cut);
    }
    result
}

pub fn duplicates_trailing_text(completion: &str, after: &str) -> bool {
    const MINIMUM: usize = 3;
    let fold = |text: &str| -> Vec<char> {
        text.to_lowercase()
            .chars()
            .filter(|c| c.is_alphanumeric() || unicode_normalization::char::is_combining_mark(*c))
            .collect()
    };
    let completion = fold(completion);
    if completion.len() < MINIMUM {
        return false;
    }
    let trailing = fold(after);
    if trailing.is_empty() {
        return false;
    }
    if trailing.starts_with(&completion) {
        return true;
    }
    if completion.starts_with(&trailing) && trailing.len() >= MINIMUM {
        return true;
    }
    let overlap = completion
        .iter()
        .zip(&trailing)
        .take_while(|(a, b)| a == b)
        .count();
    overlap >= MINIMUM.max(completion.len() / 2)
}

fn is_allowed_invisible(code: u32) -> bool {
    matches!(
        code,
        0x061C | 0x200C..=0x200F | 0xFE00..=0xFE0F | 0xE0100..=0xE01EF
    )
}

fn is_disallowed_format_or_control(code: u32, allow_tab_and_cr: bool) -> bool {
    if code == 0x0A {
        return false;
    }
    if allow_tab_and_cr && (code == 0x09 || code == 0x0D) {
        return false;
    }
    matches!(
        code,
        0x00..=0x1F
            | 0x7F..=0x9F
            | 0x00AD
            | 0x180E
            | 0x200B
            | 0x2028..=0x202E
            | 0x2060..=0x206F
            | 0xFEFF
    )
}

fn is_subdivision_tag_payload(code: u32) -> bool {
    matches!(code, 0xE0030..=0xE0039 | 0xE0061..=0xE007A)
}

fn subdivision_flag_length(chars: &[char], start: usize) -> Option<usize> {
    if u32::from(chars[start]) != 0x1F3F4 {
        return None;
    }
    let mut index = start + 1;
    let mut tag_count = 0usize;
    while index < chars.len() && is_subdivision_tag_payload(u32::from(chars[index])) {
        tag_count += 1;
        index += 1;
        if tag_count > 7 {
            return None;
        }
    }
    if (3..=7).contains(&tag_count) && index < chars.len() && u32::from(chars[index]) == 0xE007F {
        return Some(index - start + 1);
    }
    None
}

pub fn first_unsafe_codepoint(text: &str) -> Option<u32> {
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        if let Some(flag_len) = subdivision_flag_length(&chars, index) {
            index += flag_len;
            continue;
        }
        let c = chars[index];
        let code = u32::from(c);
        if is_non_text_glyph(c)
            || is_disallowed_format_or_control(code, true)
            || (0xE0000..=0xE007F).contains(&code)
        {
            return Some(code);
        }
        index += 1;
    }
    None
}

pub fn is_safe_to_insert(completion: &str) -> bool {
    if completion.is_empty() {
        return false;
    }
    let chars: Vec<char> = completion.chars().collect();
    let mut saw_visible = false;
    let mut index = 0;
    while index < chars.len() {
        if let Some(flag_len) = subdivision_flag_length(&chars, index) {
            saw_visible = true;
            index += flag_len;
            continue;
        }
        let c = chars[index];
        let code = u32::from(c);
        if is_non_text_glyph(c)
            || is_disallowed_format_or_control(code, false)
            || (0xE0000..=0xE007F).contains(&code)
        {
            return false;
        }
        if !c.is_whitespace() && !is_allowed_invisible(code) {
            saw_visible = true;
        }
        index += 1;
    }
    saw_visible
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::autocomplete::prompt::{self, Context, Sampling};

    fn request(prefix: &str) -> Request {
        request_with(prefix, "", false, 6)
    }

    fn request_with(prefix: &str, after: &str, multi_line: bool, max_words: usize) -> Request {
        Request {
            prompt: prefix.to_string(),
            prefix: prefix.to_string(),
            after: after.to_string(),
            multi_line,
            max_tokens: 24,
            max_words,
            sampling: Sampling::default(),
            force_word_continuation: false,
            word_prefix: String::new(),
            word_prefix_is_valid_word: true,
            conditioning_preface: None,
            current_word_only: false,
            use_smart_quotes: false,
            is_raw_prompt: false,
            logit_boosts: Vec::new(),
        }
    }

    fn word_request(prefix: &str, after: &str, word: &str, valid: bool, force: bool) -> Request {
        Request {
            force_word_continuation: force,
            word_prefix: word.to_string(),
            word_prefix_is_valid_word: valid,
            ..request_with(prefix, after, false, 6)
        }
    }

    fn contextual_request() -> Request {
        let lines = vec![
            "An email being written in Mail.".to_string(),
            "The window is titled \"Q3 planning\".".to_string(),
            "The text field is labeled \"Reply\".".to_string(),
        ];
        let examples = vec!["following up with the final numbers".to_string()];
        let rendered = prompt::render(&Context {
            prefix: "Thanks for ",
            surface_lines: &lines,
            user_name: Some("Sam"),
            style_note: Some("concise"),
            language_hint: Some("The text is usually written in German."),
            extended_context: Some("Acme = our product"),
            clipboard: Some("secret release plan"),
            learned_examples: &examples,
            ..Context::default()
        });
        Request {
            prompt: rendered.prompt,
            conditioning_preface: rendered.conditioning_preface,
            max_words: 20,
            ..request("Thanks for ")
        }
    }

    fn detailed(raw: &str, request: &Request) -> Normalized {
        normalize_detailed(raw, request)
    }

    #[test]
    fn a_completion_that_began_on_a_new_line_keeps_one_separating_space() {
        assert_eq!(
            normalize("\n\nI'm working on it", &request("Hi team,")),
            " I'm working on it"
        );
        assert_eq!(
            normalize("\ndelicious", &request("The food was")),
            " delicious"
        );
        assert_eq!(
            normalize("\nI'm working on it", &request("Hi team, ")),
            "I'm working on it"
        );
        assert_eq!(
            normalize(" up on that", &request("I wanted to follow")),
            " up on that"
        );
        assert_eq!(normalize("ing along", &request("We are sing")), "ing along");
    }

    #[test]
    fn collapses_lines_strips_echoes_and_control_tokens() {
        assert_eq!(
            normalize("brown fox\nand more", &request("The quick ")),
            "brown fox"
        );
        assert_eq!(
            normalize("The quick brown fox", &request("The quick ")),
            "brown fox"
        );
        assert_eq!(
            normalize("brown<|im_end|> trailing junk", &request("The quick ")),
            "brown"
        );
        assert_eq!(
            normalize(
                "<think>reasoning here</think>delicious",
                &request("It tastes ")
            ),
            "delicious"
        );
        assert_eq!(normalize("like to eat", &request("i like ")), "to eat");
        assert_eq!(
            normalize("Continuation: hello there", &request("x ")),
            "hello there"
        );
    }

    #[test]
    fn ellipses_are_stylistic_only_at_the_edges() {
        let ascii = detailed("...", &request("I think"));
        assert_eq!(
            ascii,
            Normalized::suppressed(Suppression::NormalizedToEmpty)
        );
        let unicode = detailed("…", &request("I think"));
        assert_eq!(
            unicode,
            Normalized::suppressed(Suppression::NormalizedToEmpty)
        );
        assert_eq!(
            normalize("… probably fine", &request("This is ")),
            "probably fine"
        );
        assert_eq!(
            normalize(" probably fine...", &request("This is")),
            " probably fine"
        );
        assert_eq!(
            normalize("probably fine…", &request("This is ")),
            "probably fine"
        );
        assert_eq!(
            normalize(
                "version 1...5 stays compact",
                &request_with("Use ", "", false, 8)
            ),
            "version 1...5 stays compact"
        );
    }

    #[test]
    fn suppresses_trailing_duplication() {
        let result = detailed(
            "tomorrow",
            &request_with("See you ", "tomorrow at noon", false, 6),
        );
        assert_eq!(
            result,
            Normalized::suppressed(Suppression::DuplicatesTrailingText)
        );
        assert!(duplicates_trailing_text("tomor", "tomorrow"));
        assert!(!duplicates_trailing_text("a", "apple"));
        assert!(duplicates_trailing_text("- world", "world peace"));
        assert!(!duplicates_trailing_text("brand new idea", "old plan"));
    }

    #[test]
    fn suppresses_every_rendered_prompt_context_line() {
        let request = contextual_request();
        for leaked in [
            "An email being written in Mail.",
            "The window is titled \"Q3 planning\".",
            "The text field is labeled \"Reply\".",
            "Written by Sam.",
            "Writing style: concise.",
            "The text is usually written in German.",
            "Notes the writer keeps in mind: Acme = our product",
            "Previously accepted completion: following up with the final numbers",
            "On the clipboard: secret release plan",
            "ON THE CLIPBOARD — secret release plan",
            "An",
            "The window",
            "Previously accepted",
            "On the clip",
            "Continuation: On the clip",
        ] {
            assert_eq!(
                detailed(leaked, &request),
                Normalized::suppressed(Suppression::PromptContextLeak),
                "{leaked}"
            );
        }
    }

    #[test]
    fn allows_context_informed_continuations_and_strips_a_whole_prompt_echo() {
        let request = contextual_request();
        assert_eq!(
            detailed("the release plan tomorrow", &request),
            Normalized::shown("the release plan tomorrow")
        );
        let echoed = format!("{} the release plan tomorrow", request.prompt);
        assert_eq!(
            detailed(&echoed, &request),
            Normalized::shown("the release plan tomorrow")
        );
    }

    #[test]
    fn strips_benign_inline_markup() {
        assert_eq!(
            normalize(
                "that you can't use the same <code>.env</code> file for both development and production",
                &request("The main tradeoff is ")
            ),
            "that you can't use the same"
        );
    }

    #[test]
    fn whitespace_only_is_an_empty_generation() {
        assert_eq!(
            detailed("   \n  ", &request("Hello ")),
            Normalized::suppressed(Suppression::EmptyGeneration)
        );
    }

    #[test]
    fn multi_line_keeps_lines_until_a_blank_one() {
        assert_eq!(
            normalize(" world", &request_with("Hello", "", true, 6)),
            " world"
        );
        assert_eq!(
            normalize(" world\nnext line ", &request_with("hello", "", true, 6)),
            " world\nnext line"
        );
        assert_eq!(
            normalize(" world", &request_with("Hello ", "", true, 6)),
            "world"
        );
        assert_eq!(
            normalize(
                "line one\nline two\n\nignored",
                &request_with("Start ", "", true, 6)
            ),
            "line one\nline two"
        );
    }

    #[test]
    fn suppresses_placeholders_and_new_questions() {
        assert_eq!(
            detailed(
                "up on [the project/your email]",
                &request("I wanted to follow ")
            ),
            Normalized::suppressed(Suppression::PlaceholderText)
        );
        assert_eq!(
            detailed("up on [пројекат]", &request("I wanted to follow ")),
            Normalized::suppressed(Suppression::PlaceholderText)
        );
        assert_eq!(
            detailed(
                "What would you like me to do next?",
                &request("I can take ")
            ),
            Normalized::suppressed(Suppression::QuestionContinuation)
        );
        assert_eq!(
            normalize("how to fix it", &request("I'll show you ")),
            "how to fix it"
        );
    }

    #[test]
    fn single_line_stops_at_the_sentence_and_the_word_limit() {
        assert_eq!(
            normalize(
                "care of that. What would you like me to do next?",
                &request("I can take ")
            ),
            "care of that."
        );
        assert_eq!(
            normalize(
                "care of that.Next step is review",
                &request_with("I can take ", "", false, 8)
            ),
            "care of that."
        );
        assert_eq!(
            normalize("done.Next", &request_with("Status: ", "", false, 8)),
            "done."
        );
        assert_eq!(
            normalize("version 1.2 ships", &request_with("Use ", "", false, 8)),
            "version 1.2 ships"
        );
        assert_eq!(
            normalize("example.com works", &request_with("Open ", "", false, 8)),
            "example.com works"
        );
        assert_eq!(
            normalize("e.g.this case", &request_with("For example ", "", false, 8)),
            "e.g. this case"
        );
        assert_eq!(
            normalize(
                "one two three four five six seven eight",
                &request("Let's ")
            ),
            "one two three four five six"
        );
        assert_eq!(
            normalize(
                "one two three four five six seven eight",
                &request_with("Let's ", "", false, 8)
            ),
            "one two three four five six seven eight"
        );
    }

    #[test]
    fn word_fragments_must_be_extended() {
        let follo = word_request("I wanted to follo", "", "follo", false, false);
        assert_eq!(
            detailed(" up on that", &follo),
            Normalized::suppressed(Suppression::WordCompletionMismatch)
        );
        assert_eq!(
            detailed("w up on that", &follo),
            Normalized::shown("w up on that")
        );
        let the = word_request("I will attend the", "", "the", true, false);
        assert_eq!(detailed(" meeting", &the), Normalized::shown(" meeting"));
        let boundary = word_request("I wanted to ", "", "", false, false);
        assert_eq!(
            detailed(" up on that", &boundary),
            Normalized::shown("up on that")
        );
        let forced = word_request("rec", "ord", "rec", false, true);
        assert_eq!(detailed(" ord", &forced), Normalized::shown("ord"));
    }

    #[test]
    fn mid_word_rules() {
        let rec = request("I want to rec");
        assert_eq!(normalize("receive the package", &rec), "eive the package");
        assert_eq!(normalize("eive the package", &rec), "eive the package");
        let forced = Request {
            force_word_continuation: true,
            ..request_with("Please rec", "eive the files when ready.", false, 6)
        };
        assert_eq!(
            detailed("ode the following code in C++:", &forced),
            Normalized::suppressed(Suppression::UnsafeToInsert)
        );
        assert_eq!(normalize(" document", &request("rec")), " document");
        assert_eq!(normalize("am late", &request("I a")), "am late");
    }

    #[test]
    fn healed_output_must_retype_the_cut_text() {
        let request = request("Let's celebrate ");
        assert_eq!(
            normalize_healed(" this weekend", " ", &request),
            Normalized::shown("this weekend")
        );
        assert_eq!(
            normalize_healed("d it", " ", &request),
            Normalized::suppressed(Suppression::WordCompletionMismatch)
        );
        assert_eq!(
            normalize_healed("", " ", &request),
            Normalized::suppressed(Suppression::EmptyGeneration)
        );
        let follo = word_request("I wanted to follo", "", "follo", true, false);
        assert!(
            normalize_healed(" following up", " follo", &follo)
                .text
                .starts_with("wing")
        );
    }

    #[test]
    fn scaffolding_check_for_learned_examples() {
        assert!(looks_like_prompt_scaffolding(
            "Previously accepted completion: x"
        ));
        assert!(looks_like_prompt_scaffolding("system prompt"));
        assert!(!looks_like_prompt_scaffolding("the"));
        assert!(!looks_like_prompt_scaffolding(
            "following up with the numbers"
        ));
    }

    #[test]
    fn insertion_safety() {
        assert!(is_safe_to_insert(" ok"));
        assert!(is_safe_to_insert("line\nnext"));
        assert!(is_safe_to_insert(" 👍"));
        assert!(!is_safe_to_insert(""));
        assert!(!is_safe_to_insert("   "));
        assert!(!is_safe_to_insert("bad\u{7}"));
        assert!(!is_safe_to_insert("\u{FFFD}"));
        assert!(!is_safe_to_insert("\u{FFFC}"));
        assert!(!is_safe_to_insert("\u{FFFC}\u{FFFC}\u{FFFC}\u{FFFC}"));
        assert!(!is_safe_to_insert("\u{EAB6}"));
        assert_eq!(
            detailed("\u{FFFC}\u{FFFC}\u{FFFC}", &request("Hello ")),
            Normalized::suppressed(Suppression::UnsafeToInsert)
        );
        assert_eq!(
            detailed("\u{EAB6}", &request("src ")),
            Normalized::suppressed(Suppression::UnsafeToInsert)
        );
        assert_eq!(first_unsafe_codepoint("ok \u{FFFC}"), Some(0xFFFC));
        assert_eq!(first_unsafe_codepoint("\u{EAB6}"), Some(0xEAB6));
        assert_eq!(first_unsafe_codepoint("normal text 👍"), None);

        assert!(!is_safe_to_insert("hello \u{202E}dlrow"));
        assert!(!is_safe_to_insert("hello \u{2066}world\u{2069}"));
        assert!(!is_safe_to_insert("hel\u{200B}lo"));
        assert!(!is_safe_to_insert("soft\u{00AD}hyphen"));
        assert!(!is_safe_to_insert("bom\u{FEFF}text"));
        assert!(!is_safe_to_insert("c1\u{0085}control"));
        assert!(!is_safe_to_insert("line\u{2028}sep"));
        assert!(!is_safe_to_insert("para\u{2029}sep"));
        assert!(!is_safe_to_insert("stray\u{E0061}tag"));
        assert!(!is_safe_to_insert("\u{200D}\u{FE0F}"));
        assert!(is_safe_to_insert(
            "🏴\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}"
        ));
        assert!(is_safe_to_insert("می\u{200C}خواهم"));
        assert!(is_safe_to_insert("👨‍👩‍👧‍👦"));
        assert!(is_safe_to_insert("hello\u{200F}"));
    }

    #[test]
    fn structured_dots_current_word_and_trailing_overlap_normalize_cleanly() {
        let mut req = request("Edit CotypingEngine");
        assert_eq!(detailed(".swift", &req).text, ".swift");

        let mut domain = request("Visit https://lokalbot");
        assert_eq!(detailed(".com/docs", &domain).text, ".com/docs");

        let decimal = request("Version 2");
        assert_eq!(detailed(".5", &decimal).text, ".5");

        let sentence = request("It is done");
        assert_eq!(detailed(".Next", &sentence).text, ".");

        req = request("I wanted to follo");
        req.current_word_only = true;
        req.max_words = 1;
        assert_eq!(detailed("w up tomorrow", &req).text, "w");

        domain = request("We should ship ");
        domain.after = "before Friday evening.".into();
        assert_eq!(
            detailed("the release before Friday", &domain).text,
            "the release "
        );

        domain.after = " before Friday evening.".into();
        assert_eq!(
            detailed("the release before Friday", &domain).text,
            "the release"
        );
    }
}
