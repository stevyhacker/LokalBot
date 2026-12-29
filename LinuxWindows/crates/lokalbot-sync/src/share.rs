use std::fmt::Write as _;

use markdown::mdast::Node;

pub const ATTRIBUTION: &str =
    "Notes captured locally with LokalBot (no meeting bot) · https://www.lokalbot.com/";

#[derive(Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ShareFormat {
    Recap,
    Actions,
    Summary,
    Notes,
    Transcript,
    Markdown,
    Html,
}

#[derive(Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ShareStatus {
    Open,
    Deferred,
    Done,
}

#[derive(Clone, uniffi::Record)]
pub struct ShareAction {
    pub text: String,
    pub owner: Option<String>,
    pub due: Option<String>,
    pub status: ShareStatus,
}

#[derive(Clone, uniffi::Record)]
pub struct ShareTurn {
    pub start: f64,
    pub speaker: String,
    pub text: String,
}

#[derive(Default, uniffi::Record)]
pub struct MeetingShare {
    pub title: String,
    pub date: String,
    pub duration: String,
    pub app_name: Option<String>,
    pub summary: Option<String>,
    pub decisions: Vec<String>,
    pub actions: Vec<ShareAction>,
    pub open_questions: Vec<String>,
    pub notes: Option<String>,
    pub transcript: Vec<ShareTurn>,
}

#[derive(Default, uniffi::Record)]
pub struct MeetingShareContent {
    pub text: String,
    pub preview: Option<String>,
    pub filename: Option<String>,
}

#[uniffi::export]
pub fn render_meeting_share(
    mut meeting: MeetingShare,
    format: ShareFormat,
    include_attribution: bool,
) -> MeetingShareContent {
    meeting.decisions.retain(|v| !v.trim().is_empty());
    meeting.open_questions.retain(|v| !v.trim().is_empty());
    meeting.actions.retain(|v| !v.text.trim().is_empty());
    meeting.transcript.retain(|v| !v.text.trim().is_empty());
    let text = match format {
        ShareFormat::Summary => meeting
            .summary
            .as_deref()
            .unwrap_or_default()
            .trim()
            .to_owned(),
        ShareFormat::Notes => meeting
            .notes
            .as_deref()
            .unwrap_or_default()
            .trim()
            .to_owned(),
        ShareFormat::Transcript => meeting.transcript_text(false),
        ShareFormat::Actions => meeting.recap(true, false),
        ShareFormat::Recap => meeting.recap(false, include_attribution),
        ShareFormat::Markdown | ShareFormat::Html => {
            return meeting.document(format, include_attribution);
        }
    };
    MeetingShareContent {
        text,
        ..Default::default()
    }
}

