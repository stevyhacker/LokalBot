use super::surface::SurfaceClass;

const LEADING_ELISIONS: [&str; 14] = [
    "tis", "twas", "em", "cause", "til", "round", "n", "bout", "s", "d", "ll", "ve", "re", "m",
];

pub fn should_use_smart_quotes(
    surface: SurfaceClass,
    before: &str,
    after: &str,
    system_enabled: bool,
) -> bool {
    if matches!(surface, SurfaceClass::CodeEditor | SurfaceClass::Terminal) {
        return false;
    }
    if looks_like_code_or_structured(before) {
        return false;
    }
    let has_curly = before
        .chars()
        .chain(after.chars())
        .any(|c| matches!(c, '\u{201C}' | '\u{201D}' | '\u{2018}' | '\u{2019}'));
    if has_curly {
        return true;
    }
    let has_straight = before
        .chars()
        .chain(after.chars())
        .any(|c| matches!(c, '"' | '\''));
    if has_straight {
        return false;
    }
    system_enabled
}

pub fn apply(completion: &str, before: &str) -> String {
    if !completion.contains(['"', '\'']) {
        return completion.to_string();
    }
    let mut open_double = has_unclosed_opening_double_quote(before);
    let mut in_backticks = before.chars().filter(|&c| c == '`').count() % 2 == 1;
    let mut previous = before.chars().next_back();
    let chars: Vec<char> = completion.chars().collect();
    let mut out = String::with_capacity(completion.len() + 8);
    for (index, &ch) in chars.iter().enumerate() {
        let next = chars.get(index + 1).copied();
        if ch == '`' {
            in_backticks = !in_backticks;
            out.push(ch);
        } else if in_backticks {
            out.push(ch);
        } else if ch == '"' {
            if should_open_quote(previous, next, open_double) {
                out.push('\u{201C}');
                open_double = true;
            } else {
                out.push('\u{201D}');
                open_double = false;
            }
        } else if ch == '\'' {
            if is_opening_single_quote(previous, next, &chars, index) {
                out.push('\u{2018}');
            } else {
                out.push('\u{2019}');
            }
        } else {
            out.push(ch);
        }
        previous = Some(ch);
    }
    out
}

fn has_unclosed_opening_double_quote(text: &str) -> bool {
    let mut open = false;
    for c in text.chars() {
        match c {
            '\u{201C}' => open = true,
            '\u{201D}' => open = false,
            '"' => open = !open,
            _ => {}
        }
    }
    open
}

fn should_open_quote(previous: Option<char>, next: Option<char>, currently_open: bool) -> bool {
    if previous.is_some_and(char::is_alphanumeric) {
        return false;
    }
    if currently_open && next.is_some_and(|c| c.is_whitespace() || c.is_ascii_punctuation()) {
        return false;
    }
    let Some(prev) = previous else {
        return next.map_or(!currently_open, |c| !c.is_whitespace());
    };
    if prev.is_whitespace() || "([{\u{2014}\u{2013}-/".contains(prev) {
        return next.is_none_or(|c| !c.is_whitespace());
    }
    false
}

fn is_opening_single_quote(
    previous: Option<char>,
    next: Option<char>,
    chars: &[char],
    index: usize,
) -> bool {
    if previous.is_some_and(char::is_alphanumeric) {
        return false;
    }
    let Some(next) = next else {
        return false;
    };
    if !next.is_alphabetic() {
        return false;
    }
    if let Some(prev) = previous
        && !prev.is_whitespace()
        && !"([{\"\u{201C}\u{2014}\u{2013}-".contains(prev)
    {
        return false;
    }
    let word: String = chars[index + 1..]
        .iter()
        .take_while(|c| c.is_alphabetic())
        .collect::<String>()
        .to_lowercase();
    !LEADING_ELISIONS.contains(&word.as_str())
}

fn looks_like_code_or_structured(text: &str) -> bool {
    if text.chars().filter(|&c| c == '`').count() % 2 == 1 {
        return true;
    }
    let tail = text.split_whitespace().next_back().unwrap_or("");
    tail.contains("://")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_contractions_and_paired_quotes() {
        assert_eq!(
            apply(" don't say \"hello\"", "I"),
            " don\u{2019}t say \u{201C}hello\u{201D}"
        );
        assert_eq!(apply("world\"", "He said \u{201C}hello "), "world\u{201D}");
        assert_eq!(apply("'yes'", "Say "), "\u{2018}yes\u{2019}");
        assert_eq!(apply("'cause it works", "Yes "), "\u{2019}cause it works");
        assert_eq!(apply(" `\"literal\"`", "Use"), " `\"literal\"`");
    }

    #[test]
    fn skips_code_terminals_and_straight_quote_documents() {
        assert!(!should_use_smart_quotes(
            SurfaceClass::CodeEditor,
            "Hello ",
            "",
            true
        ));
        assert!(!should_use_smart_quotes(
            SurfaceClass::Terminal,
            "Hello ",
            "",
            true
        ));
        assert!(!should_use_smart_quotes(
            SurfaceClass::Email,
            "He said \"hi\" ",
            "",
            true
        ));
        assert!(should_use_smart_quotes(
            SurfaceClass::Email,
            "He said \u{201C}hi\u{201D} ",
            "",
            false
        ));
        assert!(should_use_smart_quotes(
            SurfaceClass::Email,
            "Hello ",
            "",
            true
        ));
        assert!(!should_use_smart_quotes(
            SurfaceClass::Email,
            "Run `echo ",
            "",
            true
        ));
    }
}
