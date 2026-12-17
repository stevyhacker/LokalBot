use std::collections::HashSet;

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

fn strip_delimited(input: &str, open: char, close: char, only_known_noise: bool) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find(open) {
        out.push_str(&rest[..start]);
        let after_open = &rest[start + open.len_utf8()..];
        let Some(end) = after_open.find(close) else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let inside = &after_open[..end];
        let drop_tag = !only_known_noise || is_known_noise_tag(open, inside);
        if drop_tag {
            out.push(' ');
        } else {
            out.push(open);
            out.push_str(inside);
            out.push(close);
        }
        rest = &after_open[end + close.len_utf8()..];
    }
    out.push_str(rest);
    out
}

fn is_known_noise_tag(open: char, inside: &str) -> bool {
    let normalized = inside
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    match open {
        '[' => matches!(
            normalized.as_str(),
            "blank_audio"
                | "blank audio"
                | "silence"
                | "music"
                | "applause"
                | "laughter"
                | "inaudible"
                | "no_speech"
                | "no speech"
                | "sound"
                | "noise"
        ),
        '(' => matches!(
            normalized.as_str(),
            "cough"
                | "coughs"
                | "coughing"
                | "music"
                | "laughter"
                | "applause"
                | "silence"
                | "sigh"
                | "sighs"
                | "sniffling"
                | "throat clearing"
                | "background noise"
                | "blank_audio"
                | "blank audio"
                | "inaudible"
                | "cheering"
        ),
        '*' => matches!(
            normalized.as_str(),
            "laugh" | "laughs" | "cough" | "coughs" | "sigh" | "sighs" | "music"
        ),
        _ => false,
    }
}

pub fn normalized_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find("<|") {
        out.push_str(&rest[..start]);
        out.push(' ');
        match rest[start + 2..].find("|>") {
            Some(end) => rest = &rest[start + 2 + end + 2..],
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    let cleaned = out.replace(['♪', '♫'], " ");
    let cleaned = strip_delimited(&cleaned, '[', ']', true);
    let cleaned = strip_delimited(&cleaned, '(', ')', true);
    let cleaned = strip_delimited(&cleaned, '*', '*', true);
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let outside = strip_delimited(&collapsed, '[', ']', false);
    let outside = strip_delimited(&outside, '(', ')', false);
    let outside = strip_delimited(&outside, '*', '*', false);
    if outside.chars().any(char::is_alphanumeric) {
        collapsed
    } else {
        String::new()
    }
}

pub fn folded_words(text: &str) -> Vec<String> {
    let folded: String = text
        .nfd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect();
    folded
        .split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '’')
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

pub fn normalized_prompt(prompt: Option<&str>) -> Option<&str> {
    prompt.map(str::trim).filter(|p| !p.is_empty())
}

pub struct PromptEcho {
    words: HashSet<String>,
    terms: HashSet<String>,
}

impl PromptEcho {
    pub fn new(prompt: Option<&str>) -> Option<Self> {
        let prompt = normalized_prompt(prompt)?;
        let terms: Vec<String> = prompt
            .split([',', ';', '\n', '\r'])
            .map(|term| folded_words(term).join(" "))
            .filter(|term| !term.is_empty())
            .collect();
        if terms.is_empty() {
            return None;
        }
        let words = terms
            .iter()
            .flat_map(|t| t.split(' ').map(str::to_string))
            .collect();
        Some(Self {
            words,
            terms: terms.into_iter().collect(),
        })
    }

    pub fn matches(&self, text: &str) -> bool {
        let row = folded_words(text);
        if row.len() < 2 || !row.iter().all(|w| self.words.contains(w)) {
            return false;
        }
        !self.terms.contains(&row.join(" "))
    }
}

pub fn prompt_terms(prompt: Option<&str>) -> Vec<String> {
    let Some(prompt) = normalized_prompt(prompt) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut total = 0usize;
    let mut terms = Vec::new();
    for raw in prompt.split([',', ';', '\n', '\r']) {
        let term = raw
            .trim()
            .trim_end_matches(['.', '!', '?'])
            .trim()
            .replace('\0', "");
        let chars = term.chars().count();
        if !(2..=60).contains(&chars) || !seen.insert(folded_words(&term).join(" ")) {
            continue;
        }
        if terms.len() == 40 || total + chars > 480 {
            break;
        }
        total += chars;
        terms.push(term);
    }
    terms
}

pub fn join_texts<'a>(texts: impl IntoIterator<Item = &'a str>) -> String {
    let mut out = String::new();
    for text in texts {
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        let joins_cjk =
            out.chars().last().is_some_and(is_cjk) && text.chars().next().is_some_and(is_cjk);
        if !out.is_empty() && !joins_cjk {
            out.push(' ');
        }
        out.push_str(text);
    }
    out
}

pub fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3040..=0x30FF | 0x31F0..=0x31FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF
        | 0xFF66..=0xFF9D | 0xAC00..=0xD7AF | 0x20000..=0x2FA1F | 0x30000..=0x323AF
        | 0x3000..=0x303F | 0xFF00..=0xFF65)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_like_macos() {
        assert_eq!(
            normalized_text("<|en|><|transcribe|> Hello   world <|0.00|>"),
            "Hello world"
        );
        assert_eq!(normalized_text("  ... "), "");
        assert_eq!(normalized_text("<|nospeech|>"), "");
        assert_eq!(normalized_text("[BLANK_AUDIO]"), "");
        assert_eq!(normalized_text("(coughing) ♪"), "");
        assert_eq!(normalized_text("[gunshot]"), "");
        assert_eq!(
            normalized_text("(coughing) Hello (briefly) world"),
            "Hello (briefly) world"
        );
        assert_eq!(normalized_text("a <|broken"), "a <|broken");
    }

    #[test]
    fn prompt_echo_rules() {
        let echo = PromptEcho::new(Some("Weekly sync\nMila Novak, Orion Launch, Acme.")).unwrap();
        assert!(echo.matches("Mila Novak, Orion Launch, Acme."));
        assert!(echo.matches("orion launch acme"));
        assert!(
            !echo.matches("Mila Novak"),
            "one listed term may be real speech"
        );
        assert!(!echo.matches("Mila said the launch slipped"));
        assert!(PromptEcho::new(Some("   ")).is_none());
        assert!(echo.matches("MILA NOVÁK, Acme"));
    }

    #[test]
    fn hotword_terms() {
        assert_eq!(
            prompt_terms(Some("Mila Novak, Orion Launch, Acme.")),
            vec!["Mila Novak", "Orion Launch", "Acme"]
        );
        assert_eq!(prompt_terms(Some("a, OK, ok")), vec!["OK"]);
        assert!(prompt_terms(None).is_empty());
    }

    #[test]
    fn joins_cjk_without_spaces() {
        assert_eq!(join_texts(["你好", "世界"]), "你好世界");
        assert_eq!(join_texts(["Hello", "world", ""]), "Hello world");
    }
}