impl MeetingShare {
    fn meta(&self) -> String {
        [
            self.date.as_str(),
            &self.duration,
            self.app_name.as_deref().unwrap_or_default(),
        ]
        .into_iter()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "Merged meetings")
        .collect::<Vec<_>>()
        .join(" · ")
    }

    fn summary_body(&self, brief: bool) -> String {
        let raw = self.summary.as_deref().unwrap_or_default().trim();
        if raw.is_empty() {
            return String::new();
        }
        let Ok(Node::Root(root)) = markdown::to_mdast(raw, &markdown::ParseOptions::gfm()) else {
            return raw.to_owned();
        };
        let mut sections = Vec::new();
        let mut skip_depth = None;
        let mut overview = Vec::new();
        let mut in_overview = false;
        let mut legacy_depth = None;
        let mut legacy = Vec::new();
        let mut headings = Vec::new();
        for node in root.children {
            if let Node::Heading(h) = &node {
                if skip_depth.is_some_and(|depth| h.depth > depth) {
                    continue;
                }
                let name = node.to_string().trim().trim_end_matches(':').to_lowercase();
                let structured = match name.as_str() {
                    "decisions" => Some(!self.decisions.is_empty()),
                    "action items" | "actions" => Some(!self.actions.is_empty()),
                    "open questions" => Some(!self.open_questions.is_empty()),
                    _ => None,
                };
                skip_depth = (structured == Some(true)).then_some(h.depth);
                if legacy_depth.is_none_or(|depth| h.depth <= depth) {
                    legacy_depth = (structured == Some(false)).then_some(h.depth);
                }
                headings.retain(|(depth, _)| *depth < h.depth);
                in_overview = matches!(name.as_str(), "tl;dr" | "recap" | "overview" | "summary");
                if in_overview && (brief || sections.is_empty()) {
                    continue;
                }
            }
            if skip_depth.is_some() {
                continue;
            }
            let Some(pos) = node.position() else { continue };
            let block = &raw[pos.start.offset..pos.end.offset];
            if brief {
                let plain = plain_block(&node);
                if plain.is_empty() || plain.eq_ignore_ascii_case("none") {
                    continue;
                }
                if let Node::Heading(h) = node {
                    headings.push((h.depth, plain));
                    continue;
                }
                if in_overview {
                    overview.push(plain.clone());
                }
                if legacy_depth.is_some() {
                    legacy.extend(headings.iter().map(|(_, title)| title.clone()));
                    legacy.push(plain.clone());
                }
                sections.extend(headings.drain(..).map(|(_, title)| title));
                sections.push(plain);
            } else {
                sections.push(block.to_owned());
            }
        }
        if !overview.is_empty() {
            overview.extend(legacy);
            overview
        } else {
            sections
        }
        .join("\n\n")
    }

    fn recap(&self, actions_only: bool, attribution: bool) -> String {
        let mut sections = vec![];
        if !actions_only {
            let summary = self.summary_body(true);
            if !summary.is_empty() {
                sections.push(summary);
            }
            bullets(&mut sections, "Decisions", &self.decisions);
        }
        let actions = self
            .actions
            .iter()
            .filter(|a| a.status != ShareStatus::Done)
            .map(|a| format!("• [ ] {}", a.label()))
            .collect::<Vec<_>>();
        if !actions.is_empty() {
            sections.push(format!("*Action items*\n{}", actions.join("\n")));
        }
        if !actions_only {
            bullets(&mut sections, "Open questions", &self.open_questions);
        }
        if sections.is_empty() {
            return String::new();
        }
        let mut title = format!("*{}*", self.title.trim());
        let meta = self.meta();
        if !meta.is_empty() {
            let _ = write!(title, " — {meta}");
        }
        sections.insert(0, title);
        if attribution {
            sections.push(format!("_{ATTRIBUTION}_"));
        }
        sections.join("\n\n")
    }

    fn transcript_text(&self, markdown: bool) -> String {
        self.transcript
            .iter()
            .map(|turn| {
                let speaker = turn.speaker.trim();
                let text = turn.text.trim();
                if markdown {
                    format!(
                        "`{}` **{}**  \n{}",
                        turn.stamp(),
                        literal(speaker),
                        literal(text)
                    )
                } else {
                    format!("[{}] {speaker}: {text}", turn.stamp())
                }
            })
            .collect::<Vec<_>>()
            .join(if markdown { "\n\n" } else { "\n" })
    }

    fn document(&self, format: ShareFormat, attribution: bool) -> MeetingShareContent {
        let mut sections = vec![];
        let summary = self.summary_body(false);
        if !summary.is_empty() {
            sections.push(("Summary", summary));
        }
        let list = |items: &[String]| {
            items
                .iter()
                .map(|s| format!("- {}", literal(s)))
                .collect::<Vec<_>>()
                .join("\n")
        };
        if !self.decisions.is_empty() {
            sections.push(("Decisions", list(&self.decisions)));
        }
        if !self.actions.is_empty() {
            let actions = self
                .actions
                .iter()
                .map(|a| {
                    let check = if a.status == ShareStatus::Done {
                        "x"
                    } else {
                        " "
                    };
                    format!("- [{check}] {}", literal(&a.label()))
                })
                .collect::<Vec<_>>()
                .join("\n");
            sections.push(("Action items", actions));
        }
        if !self.open_questions.is_empty() {
            sections.push(("Open questions", list(&self.open_questions)));
        }
        if let Some(notes) = self
            .notes
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            sections.push(("Your notes", notes.to_owned()));
        }
        if sections.is_empty() && self.transcript.is_empty() {
            return MeetingShareContent::default();
        }

        let mut md = format!("# {}\n\n{}\n", literal(&self.title), literal(&self.meta()));
        for (heading, body) in &sections {
            let _ = writeln!(md, "\n## {heading}\n\n{body}");
        }
        if !self.transcript.is_empty() {
            let _ = writeln!(md, "\n## Transcript\n\n{}", self.transcript_text(true));
        }
        if attribution {
            let _ = writeln!(md, "\n---\n\n{ATTRIBUTION}");
        }
        let name = file_stem(&self.title);
        if format == ShareFormat::Markdown {
            return MeetingShareContent {
                text: md,
                preview: None,
                filename: Some(format!("{name}.md")),
            };
        }

        let mut html = String::new();
        let mut options = markdown::Options::gfm();
        options.parse.constructs.label_start_image = false;
        for (heading, body) in &sections {
            let content =
                markdown::to_html_with_options(body, &options).unwrap_or_else(|_| escape(body));
            let _ = writeln!(html, "<section><h2>{heading}</h2>{content}</section>");
        }
        if !self.transcript.is_empty() {
            let count = self.transcript.len();
            let unit = if count == 1 { "segment" } else { "segments" };
            let _ = writeln!(
                html,
                "<details><summary>Full transcript ({count} {unit})</summary>"
            );
            for turn in &self.transcript {
                let _ = writeln!(
                    html,
                    "<div class=\"turn\"><time>{}</time><b>{}</b><span>{}</span></div>",
                    turn.stamp(),
                    escape(&turn.speaker),
                    escape(&turn.text)
                );
            }
            html.push_str("</details>");
        }
        if attribution {
            let _ = writeln!(html, "<footer>{ATTRIBUTION}</footer>");
        }
        let title = escape(&self.title);
        let meta = escape(&self.meta());
        let css = include_str!("share.css");
        let text = format!(
            r#"<!doctype html>
<html lang="en"><head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<title>{title} — Meeting recap</title>
<style>{css}</style></head>
<body><main dir="auto"><header><h1>{title}</h1><p>{meta}</p></header>
{html}</main></body></html>"#
        );
        MeetingShareContent {
            text,
            preview: Some(md),
            filename: Some(format!("{name}.html")),
        }
    }
}

