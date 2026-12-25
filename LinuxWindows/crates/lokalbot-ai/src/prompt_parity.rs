use std::iter::Peekable;
use std::path::Path;
use std::str::CharIndices;

use lokalbot_core::settings::NoteTemplate;

use crate::ask::{QuestionFocus, QuestionLimit};
use crate::language::DailySummaryLanguage;
use crate::notes::evidence::sections;
use crate::{ask_agent, prompts, upcoming};

const SLOT: &str = "\u{0}";
const MAC_ONLY_BRIEF_LINES: &str = "Email excerpts are quoted from the user's mailbox. Say who wrote what:
a request someone else made is not the user's promise, and only lines marked \"you\" are the user's words.
Mention an unanswered question or a date agreed in email when it matters for this meeting.
";

struct Swift(Vec<String>);

impl Swift {
    fn read(relative: &str) -> Option<Self> {
        let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../LokalBot");
        if !app.is_dir() {
            return None;
        }
        let path = app.join(relative);
        let workflow = app.join("../.github/workflows/linux-windows.yml");
        let workflow = std::fs::read_to_string(workflow).expect("the port's CI workflow");
        assert_eq!(
            workflow
                .matches(&format!("- \"LokalBot/{relative}\"\n"))
                .count(),
            2,
            "a change to {relative} must start the port's tests"
        );
        let source = std::fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("{} holds shared prompts: {err}", path.display()));
        Some(Self(literals(&source.replace("\r\n", "\n"))))
    }

    fn assert_holds(&self, port: &str) {
        if self.0.iter().any(|literal| literal == port) {
            return;
        }
        let shared = |literal: &String| {
            literal
                .chars()
                .zip(port.chars())
                .take_while(|(mac, port)| mac == port)
                .count()
        };
        let closest = self.0.iter().max_by_key(|literal| shared(literal));
        let at = closest.map_or(0, shared);
        let after = |text: &str| text.chars().skip(at).take(120).collect::<String>();
        panic!(
            "the Mac prompt and the port's copy differ after {:?}\n  Mac:  {:?}\n  port: {:?}",
            port.chars().take(at).collect::<String>(),
            closest.map(|literal| after(literal)),
            after(port)
        );
    }

    fn starting(&self, prefix: &str) -> &str {
        self.0
            .iter()
            .map(|literal| literal.trim_start())
            .find(|literal| literal.starts_with(prefix))
            .unwrap_or_else(|| panic!("no Mac prompt starts with {prefix:?}"))
    }
}

type Source<'a> = Peekable<CharIndices<'a>>;

fn literals(source: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut chars = source.char_indices().peekable();
    let mut joined = false;
    while let Some((at, c)) = chars.next() {
        match c {
            '"' => {
                let literal = literal(source, at, &mut chars);
                match found.last_mut() {
                    Some(last) if joined => last.push_str(&literal),
                    _ => found.push(literal),
                }
                joined = false;
            }
            '+' if source[..at].trim_end().ends_with('"') => joined = true,
            c if c.is_whitespace() => {}
            _ => joined = false,
        }
    }
    found
        .into_iter()
        .map(|literal| literal.replace("this Mac", "this PC"))
        .collect()
}

fn literal(source: &str, at: usize, chars: &mut Source) -> String {
    let multiline = source[at..].starts_with("\"\"\"");
    let quotes = if multiline { "\"\"\"" } else { "\"" };
    for _ in 1..quotes.len() {
        chars.next();
    }
    let mut indent = 0;
    if multiline {
        let end = at + 3 + closing(&source[at + 3..]);
        indent = source[..end]
            .rsplit('\n')
            .next()
            .map_or(0, |line| line.chars().count());
        chars.next();
        skip_indent(chars, indent);
    }
    let mut text = String::new();
    while let Some((at, c)) = chars.next() {
        if source[at..].starts_with(quotes) {
            for _ in 1..quotes.len() {
                chars.next();
            }
            break;
        }
        match c {
            '\\' => match chars.next().map(|(_, c)| c) {
                Some('(') => {
                    skip_interpolation(source, chars);
                    text.push_str(SLOT);
                }
                Some('\n') => skip_indent(chars, indent),
                Some('n') => text.push('\n'),
                Some('t') => text.push('\t'),
                Some(other) => text.push(other),
                None => break,
            },
            '\n' => {
                text.push('\n');
                skip_indent(chars, indent);
            }
            c => text.push(c),
        }
    }
    if multiline {
        text.pop();
    }
    text
}

fn closing(body: &str) -> usize {
    let mut from = 0;
    while let Some(at) = body[from..].find("\"\"\"") {
        if !body[..from + at].ends_with('\\') {
            return from + at;
        }
        from += at + 3;
    }
    body.len()
}

fn skip_indent(chars: &mut Source, indent: usize) {
    for _ in 0..indent {
        if chars.next_if(|(_, c)| *c == ' ').is_none() {
            break;
        }
    }
}

