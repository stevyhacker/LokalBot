#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Bold,
    Italic,
    Underline,
    ZoomIn,
    ZoomOut,
}

impl Control {
    pub fn name(self) -> &'static str {
        match self {
            Self::Bold => "Bold",
            Self::Italic => "Italic",
            Self::Underline => "Underline",
            Self::ZoomIn => "Zoom in",
            Self::ZoomOut => "Zoom out",
        }
    }

    pub fn named(label: &str) -> Option<Self> {
        if label.eq_ignore_ascii_case("italics") {
            return Some(Self::Italic);
        }
        [
            Self::Bold,
            Self::Italic,
            Self::Underline,
            Self::ZoomIn,
            Self::ZoomOut,
        ]
        .into_iter()
        .find(|control| control.name().eq_ignore_ascii_case(label))
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum Command {
    Stop,
    Show(Control),
    Change(Control, Option<bool>),
    Insert(String),
    Meeting { title: String, yesterday: bool },
}

fn argument<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let (head, rest) = text.split_at_checked(prefix.len())?;
    (head.eq_ignore_ascii_case(prefix) && !rest.trim().is_empty()).then(|| rest.trim())
}

pub fn valid_draft(text: &str) -> bool {
    !text.trim().is_empty()
        && text.len() <= 4096
        && !text.chars().any(|ch| {
            (ch.is_control() && !matches!(ch, '\n' | '\t'))
                || matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

impl Command {
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if !valid_draft(text) {
            return None;
        }
        if let Some(content) = argument(text, "insert ") {
            return Some(Self::Insert(content.into()));
        }
        if let Some(query) = argument(text, "draft from meeting ") {
            return (query.len() <= 200).then(|| Self::Meeting {
                title: query.into(),
                yesterday: false,
            });
        }
        let lower = text.to_ascii_lowercase();
        let words = lower
            .strip_suffix('.')
            .or_else(|| lower.strip_suffix('!'))
            .unwrap_or(&lower);
        for prefix in ["use yesterday's ", "use yesterday’s "] {
            if let Some(rest) = argument(words, prefix) {
                for suffix in [
                    " decision to draft two lines here",
                    " decision to draft 2 lines here",
                ] {
                    if let Some(name) = rest.strip_suffix(suffix) {
                        let title = name.trim();
                        return (!title.is_empty() && title.len() <= 200).then(|| Self::Meeting {
                            title: title.into(),
                            yesterday: true,
                        });
                    }
                }
            }
        }
        if matches!(words, "stop" | "cancel" | "never mind") {
            return Some(Self::Stop);
        }
        for prefix in ["show ", "show me ", "where is ", "find "] {
            if let Some(label) = argument(words.trim_end_matches('?'), prefix)
                && let Some(control) = Control::named(label)
            {
                return Some(Self::Show(control));
            }
        }
        match words {
            "zoom in" => return Some(Self::Change(Control::ZoomIn, None)),
            "zoom out" => return Some(Self::Change(Control::ZoomOut, None)),
            _ => {}
        }
        for (prefix, desired) in [
            ("click ", None),
            ("toggle ", None),
            ("turn on ", Some(true)),
            ("turn off ", Some(false)),
            ("make this ", Some(true)),
        ] {
            if let Some(label) = argument(words, prefix) {
                let control = Control::named(label)?;
                if matches!(control, Control::ZoomIn | Control::ZoomOut) && prefix != "click " {
                    return None;
                }
                return Some(Self::Change(control, desired));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Deserialize)]
    struct Case {
        text: String,
        op: String,
        value: Option<String>,
    }

    #[test]
    fn commands_match_the_shared_contract() {
        let cases: Vec<Case> = serde_json::from_str(include_str!(
            "../../../../../Benchmarks/ShadowControl/commands.json"
        ))
        .unwrap();
        for case in cases {
            let (op, value) = match Command::parse(&case.text) {
                None => ("reject", None),
                Some(Command::Stop) => ("stop", None),
                Some(Command::Insert(text)) => ("insert", Some(text)),
                Some(Command::Meeting { title, yesterday }) => {
                    (if yesterday { "yesterday" } else { "meeting" }, Some(title))
                }
                Some(Command::Show(control)) => ("show", Some(control.name().to_owned())),
                Some(Command::Change(control, state)) => {
                    let op = match state {
                        Some(true) => "on",
                        Some(false) => "off",
                        None if matches!(control, Control::ZoomIn | Control::ZoomOut) => "zoom",
                        None => "toggle",
                    };
                    (op, Some(control.name().to_owned()))
                }
            };
            assert_eq!(case.op, op, "{:?}", case.text);
            assert_eq!(case.value, value, "{:?}", case.text);
        }
    }

    #[test]
    fn rejects_oversized_inputs_and_invisible_direction_changes() {
        assert!(Command::parse(&format!("Insert {}", "a".repeat(4096))).is_none());
        assert!(Command::parse(&format!("Draft from meeting {}", "á".repeat(101))).is_none());
        assert!(!valid_draft("a\u{2066}b"));
        assert!(!valid_draft("  \n "));
    }
}
