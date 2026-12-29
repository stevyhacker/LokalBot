// Contains code ported from Cotabby (https://github.com/FuJacob/cotabby),
// copyright the Cotabby authors, under the GNU AGPL v3.0
// (LICENSES/AGPL-3.0.txt). Modified for LokalBot since 23 June 2026.
// See THIRD_PARTY_NOTICES.md.

use super::text::{grapheme_count, is_word_char};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmojiMatch {
    pub typed_length: usize,
    pub glyph: &'static str,
    pub shortcode: &'static str,
    pub match_start: Option<usize>,
    pub match_len: usize,
}

pub fn match_trailing(before: &str) -> Option<EmojiMatch> {
    matches_trailing(before, 1).into_iter().next()
}

pub fn matches_trailing(before: &str, limit: usize) -> Vec<EmojiMatch> {
    if limit == 0 {
        return Vec::new();
    }
    let Some(token) = scan_trailing_token(before) else {
        return Vec::new();
    };
    if !token.closed && token.query.chars().count() < 2 {
        return Vec::new();
    }
    ranked_matches(token.query, token.closed, limit)
        .into_iter()
        .map(|(shortcode, glyph, match_start, match_len)| EmojiMatch {
            typed_length: token.typed_length,
            glyph,
            shortcode,
            match_start,
            match_len,
        })
        .collect()
}

pub fn ghost(before: &str, suggestion: &str) -> Option<String> {
    let hit = match_trailing(before)?;
    (hit.glyph == suggestion).then(|| format!("{} :{}:", hit.glyph, hit.shortcode))
}

struct Token<'a> {
    query: &'a str,
    typed_length: usize,
    closed: bool,
}

fn scan_trailing_token(text: &str) -> Option<Token<'_>> {
    let (body, closed) = match text.strip_suffix(':') {
        Some(body) => (body, true),
        None => (text, false),
    };
    let start = body
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_name_char(*c))
        .last()
        .map_or(body.len(), |(i, _)| i);
    let query = &body[start..];
    let opener = body[..start].strip_suffix(':')?;
    if query.is_empty() {
        return None;
    }
    if opener
        .chars()
        .next_back()
        .is_some_and(|c| !c.is_whitespace())
    {
        return None;
    }
    Some(Token {
        query,
        typed_length: grapheme_count(query) + if closed { 2 } else { 1 },
        closed,
    })
}

fn is_name_char(c: char) -> bool {
    is_word_char(c) || matches!(c, '_' | '+' | '-')
}

fn ranked_matches(
    raw: &str,
    exact_only: bool,
    limit: usize,
) -> Vec<(&'static str, &'static str, Option<usize>, usize)> {
    let query = raw.to_lowercase();
    let mut results: Vec<(&'static str, &'static str, Option<usize>, usize)> = Vec::new();
    let push = |results: &mut Vec<(&'static str, &'static str, Option<usize>, usize)>,
                code: &'static str,
                glyph: &'static str,
                start: Option<usize>,
                len: usize| {
        if !results.iter().any(|(existing, _, _, _)| *existing == code) {
            results.push((code, glyph, start, len));
        }
    };
    let resolved = SYNONYMS
        .iter()
        .find(|(word, _)| *word == query)
        .map_or(query.as_str(), |(_, code)| *code);
    if let Some((code, glyph)) = CATALOG.iter().find(|(code, _)| *code == resolved) {
        let range = highlight_range(&query, code).unwrap_or((0, code.chars().count()));
        push(&mut results, code, glyph, Some(range.0), range.1);
    }
    if let Some((code, glyph)) = CATALOG.iter().find(|(code, _)| *code == query) {
        push(&mut results, code, glyph, Some(0), code.chars().count());
    }
    if exact_only {
        results.truncate(limit);
        return results;
    }
    let query_len = query.chars().count();
    for (code, glyph) in CATALOG {
        if code.starts_with(&query) {
            push(&mut results, code, glyph, Some(0), query_len);
            if results.len() >= limit {
                return results;
            }
        }
    }
    for (alias, target) in SYNONYMS {
        if alias.starts_with(&query)
            && let Some((code, glyph)) = CATALOG.iter().find(|(code, _)| *code == target)
        {
            let range = highlight_range(&query, code);
            push(
                &mut results,
                code,
                glyph,
                range.map(|r| r.0),
                range.map_or(0, |r| r.1),
            );
            if results.len() >= limit {
                return results;
            }
        }
    }
    for (code, glyph) in CATALOG {
        if let Some((start, len)) = highlight_range(&query, code)
            && start > 0
        {
            push(&mut results, code, glyph, Some(start), len);
            if results.len() >= limit {
                return results;
            }
        }
    }
    results
}