fn skip_interpolation(source: &str, chars: &mut Source) {
    let mut depth = 1;
    while let Some((at, c)) = chars.next() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            '"' => {
                literal(source, at, chars);
            }
            _ => {}
        }
        if depth == 0 {
            break;
        }
    }
}

fn filled(literal: &str, values: &[&str]) -> String {
    let parts: Vec<&str> = literal.split(SLOT).collect();
    assert_eq!(parts.len(), values.len() + 1, "{literal:?}");
    let mut text = parts[0].to_string();
    for (value, part) in values.iter().zip(&parts[1..]) {
        text.push_str(value);
        text.push_str(part);
    }
    text
}

#[test]
fn swift_literals_are_read_like_the_compiler_reads_them() {
    let source = r##"
        let a = "one \"two\" \(name(" ) ", x)) three\n" + "four"
        let b = [
            "five", "six",
        ]
        let c = """
            Seven \
            eight on this Mac
              - nine
            \(list.joined(separator: ", "))
            """
    "##;
    assert_eq!(
        literals(source),
        [
            "one \"two\" \u{0} three\nfour",
            "five",
            "six",
            "Seven eight on this PC\n  - nine\n\u{0}",
        ]
    );
}

#[test]
fn meeting_notes_prompts_are_the_macos_text() {
    let Some(mac) = Swift::read("Services/Notes/PromptTemplates.swift") else {
        return;
    };
    let body = mac.starting("Extract factual notes AND concrete actions");
    let semantics = mac.starting("Put only choices the participants explicitly settled on");
    for template in NoteTemplate::ALL {
        for (language, rule) in [
            (Some(SLOT), "Write note and action text in \u{0}."),
            (
                None,
                "Write note and action text in the transcript's language.",
            ),
        ] {
            mac.assert_holds(rule);
            let port = prompts::meeting_notes_system(template, language, &sections(template));
            let mut lines = port.splitn(3, '\n');
            mac.assert_holds(lines.next().unwrap());
            mac.assert_holds(lines.next().unwrap());
            let port = lines.next().unwrap();
            let statement = prompts::statement_rule(template);
            mac.assert_holds(statement);
            let list = prompts::section_list(template, &sections(template));
            if template == NoteTemplate::Freeform {
                mac.assert_holds(&list);
            }
            assert_eq!(port, filled(body, &[rule, statement, &list, semantics]));
        }
    }
    let repair = mac.starting("Repair only the requested notes/actions");
    for (language, rule) in [
        (Some(SLOT), "Write text in \u{0}."),
        (None, "Write text in the evidence language."),
    ] {
        mac.assert_holds(rule);
        assert_eq!(
            prompts::meeting_notes_repair_system(language),
            filled(repair, &[rule])
        );
    }
}

#[test]
fn notes_recovery_and_context_prompts_are_the_macos_text() {
    let Some(mac) = Swift::read("Services/Notes/MeetingNotesRecovery.swift") else {
        return;
    };
    mac.assert_holds(prompts::NOTES_SHAPE_RETRY);
    let repair = prompts::notes_repair_prompt(7, 9, SLOT, "");
    let expected = filled(
        mac.starting("This is a targeted repair."),
        &["7", "9", SLOT],
    );
    assert_eq!(repair.trim_end(), expected.trim_end());
    let continuation = prompts::notes_continuation(SLOT, 0);
    let (before, after) = continuation
        .split_once("Return only additional")
        .expect("the continuation");
    mac.assert_holds(before);
    mac.assert_holds(&format!("Return only additional{after}"));
    Swift::read("Models/Meetings/MeetingNotes.swift")
        .unwrap()
        .assert_holds(&prompts::user_notes_context(SLOT));
    Swift::read("Models/Meetings/MeetingGenerationContext.swift")
        .unwrap()
        .assert_holds(prompts::MEETING_CONTEXT_HEADER);
}

