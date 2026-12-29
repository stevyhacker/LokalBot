pub const MAX_WORD_LENGTH: usize = 16;
pub const MAX_SEPARATOR_LENGTH: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Split {
    pub healed_prompt: String,
    pub required_prefix: String,
}

pub fn split(prompt: &str) -> Option<Split> {
    let last = prompt.chars().next_back()?;
    if last.is_whitespace() && !super::text::is_newline(last) {
        let start = prompt
            .char_indices()
            .rev()
            .take_while(|(_, c)| c.is_whitespace() && !super::text::is_newline(*c))
            .last()
            .map_or(prompt.len(), |(i, _)| i);
        if prompt[start..].chars().count() > MAX_SEPARATOR_LENGTH
            || prompt[..start].trim().is_empty()
        {
            return None;
        }
        return Some(Split {
            healed_prompt: prompt[..start].to_string(),
            required_prefix: prompt[start..].to_string(),
        });
    }
    if is_structured_delimiter(last) {
        return split_trailing_structured_delimiter(prompt);
    }
    if !is_word_character(last) {
        return None;
    }
    let word_start = prompt
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word_character(*c))
        .last()
        .map_or(prompt.len(), |(i, _)| i);
    if prompt[word_start..].chars().count() > MAX_WORD_LENGTH {
        return None;
    }
    if let Some((delim_idx, delimiter)) = prompt[..word_start].char_indices().next_back()
        && is_structured_delimiter(delimiter)
        && prompt[..delim_idx]
            .chars()
            .next_back()
            .is_some_and(|c| !c.is_whitespace())
        && should_heal_across_structured_delimiter(delimiter, &prompt[..delim_idx])
    {
        let healed = &prompt[..delim_idx];
        if !healed.trim().is_empty() {
            return Some(Split {
                healed_prompt: healed.to_string(),
                required_prefix: prompt[delim_idx..].to_string(),
            });
        }
    }
    let cut_start = prompt[..word_start]
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_whitespace() && !super::text::is_newline(*c))
        .last()
        .map_or(word_start, |(i, _)| i);
    if prompt[cut_start..word_start].chars().count() > MAX_SEPARATOR_LENGTH {
        return None;
    }
    let healed = &prompt[..cut_start];
    if healed.trim().is_empty() {
        return None;
    }
    Some(Split {
        healed_prompt: healed.to_string(),
        required_prefix: prompt[cut_start..].to_string(),
    })
}

pub fn ends_with_structured_delimiter(text: &str) -> bool {
    text.chars()
        .next_back()
        .is_some_and(is_structured_delimiter)
        && split_trailing_structured_delimiter(text).is_some()
}

fn split_trailing_structured_delimiter(prompt: &str) -> Option<Split> {
    let (delim_idx, delimiter) = prompt.char_indices().next_back()?;
    let before_delim = &prompt[..delim_idx];
    let prior = before_delim.chars().next_back()?;
    if prior.is_whitespace() {
        return None;
    }
    if delimiter == '.' {
        let token = trailing_non_whitespace_token(before_delim);
        let structured_prior = prior.is_numeric()
            || token
                .chars()
                .any(|c| matches!(c, '.' | '/' | '@' | '_' | '-' | ':'));
        if !structured_prior {
            return None;
        }
    }
    let cut_start = if delimiter == '/' && before_delim.ends_with(":/") {
        delim_idx.saturating_sub(2)
    } else {
        delim_idx
    };
    let healed = &prompt[..cut_start];
    if healed.trim().is_empty() {
        return None;
    }
    Some(Split {
        healed_prompt: healed.to_string(),
        required_prefix: prompt[cut_start..].to_string(),
    })
}

fn should_heal_across_structured_delimiter(delimiter: char, before_delim: &str) -> bool {
    if delimiter != '.' {
        return true;
    }
    trailing_non_whitespace_token(before_delim)
        .chars()
        .next_back()
        .is_some_and(|c| c.is_alphanumeric())
}

fn trailing_non_whitespace_token(text: &str) -> &str {
    let start = text
        .char_indices()
        .rev()
        .take_while(|(_, c)| !c.is_whitespace())
        .last()
        .map_or(text.len(), |(i, _)| i);
    &text[start..]
}

fn is_structured_delimiter(c: char) -> bool {
    matches!(c, '.' | '/' | '@' | '_' | '-' | ':')
}

fn is_word_character(c: char) -> bool {
    super::text::is_word_char(c)
}

pub fn healed_generation(prompt: &str, word_prefix: &str, ends_with_whitespace: bool) -> Split {
    if (!word_prefix.is_empty() || ends_with_whitespace || ends_with_structured_delimiter(prompt))
        && let Some(split) = split(prompt)
    {
        return split;
    }
    Split {
        healed_prompt: prompt.to_string(),
        required_prefix: String::new(),
    }
}

