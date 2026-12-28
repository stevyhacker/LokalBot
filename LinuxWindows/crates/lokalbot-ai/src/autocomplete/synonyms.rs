use std::collections::HashSet;

use lokalbot_core::text::redaction as redact;

use super::normalize::{is_safe_to_insert, looks_like_prompt_scaffolding, sanitize_control_tokens};
use super::text::is_letter;

pub const MINIMUM_LENGTH: usize = 2;
pub const MAXIMUM_LENGTH: usize = 48;
pub const MAXIMUM_WORDS: usize = 4;
pub const DEFAULT_LIMIT: usize = 5;
pub const MINIMUM_DELAY_MS: u32 = 200;
pub const MAXIMUM_DELAY_MS: u32 = 2_000;
pub const DEFAULT_DELAY_MS: u32 = 600;

pub fn eligible_selection(raw: &str) -> Option<&str> {
    if raw.contains(['\n', '\r']) {
        return None;
    }
    let trimmed = raw.trim();
    let char_count = trimmed.chars().count();
    if !(MINIMUM_LENGTH..=MAXIMUM_LENGTH).contains(&char_count) {
        return None;
    }
    let words = trimmed.split_whitespace().count();
    if words == 0 || words > MAXIMUM_WORDS || !trimmed.chars().any(is_letter) {
        return None;
    }
    let lower = trimmed.to_lowercase();
    if lower.contains("://") || lower.contains("www.") || lower.contains('@') {
        return None;
    }
    if trimmed.chars().any(|c| {
        matches!(
            c,
            '/' | '\\' | '_' | '{' | '}' | '[' | ']' | '=' | ';' | '<' | '>' | '`' | '$' | '|'
        )
    }) {
        return None;
    }
    if redact(trimmed).1 > 0 {
        return None;
    }
    Some(trimmed)
}

pub fn prompt(before: &str, selected: &str, after: &str, limit: usize) -> String {
    let clean_before = tail_line(before, 160);
    let clean_after = head_line(after, 160);
    let count = limit.clamp(1, 9);
    format!(
        "Sentence: {clean_before}[{selected}]{clean_after}\n{count} natural synonyms that fit [{selected}] in this sentence, one per line:\n1."
    )
}

pub fn parse_candidates(raw: &str, original: &str, limit: usize) -> Vec<String> {
    let original_lower = original.trim().to_lowercase();
    let scrubbed = strip_thinking_blocks(&sanitize_control_tokens(&raw.replace('\r', "")));
    let mut results = Vec::new();
    let mut seen = HashSet::new();
    seen.insert(original_lower);
    for line in scrubbed.lines() {
        let Some(cleaned) = clean_candidate_line(line) else {
            continue;
        };
        let key = cleaned.to_lowercase();
        if key.is_empty() || !seen.insert(key) {
            continue;
        }
        if looks_like_prompt_scaffolding(&cleaned)
            || !is_safe_to_insert(&cleaned)
            || redact(&cleaned).1 > 0
        {
            continue;
        }
        results.push(transfer_case(original, &cleaned));
        if results.len() >= limit {
            break;
        }
    }
    results
}

pub fn transfer_case(source: &str, candidate: &str) -> String {
    let letters: Vec<char> = source.chars().filter(|c| is_letter(*c)).collect();
    if letters.is_empty() {
        return candidate.to_string();
    }
    if letters.len() > 1 && letters.iter().all(|c| c.is_uppercase()) {
        return candidate.to_uppercase();
    }
    if source.chars().next().is_some_and(char::is_uppercase) {
        let mut chars = candidate.chars();
        if let Some(first) = chars.next() {
            return format!("{}{}", first.to_uppercase(), chars.as_str());
        }
    }
    if source.chars().next().is_some_and(char::is_lowercase) {
        let mut chars = candidate.chars();
        if let Some(first) = chars.next()
            && first.is_uppercase()
            && !chars.as_str().chars().any(char::is_uppercase)
        {
            return format!("{}{}", first.to_lowercase(), chars.as_str());
        }
    }
    candidate.to_string()
}