#[test]
fn fixed_prompts_are_the_macos_text() {
    for (file, port) in [
        (
            "Services/Notes/PromptTemplates.swift",
            &[
                prompts::DAY_DIGEST_SYSTEM,
                prompts::DAY_DIGEST_FALLBACK_SYSTEM,
                prompts::DAY_DIGEST_FOCUS_SYSTEM,
                prompts::AUTOCOMPLETE_SYSTEM,
                prompts::CONNECTIVITY_TEST_SYSTEM,
                prompts::CONNECTIVITY_TEST_PROMPT,
            ][..],
        ),
        (
            "Services/Timeline/DayDigestEvidence.swift",
            &[
                prompts::DIGEST_FOCUS_RETRY,
                prompts::DIGEST_AGGREGATION_RETRY,
            ],
        ),
        (
            "Services/Notes/FollowUpDraftGenerator.swift",
            &[prompts::FOLLOW_UP_SYSTEM],
        ),
        (
            "Services/Projects/ProjectStatusGenerator.swift",
            &[prompts::PROJECT_STATUS_SYSTEM],
        ),
        (
            "Dictation/DictationComposition.swift",
            &[
                prompts::DICTATION_CLEANUP_SYSTEM,
                prompts::DICTATION_COMPOSE_SYSTEM,
            ],
        ),
        (
            "Models/SelectionActions/SelectionAction.swift",
            &[
                prompts::SELECTION_ACTION_SYSTEM,
                prompts::SELECTION_ACTION_MEMORY_RULES,
                prompts::SELECTION_ACTION_FIX_GRAMMAR,
                prompts::SELECTION_ACTION_IMPROVE,
                prompts::SELECTION_ACTION_SHORTER,
                prompts::SELECTION_ACTION_PROFESSIONAL,
                prompts::SELECTION_ACTION_FRIENDLY,
                prompts::SELECTION_ACTION_TRANSLATE,
                prompts::SELECTION_ACTION_SUMMARIZE,
                prompts::SELECTION_ACTION_EXPLAIN,
                prompts::SELECTION_ACTION_REPLY,
            ],
        ),
        (
            "Services/Dreaming/DreamPrompts.swift",
            &[prompts::DREAM_SYSTEM],
        ),
        (
            "Services/Dreaming/DreamRollupService.swift",
            &[prompts::DREAM_ROLLUP_SYSTEM],
        ),
        (
            "Services/PersonalModel/PersonalLearning.swift",
            &[prompts::PERSONAL_LEARNING_SYSTEM],
        ),
        (
            "Services/Chat/ChatAgent.swift",
            &[prompts::ASK_WORK_MEMORY_HEADER],
        ),
    ] {
        let Some(mac) = Swift::read(file) else {
            return;
        };
        for prompt in port {
            mac.assert_holds(prompt);
        }
    }
}

#[test]
fn filled_prompts_are_the_macos_text() {
    let Some(learning) = Swift::read("Services/PersonalModel/PersonalLearning.swift") else {
        return;
    };
    assert_eq!(
        prompts::personal_learning_rules(3, 2031),
        filled(
            learning.starting("From the user's lines below"),
            &["3", "2031"]
        )
    );

    let templates = Swift::read("Services/Notes/PromptTemplates.swift").unwrap();
    for piece in prompts::with_digest_guidance("", "focus").split("focus") {
        templates.assert_holds(piece);
    }
    let language = Swift::read("Models/Meetings/SummaryLanguage.swift").unwrap();
    for piece in DailySummaryLanguage::resolve("custom:Klingon", "en", &["en"])
        .system("")
        .split("Klingon")
    {
        language.assert_holds(piece);
    }

    let brief = Swift::read("Services/Calendar/UpcomingMeetingPreparation.swift").unwrap();
    assert_eq!(
        upcoming::BRIEF_SYSTEM,
        brief
            .starting("You write a concise pre-meeting brief")
            .replace(MAC_ONLY_BRIEF_LINES, "")
    );

    let library = Swift::read("CLISupport/AskLibraryContext.swift").unwrap();
    library.assert_holds(&prompts::ask_library_system(SLOT, SLOT));
    let cli = Path::new(env!("CARGO_MANIFEST_DIR")).join("../lokalbot-cli/src/ask.rs");
    let cli = std::fs::read_to_string(cli).expect("the CLI's ask prompts");
    for prefix in [
        "You are LokalBot's meeting-library assistant.",
        "You are LokalBot's writing assistant.",
    ] {
        let rules = library.starting(prefix).split(SLOT).next().unwrap();
        assert!(cli.contains(rules), "the CLI's copy differs: {rules}");
    }
}

#[test]
fn ask_prompts_are_the_macos_text() {
    let Some(agent) = Swift::read("Services/Chat/ChatAgent.swift") else {
        return;
    };
    let tools = Swift::read("Services/Chat/MeetingChatTools.swift").unwrap();
    let rules = agent.0.join("\n");
    let offered = ask_agent::every_tool();
    for tool in &offered {
        tools.assert_holds(tool.summary);
        for (_, description, _) in tool.arguments {
            tools.assert_holds(description);
        }
    }
    let prompt = ask_agent::system_prompt(&offered, "overview", SLOT);
    let shared = prompt.lines().filter(|line| {
        let generated = line.starts_with("- ")
            || line.starts_with("    • ")
            || line.starts_with("  {\"tool\"")
            || line.starts_with("• Prefer search_meetings");
        !generated && *line != "overview"
    });
    for line in shared {
        assert!(rules.contains(line), "the Mac's Ask prompt lacks: {line}");
    }
    for (_, usage) in ask_agent::TOOL_USES {
        agent.assert_holds(usage);
    }
    agent.assert_holds(
        ask_agent::system_prompt(&[], "", "")
            .lines()
            .last()
            .unwrap(),
    );

    let focus = QuestionFocus {
        subject: SLOT.into(),
        meeting_ids: Vec::new(),
    };
    agent.assert_holds(&focus.prompt());
    let limit = QuestionLimit {
        words: SLOT.into(),
        removable_dates: false,
    };
    agent.assert_holds(limit.prompt().trim_end_matches('.'));
}