fn highlight_range(query: &str, code: &str) -> Option<(usize, usize)> {
    if query.is_empty() {
        return None;
    }
    let byte_idx = code.find(query)?;
    let start = code[..byte_idx].chars().count();
    Some((start, query.chars().count()))
}

const SYNONYMS: [(&str, &str); 24] = [
    ("thumbsup", "+1"),
    ("thumbsdown", "-1"),
    ("lol", "joy"),
    ("lmao", "rofl"),
    ("omg", "scream"),
    ("ty", "pray"),
    ("thanks", "pray"),
    ("love", "heart"),
    ("yes", "white_check_mark"),
    ("no", "x"),
    ("celebrate", "tada"),
    ("party", "tada"),
    ("congrats", "tada"),
    ("idea", "bulb"),
    ("done", "white_check_mark"),
    ("command", "cmd"),
    ("option", "opt"),
    ("alt", "opt"),
    ("control", "ctrl"),
    ("escape", "esc"),
    ("return", "ret"),
    ("enter", "ret"),
    ("delete", "del"),
    ("backspace", "del"),
];

#[rustfmt::skip]
const CATALOG: &[(&str, &str)] = &[
    ("joy", "😂"), ("rofl", "🤣"), ("smile", "😄"), ("smiley", "😃"), ("grin", "😁"),
    ("laughing", "😆"), ("sweat_smile", "😅"), ("slightly_smiling_face", "🙂"),
    ("wink", "😉"), ("blush", "😊"), ("heart_eyes", "😍"), ("kissing_heart", "😘"),
    ("yum", "😋"), ("stuck_out_tongue", "😛"), ("stuck_out_tongue_winking_eye", "😜"),
    ("sunglasses", "😎"), ("nerd_face", "🤓"), ("thinking", "🤔"), ("neutral_face", "😐"),
    ("expressionless", "😑"), ("smirk", "😏"), ("unamused", "😒"), ("roll_eyes", "🙄"),
    ("grimacing", "😬"), ("relieved", "😌"), ("pensive", "😔"), ("sleepy", "😪"),
    ("sleeping", "😴"), ("mask", "😷"), ("sob", "😭"), ("cry", "😢"), ("disappointed", "😞"),
    ("worried", "😟"), ("confused", "😕"), ("fearful", "😨"), ("weary", "😩"),
    ("tired_face", "😫"), ("scream", "😱"), ("angry", "😠"), ("rage", "😡"),
    ("triumph", "😤"), ("flushed", "😳"), ("astonished", "😲"), ("open_mouth", "😮"),
    ("exploding_head", "🤯"), ("partying_face", "🥳"), ("pleading_face", "🥺"),
    ("cowboy_hat_face", "🤠"), ("smiling_imp", "😈"), ("skull", "💀"), ("ghost", "👻"),
    ("alien", "👽"), ("robot", "🤖"), ("poop", "💩"), ("clown_face", "🤡"),
    ("heart", "❤️"), ("orange_heart", "🧡"), ("yellow_heart", "💛"), ("green_heart", "💚"),
    ("blue_heart", "💙"), ("purple_heart", "💜"), ("black_heart", "🖤"), ("broken_heart", "💔"),
    ("two_hearts", "💕"), ("sparkling_heart", "💖"), ("heartpulse", "💗"), ("heartbeat", "💓"),
    ("cupid", "💘"), ("gift_heart", "💝"),
    ("+1", "👍"), ("-1", "👎"), ("ok_hand", "👌"), ("punch", "👊"), ("fist", "✊"),
    ("v", "✌️"), ("wave", "👋"), ("raised_hands", "🙌"), ("pray", "🙏"), ("clap", "👏"),
    ("muscle", "💪"), ("point_up", "☝️"), ("point_down", "👇"), ("point_left", "👈"),
    ("point_right", "👉"), ("handshake", "🤝"), ("writing_hand", "✍️"), ("nail_care", "💅"),
    ("fire", "🔥"), ("star", "⭐"), ("star2", "🌟"), ("sparkles", "✨"), ("zap", "⚡"),
    ("boom", "💥"), ("dizzy", "💫"), ("sweat_drops", "💦"), ("droplet", "💧"), ("dash", "💨"),
    ("100", "💯"), ("white_check_mark", "✅"), ("heavy_check_mark", "✔️"), ("x", "❌"),
    ("warning", "⚠️"), ("question", "❓"), ("exclamation", "❗"), ("eyes", "👀"), ("brain", "🧠"),
    ("tada", "🎉"), ("confetti_ball", "🎊"), ("balloon", "🎈"), ("gift", "🎁"),
    ("trophy", "🏆"), ("medal", "🏅"), ("crown", "👑"), ("gem", "💎"), ("rocket", "🚀"),
    ("bulb", "💡"), ("lock", "🔒"), ("key", "🔑"), ("mag", "🔍"),
    ("coffee", "☕"), ("beer", "🍺"), ("beers", "🍻"), ("pizza", "🍕"), ("hamburger", "🍔"),
    ("birthday", "🎂"), ("sunny", "☀️"), ("moon", "🌙"), ("rainbow", "🌈"),
    ("snowflake", "❄️"), ("dog", "🐶"), ("cat", "🐱"),
    ("musical_note", "🎵"), ("notes", "🎶"), ("calendar", "📅"), ("email", "📧"),
    ("phone", "📱"), ("computer", "💻"), ("checkered_flag", "🏁"),
    ("cmd", "⌘"), ("opt", "⌥"), ("shift", "⇧"), ("ctrl", "⌃"),
    ("esc", "⎋"), ("tab", "⇥"), ("ret", "↩"), ("del", "⌫"), ("capslock", "⇪"),
    ("up", "↑"), ("down", "↓"), ("left", "←"), ("right", "→"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_and_closed_queries() {
        let rocket = match_trailing("Ship it :roc").unwrap();
        assert_eq!(
            (rocket.glyph, rocket.shortcode, rocket.typed_length),
            ("🚀", "rocket", 4)
        );
        let closed = match_trailing(":rocket:").unwrap();
        assert_eq!((closed.glyph, closed.typed_length), ("🚀", 8));
        assert_eq!(match_trailing("thanks :tada:").unwrap().glyph, "🎉");
        assert_eq!(match_trailing("good :+1").unwrap().glyph, "👍");
        assert_eq!(match_trailing("haha :lol").unwrap().glyph, "😂");
    }

    #[test]
    fn colons_inside_words_numbers_and_urls_never_trigger() {
        assert_eq!(match_trailing("see http://ex"), None);
        assert_eq!(match_trailing("at 12:30"), None);
        assert_eq!(match_trailing("foo::bar"), None);
        assert_eq!(
            match_trailing("x :r"),
            None,
            "open queries need two characters"
        );
        assert_eq!(match_trailing("x :zzzz"), None);
        assert_eq!(
            match_trailing("x :roc:"),
            None,
            "closed queries match exactly"
        );
    }

    #[test]
    fn the_ghost_names_the_shortcode() {
        assert_eq!(ghost("Ship it :roc", "🚀").as_deref(), Some("🚀 :rocket:"));
        assert_eq!(ghost("Ship it :roc", " now"), None);
    }
}