fn strip_thinking_blocks(text: &str) -> String {
    if !text.contains("<think>") {
        return text.to_string();
    }
    let mut result = text.to_string();
    while let Some(open) = result.find("<think>") {
        if let Some(close) = result[open..].find("</think>") {
            result.replace_range(open..open + close + "</think>".len(), "");
        } else {
            result.truncate(open);
            break;
        }
    }
    result
}

fn clean_candidate_line(line: &str) -> Option<String> {
    let mut text = line.trim();
    if text.is_empty() {
        return None;
    }
    text = strip_list_prefix(text).trim();
    for sep in [" (", " - ", " — "] {
        if let Some(idx) = text.find(sep) {
            text = &text[..idx];
        }
    }
    text = text
        .trim_matches(['"', '\'', '“', '”', '‘', '’', '[', ']'])
        .trim_end_matches(['.', ',', ';', ':', '!', '?'])
        .trim();
    let count = text.chars().count();
    if !(MINIMUM_LENGTH..=MAXIMUM_LENGTH).contains(&count) {
        return None;
    }
    let words = text.split_whitespace().count();
    if words == 0 || words > MAXIMUM_WORDS + 1 || !text.chars().any(is_letter) {
        return None;
    }
    Some(text.to_string())
}

fn strip_list_prefix(text: &str) -> &str {
    let bytes = text.as_bytes();
    let mut idx = 0;
    while idx < bytes.len() && bytes[idx].is_ascii_digit() {
        idx += 1;
    }
    if idx > 0 && matches!(bytes.get(idx), Some(b'.' | b')')) {
        return text[idx + 1..].trim_start();
    }
    for prefix in ["- ", "* ", "• "] {
        if let Some(rest) = text.strip_prefix(prefix) {
            return rest;
        }
    }
    text
}

fn tail_line(text: &str, max_chars: usize) -> String {
    let line = text.rsplit('\n').next().unwrap_or("");
    let total = line.chars().count();
    if total <= max_chars {
        return line.to_string();
    }
    line.chars().skip(total - max_chars).collect()
}

fn head_line(text: &str, max_chars: usize) -> String {
    let line = text.split('\n').next().unwrap_or("");
    line.chars().take(max_chars).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_eligible_word_and_short_phrase_selections() {
        assert_eq!(eligible_selection(" quick "), Some("quick"));
        assert_eq!(eligible_selection("very clear"), Some("very clear"));
        assert_eq!(eligible_selection("a"), None);
        assert_eq!(eligible_selection("one two three four five"), None);
        assert_eq!(eligible_selection("https://example.com"), None);
        assert_eq!(eligible_selection("foo_bar"), None);
        assert_eq!(eligible_selection("line 1\nline 2"), None);
    }

    #[test]
    fn parses_deduplicates_and_transfers_case() {
        let raw = " 1. brief\n2. Concise (short)\n3. quick\n4. succinct\n5. brief\n6. crisp";
        assert_eq!(
            parse_candidates(raw, "quick", 5),
            vec!["brief", "concise", "succinct", "crisp"]
        );
        assert_eq!(
            parse_candidates("1. brief\n2. concise", "Quick", 5),
            vec!["Brief", "Concise"]
        );
        assert_eq!(parse_candidates("1. brief", "QUICK", 5), vec!["BRIEF"]);
    }

    #[test]
    fn parse_candidates_strips_complete_and_dangling_thinking_blocks() {
        assert_eq!(
            parse_candidates("<think>reasoning</think>rapid\n2. swift", "fast", 5),
            vec!["rapid", "swift"]
        );
        assert_eq!(
            parse_candidates(
                "<think>first</think>rapid\n<think>second</think>2. swift",
                "fast",
                5
            ),
            vec!["rapid", "swift"]
        );
        assert!(parse_candidates("<think>unterminated reasoning\n2. leaked", "fast", 5).is_empty());
    }
}
