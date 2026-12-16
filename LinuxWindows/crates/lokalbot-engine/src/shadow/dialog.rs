use super::{Command, Control, valid_draft};
use lokalbot_platform::shadow::Selection;

#[derive(PartialEq, Eq)]
pub(super) enum Intent {
    End,
    Discard,
    Confirm,
    Source,
    Edit,
    Ask,
    Point(String),
    Select(Selection),
    InsertAnswer,
    Next,
    Back,
    Do(Command),
    Unknown,
}

pub(super) fn interpret(text: &str, reviewing: bool, last: Option<Control>) -> Intent {
    if !valid_draft(text) {
        return Intent::Unknown;
    }
    let utterance = text.trim();
    let lower = utterance.to_ascii_lowercase();
    let words = lower.trim_end_matches(['!', '.']).trim();
    match words {
        "stop" | "stop listening" | "stop shadow" | "end session" | "stop local shadow" => {
            return Intent::End;
        }
        "never mind" | "cancel" | "cancel draft" | "discard" | "discard draft"
        | "discard the draft" => {
            return if reviewing {
                Intent::Discard
            } else {
                Intent::End
            };
        }
        "confirm insert" | "confirm insertion" | "insert the draft" | "insert draft"
        | "confirm, insert" | "confirm. insert" => {
            return if reviewing {
                Intent::Confirm
            } else {
                Intent::Unknown
            };
        }
        "open meeting" | "open the meeting" if reviewing => return Intent::Source,
        "next page" | "next" => return Intent::Next,
        "previous page" | "go back" => return Intent::Back,
        _ => {}
    }
    if reviewing {
        if [
            "keep ",
            "revise ",
            "change ",
            "remove ",
            "make ",
            "shorten ",
            "rewrite ",
            "drop ",
            "replace ",
            "add ",
            "use ",
            "delete ",
            "rephrase ",
            "actually ",
            "actually, ",
        ]
        .iter()
        .any(|prefix| words.starts_with(prefix))
        {
            return Intent::Edit;
        }
        return Intent::Unknown;
    }
    if matches!(
        words,
        "insert that" | "insert the answer" | "insert your answer" | "put that here"
    ) {
        return Intent::InsertAnswer;
    }
    if let Some(selection) = Selection::parse(words) {
        return Intent::Select(selection);
    }
    if let Some(command) = Command::parse(utterance) {
        return Intent::Do(command);
    }
    for prefix in ["show me ", "show ", "point to ", "find "] {
        if let Some(label) = words.strip_prefix(prefix)
            && !label.is_empty()
            && label.len() <= 150
        {
            return Intent::Point(label.trim_end_matches('?').to_owned());
        }
    }
    if composing(words) {
        return Intent::Ask;
    }
    for prefix in ["type ", "write "] {
        if let Some(payload) = utterance.get(prefix.len()..)
            && lower.starts_with(prefix)
            && valid_draft(payload)
        {
            return Intent::Do(Command::Insert(payload.trim().to_owned()));
        }
    }
    if let Some(control) = last {
        let desired = match words {
            "click it" | "click that" | "do it" => Some(None),
            "turn it on" | "turn that on" => Some(Some(true)),
            "turn it off" | "turn that off" => Some(Some(false)),
            _ => None,
        };
        if let Some(state) = desired
            && (state.is_none() || !matches!(control, Control::ZoomIn | Control::ZoomOut))
        {
            return Intent::Do(Command::Change(control, state));
        }
    }
    if [
        "what ",
        "what's ",
        "what’s ",
        "whats ",
        "which ",
        "how ",
        "why ",
        "who ",
        "where ",
        "when ",
        "describe ",
        "summarize ",
        "summarise ",
        "read ",
        "explain ",
        "is ",
        "are ",
        "tell me ",
        "can you see ",
        "do you see ",
        "compare ",
        "and now",
        "and what ",
    ]
    .iter()
    .any(|p| words.starts_with(p))
    {
        return Intent::Ask;
    }
    Intent::Unknown
}

pub(super) fn name_correction(original: &str, candidate: &str, names: &str) -> bool {
    if interpret(original, true, None) != Intent::Edit
        || interpret(candidate, true, None) != Intent::Edit
    {
        return false;
    }
    let words = |s: &str| {
        s.split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase)
            .collect::<Vec<_>>()
    };
    let before = words(original);
    let after = words(candidate);
    if before.len() != after.len() || before.first() != after.first() {
        return false;
    }
    let names = words(names);
    let mut edits = before.iter().zip(&after).filter(|(a, b)| a != b);
    matches!(edits.next(), Some((a, b)) if !names.contains(a) && names.contains(b))
        && edits.next().is_none()
}

pub(super) fn replying(words: &str) -> bool {
    [
        "draft a reply",
        "draft a response",
        "write a reply",
        "write a response",
        "compose a reply",
    ]
    .iter()
    .any(|prefix| words.starts_with(prefix))
}