impl ShareTurn {
    fn stamp(&self) -> String {
        let seconds = self.start as u64;
        format!(
            "{:02}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    }
}

impl ShareAction {
    fn label(&self) -> String {
        let mut fields = Vec::new();
        if let Some(owner) = self
            .owner
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            fields.push(owner.to_owned());
        }
        if let Some(due) = self.due.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            if due.to_lowercase().starts_with("due ") || due.to_lowercase().starts_with("by ") {
                fields.push(due.to_owned());
            } else {
                fields.push(format!("due {due}"));
            }
        }
        if self.status == ShareStatus::Deferred {
            fields.push("deferred".to_owned());
        }
        let text = self.text.trim();
        if fields.is_empty() {
            text.to_owned()
        } else {
            format!("{text} ({})", fields.join(", "))
        }
    }
}

fn bullets(sections: &mut Vec<String>, heading: &str, values: &[String]) {
    if !values.is_empty() {
        let lines = values
            .iter()
            .map(|s| format!("• {}", s.trim()))
            .collect::<Vec<_>>()
            .join("\n");
        sections.push(format!("*{heading}*\n{lines}"));
    }
}

fn inline_text(node: &Node) -> String {
    if matches!(node, Node::Break(_)) {
        return "\n".into();
    }
    match node.children() {
        Some(children) => children.iter().map(inline_text).collect(),
        None => node.to_string(),
    }
}

fn plain_block(node: &Node) -> String {
    match node {
        Node::List(list) => list
            .children
            .iter()
            .filter(|item| !matches!(item, Node::ListItem(row) if row.checked == Some(true)))
            .enumerate()
            .map(|(index, item)| {
                let text = plain_block(item);
                match list.start {
                    Some(start) => format!("{}. {text}", start as usize + index),
                    None => format!("• {text}"),
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Node::ListItem(_) | Node::Blockquote(_) | Node::Table(_) | Node::TableRow(_) => {
            let separator = if matches!(node, Node::TableRow(_)) {
                " | "
            } else {
                "\n"
            };
            node.children()
                .into_iter()
                .flatten()
                .map(plain_block)
                .collect::<Vec<_>>()
                .join(separator)
        }
        Node::Heading(_) => format!("*{}*", inline_text(node).trim()),
        _ => {
            let value = inline_text(node);
            let value = value.trim();
            if let Some((text, stamp)) = value.rsplit_once(" — [")
                && let Some(stamp) = stamp.strip_suffix(']')
                && stamp.contains(':')
                && stamp.chars().all(|c| c == ':' || c.is_ascii_digit())
            {
                return text.trim().to_owned();
            }
            value.to_owned()
        }
    }
}

fn escape(value: &str) -> String {
    value
        .trim()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn literal(value: &str) -> String {
    let mut out = String::new();
    for c in value.trim().chars() {
        match c {
            '\r' | '\n' => out.push(' '),
            '\\' | '`' | '*' | '_' | '[' | ']' | '~' | '|' => {
                out.push('\\');
                out.push(c);
            }
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            _ => out.push(c),
        }
    }
    out
}

fn file_stem(title: &str) -> String {
    let mut stem = String::new();
    for c in title.chars().flat_map(char::to_lowercase).take(48) {
        if c.is_alphanumeric() {
            stem.push(c);
        } else if !stem.is_empty() && !stem.ends_with('-') {
            stem.push('-');
        }
    }
    let stem = stem.trim_end_matches('-');
    if stem.is_empty() {
        "meeting".to_owned()
    } else {
        format!("meeting-{stem}")
    }
}