pub fn grammar(required_prefix: &str) -> String {
    let mut literal = String::with_capacity(required_prefix.len() * 6);
    for c in required_prefix.chars() {
        let code = u32::from(c);
        if code <= 0xFFFF {
            literal.push_str(&format!("\\u{code:04X}"));
        } else {
            literal.push_str(&format!("\\U{code:08X}"));
        }
    }
    format!("root ::= \"{literal}\" [^\\x00]*")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PrefixMatch {
    Consumes(usize),
    Overshoots(Vec<u8>),
    Mismatch,
}

pub fn match_piece(piece: &[u8], remaining: &[u8]) -> PrefixMatch {
    if piece.is_empty() || remaining.is_empty() {
        return PrefixMatch::Mismatch;
    }
    if piece.len() <= remaining.len() {
        return if remaining.starts_with(piece) {
            PrefixMatch::Consumes(piece.len())
        } else {
            PrefixMatch::Mismatch
        };
    }
    if piece.starts_with(remaining) {
        PrefixMatch::Overshoots(piece[remaining.len()..].to_vec())
    } else {
        PrefixMatch::Mismatch
    }
}

pub fn extends_word(extra: &[u8]) -> bool {
    match extra.first() {
        None => false,
        Some(&b) if b >= 0x80 => true,
        Some(&b) => b.is_ascii_alphanumeric() || b == b'\'',
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(healed: &str, required: &str) -> Option<Split> {
        Some(Split {
            healed_prompt: healed.into(),
            required_prefix: required.into(),
        })
    }

    #[test]
    fn splits_a_trailing_fragment_with_its_separator() {
        assert_eq!(split("I wanted to follo"), s("I wanted to", " follo"));
        assert_eq!(split("(follo"), s("(", "follo"));
        assert_eq!(
            split("vielen Dank für deine Unterstüt"),
            s("vielen Dank für deine", " Unterstüt")
        );
    }

    #[test]
    fn replays_the_space_after_a_completed_word() {
        assert_eq!(split("I wanted to "), s("I wanted to", " "));
        assert_eq!(split("end."), None);
        for separator in [" ", "\t", "  ", "\u{a0}"] {
            assert_eq!(split(&format!("word{separator}")), s("word", separator));
        }
        assert_eq!(split(&format!("word{}", " ".repeat(9))), None);
        assert_eq!(split("   "), None);
    }

    #[test]
    fn newlines_stay_in_the_context() {
        assert_eq!(split("line one\nfollo"), s("line one\n", "follo"));
        assert_eq!(split("line one\n"), None);
        assert_eq!(split("line one\n  follo"), s("line one\n", "  follo"));
    }

    #[test]
    fn fragment_length_is_bounded_and_needs_context() {
        let at_limit = "a".repeat(MAX_WORD_LENGTH);
        assert_eq!(
            split(&format!("see {at_limit}")),
            s("see", &format!(" {at_limit}"))
        );
        assert_eq!(split(&format!("see {at_limit}a")), None);
        assert_eq!(split("follo"), None);
        assert_eq!(split("  follo"), None);
    }

    #[test]
    fn healing_applies_inside_and_after_words_only() {
        assert_eq!(
            healed_generation("I wanted to follo", "follo", false).required_prefix,
            " follo"
        );
        assert_eq!(
            healed_generation("Let's celebrate ", "", true).required_prefix,
            " "
        );
        let unhealed = healed_generation("Done.", "", false);
        assert_eq!(unhealed.healed_prompt, "Done.");
        assert_eq!(unhealed.required_prefix, "");
    }

    #[test]
    fn grammar_escapes_every_character() {
        assert_eq!(grammar(" fo"), r#"root ::= "\u0020\u0066\u006F" [^\x00]*"#);
        assert_eq!(grammar("\"😀"), r#"root ::= "\u0022\U0001F600" [^\x00]*"#);
    }

    #[test]
    fn pieces_match_the_remaining_prefix_byte_by_byte() {
        let m = |piece: &str, remaining: &str| match_piece(piece.as_bytes(), remaining.as_bytes());
        assert_eq!(m(" fol", " follo"), PrefixMatch::Consumes(4));
        assert_eq!(m(" follo", " follo"), PrefixMatch::Consumes(6));
        assert_eq!(
            m(" follow", " follo"),
            PrefixMatch::Overshoots(b"w".to_vec())
        );
        assert_eq!(m(" xyz", " follo"), PrefixMatch::Mismatch);
        assert_eq!(m(" follxx", " follo"), PrefixMatch::Mismatch);
        assert_eq!(m("", " follo"), PrefixMatch::Mismatch);
        assert_eq!(m(" f", ""), PrefixMatch::Mismatch);
        let u = "ü".as_bytes();
        assert_eq!(match_piece(&u[..1], u), PrefixMatch::Consumes(1));
    }

    #[test]
    fn overshoots_that_extend_the_word() {
        assert!(extends_word(b"w"));
        assert!(extends_word(b"0"));
        assert!(extends_word(b"'t"));
        assert!(extends_word(&[0xC3]));
        for extra in [".", ",", " ", "-", ". And"] {
            assert!(!extends_word(extra.as_bytes()), "{extra:?}");
        }
        assert!(!extends_word(b""));
    }
}