pub(super) fn composing(words: &str) -> bool {
    replying(words)
        || ["draft a summary", "write a summary", "rewrite this"]
            .iter()
            .any(|prefix| words.starts_with(prefix))
}

pub(super) fn pages(text: &str) -> Vec<String> {
    let mut pages = vec![];
    let mut page = String::new();
    let mut column = 0;
    let mut line = 0;
    for ch in text.chars() {
        let width = match ch {
            '\t' => 8,
            _ if ch.is_ascii() => 1,
            _ => 2,
        };
        if ch == '\n' || column + width > 36 {
            line += 1;
            column = 0;
        }
        if line >= 6 {
            pages.push(std::mem::take(&mut page));
            line = 0;
        }
        column += width;
        page.push(ch);
    }
    if !page.is_empty() {
        pages.push(page);
    }
    pages
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_hint_can_only_repair_one_word_of_an_edit() {
        let edit = "Remove the sentence about mirror. Keep the first sentence.";
        let corrected = "Remove the sentence about Mira. Keep the first sentence.";
        let names = "Mira, Friday, Cobalt, Insert";
        assert!(name_correction(edit, corrected, names));
        assert!(!name_correction(edit, corrected, "Friday"));
        for other in [
            "Insert the draft.",
            "Stop.",
            "Open meeting.",
            "Remove the sentence about Mira. Keep the last sentence.",
            "Add the sentence about Mira. Keep the first sentence.",
        ] {
            assert!(!name_correction(edit, other, names));
            assert!(!name_correction(other, corrected, names));
        }
        assert!(!name_correction("Drop Friday", "Drop Mira", names));
        assert!(!name_correction("Drop Mira", "Add Mira", "Add"));
    }

    #[test]
    fn only_explicit_second_utterances_can_approve_a_review() {
        for text in [
            "Confirm insert.",
            "Confirm insertion",
            "Confirm. Insert.",
            "Insert the draft!",
        ] {
            assert!(interpret(text, false, None) == Intent::Unknown);
            assert!(interpret(text, true, None) == Intent::Confirm);
        }
        for text in [
            "Yes",
            "Insert it",
            "Confirm insert?",
            "Don't confirm insert",
            "Confirm insert then stop",
            "Do not confirm. Insert.",
            "Do not insert the draft.",
            "Confirm and search.",
            "Insert the draft?",
            "Confirm. Insert?",
            "Click Bold",
            "Insert hello",
        ] {
            assert!(interpret(text, true, Some(Control::Bold)) == Intent::Unknown);
        }
    }

    #[test]
    fn questions_do_not_turn_into_actions_and_followups_require_context() {
        assert!(interpret("What's on my screen?", false, None) == Intent::Ask);
        assert!(interpret("What changed?", false, None) == Intent::Ask);
        assert!(interpret("Write a reply to this.", false, None) == Intent::Ask);
        assert!(interpret("Draft a summary.", false, None) == Intent::Ask);
        assert!(replying("write a reply to this message"));
        assert!(!replying("draft a summary of the reply"));
        assert!(!replying("rewrite this response"));
        assert!(interpret("Turn it on.", false, None) == Intent::Unknown);
        assert!(
            interpret("Turn it on.", false, Some(Control::Bold))
                == Intent::Do(Command::Change(Control::Bold, Some(true)))
        );
        assert!(interpret("stop listening!", true, None) == Intent::End);
        assert!(interpret("Discard draft", true, None) == Intent::Discard);
        assert!(interpret("Check whether to insert draft", true, None) == Intent::Unknown);
    }

    #[test]
    fn screen_context_can_only_point_or_prepare_a_separate_review() {
        assert!(
            interpret("Select Northwind.", false, None)
                == Intent::Select(Selection::Phrase("northwind".into()))
        );
        assert!(interpret("Select all.", true, None) == Intent::Unknown);
        assert!(interpret("Show me Northwind.", false, None) == Intent::Point("northwind".into()));
        assert!(interpret("Click Northwind.", false, None) == Intent::Unknown);
        assert!(interpret("Insert that.", false, None) == Intent::InsertAnswer);
        assert!(interpret("Insert that.", true, None) == Intent::Unknown);
        assert!(
            interpret("Type Northwind.", false, None)
                == Intent::Do(Command::Insert("Northwind.".into()))
        );
    }

    #[test]
    fn every_page_preserves_the_exact_pending_text() {
        for text in [
            "First\n\nSecond.",
            &"字幕 abc\t ".repeat(130),
            &"x".repeat(4096),
        ] {
            let rendered = pages(text);
            assert_eq!(rendered.concat(), text);
            assert!(
                rendered
                    .iter()
                    .all(|p| p.chars().count() <= 216 && p.lines().count() <= 6)
            );
        }
    }
}
