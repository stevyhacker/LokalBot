use super::{Issue, Result};
use std::ops::Range;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Selection {
    Phrase(String),
    All,
    Start,
    End,
    Clear,
}

impl Selection {
    pub fn parse(words: &str) -> Option<Self> {
        match words {
            "select all" | "select all text" => Some(Self::All),
            "go to the start" | "move to the start" | "move to the beginning" => Some(Self::Start),
            "go to the end" | "move to the end" => Some(Self::End),
            "clear selection" | "clear the selection" | "deselect" => Some(Self::Clear),
            _ => {
                let phrase = words.strip_prefix("select ")?.trim();
                if phrase.is_empty()
                    || phrase.len() > 160
                    || !phrase
                        .chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '\'' | '’'))
                {
                    return None;
                }
                Some(Self::Phrase(phrase.to_owned()))
            }
        }
    }

    pub fn unique_phrase(text: &str, phrase: &str) -> Result<Range<usize>> {
        if phrase.trim().is_empty() || phrase.len() > 160 {
            return Err(Issue::Unsupported);
        }
        let fold = |s: &str| -> String {
            s.nfd()
                .filter(|c| !is_combining_mark(*c))
                .flat_map(char::to_lowercase)
                .collect()
        };
        let parts: Vec<String> = phrase
            .split_whitespace()
            .map(fold)
            .filter(|part| !part.is_empty())
            .collect();
        if parts.is_empty() {
            return Err(Issue::Unsupported);
        }
        let is_word = |c: char| c.is_alphanumeric() || c == '_' || is_combining_mark(c);
        let match_part = |mut s: &str, target: &str| -> Option<usize> {
            let mut matched = String::new();
            let mut consumed = 0usize;
            for (idx, ch) in s.char_indices() {
                if matched.len() == target.len() && !is_combining_mark(ch) {
                    return Some(consumed);
                }
                if !is_combining_mark(ch) {
                    let piece: String = ch
                        .to_string()
                        .nfd()
                        .filter(|c| !is_combining_mark(*c))
                        .flat_map(char::to_lowercase)
                        .collect();
                    matched.push_str(&piece);
                    if !target.starts_with(&matched) {
                        return None;
                    }
                }
                consumed = idx + ch.len_utf8();
            }
            s = &s[consumed..];
            let _ = s;
            (matched == target).then_some(consumed)
        };
        let mut hits = text.char_indices().filter_map(|(start, ch)| {
            if is_combining_mark(ch) {
                return None;
            }
            if text[..start].chars().next_back().is_some_and(is_word) {
                return None;
            }
            let mut rest = &text[start..];
            for (i, part) in parts.iter().enumerate() {
                if i > 0 {
                    rest = rest.trim_start_matches(' ');
                }
                let used = match_part(rest, part)?;
                rest = &rest[used..];
            }
            let stop = text.len() - rest.len();
            if stop <= start || text[stop..].chars().next().is_some_and(is_word) {
                return None;
            }
            Some(start..stop)
        });
        let range = hits.next().ok_or(Issue::Unsupported)?;
        if hits.next().is_some() {
            return Err(Issue::Ambiguous);
        }
        Ok(range)
    }

    pub(crate) fn resolve(&self, text: &str, end: usize, utf16: bool) -> Result<Range<usize>> {
        let count = |s: &str| {
            if utf16 {
                s.encode_utf16().count()
            } else {
                s.chars().count()
            }
        };
        let total = count(text);
        match self {
            Self::Start => Ok(0..0),
            Self::End => Ok(total..total),
            Self::Clear if end <= total => Ok(end..end),
            Self::All if total != 0 => Ok(0..total),
            Self::Phrase(phrase) => {
                let range = Self::unique_phrase(text, phrase)?;
                Ok(count(&text[..range.start])..count(&text[..range.end]))
            }
            _ => Err(Issue::Unsupported),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_offsets_only_select_one_whole_phrase() {
        let target = Selection::parse("select northwind").unwrap();
        let text = "🌍 Northwind report";
        assert_eq!(target.resolve(text, 0, false), Ok(2..11));
        assert_eq!(target.resolve(text, 0, true), Ok(3..12));
        assert_eq!(
            target.resolve("Northwind2", 0, false),
            Err(Issue::Unsupported)
        );
        assert_eq!(
            target.resolve("Northwind Northwind", 0, true),
            Err(Issue::Ambiguous)
        );
        assert_eq!(Selection::unique_phrase(text, "north wind"), Ok(5..14));
        assert_eq!(
            Selection::unique_phrase("North Wind. Northwind", "north wind"),
            Err(Issue::Ambiguous)
        );
        assert_eq!(
            Selection::unique_phrase("North winded", "north wind"),
            Err(Issue::Unsupported)
        );
        let overlap = Selection::parse("select a a").unwrap();
        assert_eq!(overlap.resolve("a a a", 0, false), Err(Issue::Ambiguous));
        assert_eq!(Selection::Clear.resolve(text, 12, true), Ok(12..12));
        assert_eq!(Selection::End.resolve("🌍", 0, true), Ok(2..2));
        assert_eq!(Selection::All.resolve("🌍", 0, false), Ok(0..1));
        assert_eq!(Selection::parse("select northwind?"), None);
        let nfc = "Visit Café today";
        assert_eq!(Selection::unique_phrase(nfc, "cafe"), Ok(6..11));
        assert_eq!(Selection::unique_phrase(nfc, "cafe\u{0301}"), Ok(6..11));
        let nfd = "Visit Cafe\u{0301} today";
        assert_eq!(Selection::unique_phrase(nfd, "café"), Ok(6..12));
    }
}
