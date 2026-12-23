use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization as _;
use unicode_normalization::char::is_combining_mark;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WordLock {
    Off,
    #[default]
    DigitsNamesNegation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Digits,
    Negation,
    Names,
    ScreenTerm,
}

impl Reason {
    pub fn as_str(self) -> &'static str {
        match self {
            Reason::Digits => "digits",
            Reason::Negation => "negation",
            Reason::Names => "names",
            Reason::ScreenTerm => "screenTerm",
        }
    }
}

const NUMBER_WORD_VALUES: [(&str, u32); 28] = [
    ("zero", 0),
    ("one", 1),
    ("two", 2),
    ("three", 3),
    ("four", 4),
    ("five", 5),
    ("six", 6),
    ("seven", 7),
    ("eight", 8),
    ("nine", 9),
    ("ten", 10),
    ("eleven", 11),
    ("twelve", 12),
    ("thirteen", 13),
    ("fourteen", 14),
    ("fifteen", 15),
    ("sixteen", 16),
    ("seventeen", 17),
    ("eighteen", 18),
    ("nineteen", 19),
    ("twenty", 20),
    ("thirty", 30),
    ("forty", 40),
    ("fifty", 50),
    ("sixty", 60),
    ("seventy", 70),
    ("eighty", 80),
    ("ninety", 90),
];

const NEGATION_WORDS: [&str; 11] = [
    "not", "no", "never", "none", "nothing", "nobody", "nowhere", "neither", "nor", "cannot",
    "without",
];

const SELF_CORRECTION_PHRASES: [&str; 8] = [
    "i mean",
    "sorry",
    "actually",
    "wait",
    "rather",
    "scratch that",
    "make that",
    "make it",
];

const FILLER_WORDS: [&str; 13] = [
    "uh", "um", "er", "erm", "ah", "oh", "hmm", "well", "so", "okay", "ok", "yeah", "like",
];

const NUMBER_WORDS: [&str; 34] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
    "twenty",
    "thirty",
    "forty",
    "fifty",
    "sixty",
    "seventy",
    "eighty",
    "ninety",
    "hundred",
    "thousand",
    "million",
    "billion",
    "half",
    "quarter",
];

const MAGNITUDE_WORDS: [&str; 6] = [
    "hundred", "thousand", "million", "billion", "half", "quarter",
];

static NUMBER_TOKENS: LazyLock<Regex> = LazyLock::new(|| {
    let tens = "twenty|thirty|forty|fifty|sixty|seventy|eighty|ninety";
    let units = "one|two|three|four|five|six|seven|eight|nine";
    Regex::new(&format!(
        "(?i)[0-9]+|\\b(?:{tens})[- ](?:{units})\\b|\\p{{L}}+"
    ))
    .expect("number token pattern")
});

static JOINED_DIGITS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("[0-9]+(?:[.,:/][0-9]+)*").expect("joined digit pattern"));

static OPENING_NO: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bno,").expect("opening no pattern"));

struct Token<'a> {
    start: usize,
    end: usize,
    text: &'a str,
}

impl Token<'_> {
    fn is_digits(&self) -> bool {
        self.text.starts_with(|c: char| c.is_ascii_digit())
    }
}

fn tokens(text: &str) -> Vec<Token<'_>> {
    NUMBER_TOKENS
        .find_iter(text)
        .map(|m| Token {
            start: m.start(),
            end: m.end(),
            text: m.as_str(),
        })
        .collect()
}

fn word_value(word: &str) -> Option<u32> {
    NUMBER_WORD_VALUES
        .iter()
        .find(|(name, _)| *name == word)
        .map(|(_, value)| *value)
}

fn number_value(token: &str) -> Option<u32> {
    let lowered = token.to_lowercase();
    let parts: Vec<&str> = lowered
        .split([' ', '-'])
        .filter(|p| !p.is_empty())
        .collect();
    let first = parts.first()?;
    let value = word_value(first)?;
    if parts.len() != 2 {
        return Some(value);
    }
    let unit = word_value(parts[1])?;
    (value >= 20 && value % 10 == 0 && (1..=9).contains(&unit)).then_some(value + unit)
}

struct SpokenNumbers {
    run_ends: Vec<usize>,
    words_before_run: Vec<Vec<u32>>,
}

impl SpokenNumbers {
    fn new(spoken: &str) -> Self {
        let mut run_ends = Vec::new();
        let mut words_before_run: Vec<Vec<u32>> = vec![Vec::new()];
        let mut digits = 0;
        for token in tokens(spoken) {
            if token.is_digits() {
                digits += token.text.len();
                run_ends.push(digits);
                words_before_run.push(Vec::new());
            } else if let Some(value) = number_value(token.text) {
                words_before_run
                    .last_mut()
                    .expect("one run always exists")
                    .push(value);
            }
        }
        Self {
            run_ends,
            words_before_run,
        }
    }
}

fn joined_digits(spoken: &str) -> Vec<bool> {
    let mut flags = Vec::new();
    for found in JOINED_DIGITS.find_iter(spoken) {
        let token = found.as_str();
        let digits = token.chars().filter(|c| c.is_ascii_digit()).count();
        flags.extend(std::iter::repeat_n(digits != token.chars().count(), digits));
    }
    flags
}

struct Cursor<'a> {
    remaining: &'a str,
    consumed: usize,
    run: usize,
    spoken_words: Vec<u32>,
}

impl Cursor<'_> {
    fn consume(&mut self, count: usize, layout: &SpokenNumbers) {
        self.remaining = &self.remaining[count..];
        self.consumed += count;
        while self.run < layout.run_ends.len() && self.consumed >= layout.run_ends[self.run] {
            self.run += 1;
            self.spoken_words = layout.words_before_run[self.run].clone();
        }
    }
}

pub fn restoring_digits(spoken: &str, cleaned: &str) -> Option<String> {
    let all_digits = digit_sequence(spoken);
    if all_digits.is_empty() {
        return None;
    }
    let joined = joined_digits(spoken);
    let layout = SpokenNumbers::new(spoken);
    let mut cursor = Cursor {
        remaining: &all_digits,
        consumed: 0,
        run: 0,
        spoken_words: layout.words_before_run[0].clone(),
    };
    let mut result = String::new();
    let mut last = 0;
    let mut changed = false;
    let mut written: HashMap<u32, usize> = HashMap::new();
    let mut restored: HashMap<u32, usize> = HashMap::new();
    for token in tokens(cleaned) {
        if token.is_digits() {
            if !cursor.remaining.starts_with(token.text) {
                return None;
            }
            cursor.consume(token.text.len(), &layout);
            continue;
        }
        let Some(value) = number_value(token.text) else {
            continue;
        };
        *written.entry(value).or_default() += 1;
        if let Some(said) = cursor.spoken_words.iter().position(|w| *w == value) {
            cursor.spoken_words.remove(said);
            continue;
        }
        let digits = value.to_string();
        if !cursor.remaining.starts_with(&digits) {
            continue;
        }
        let from = cursor.consumed;
        if joined[from..from + digits.len()].iter().any(|j| *j) {
            return None;
        }
        result.push_str(&cleaned[last..token.start]);
        result.push_str(&digits);
        last = token.end;
        cursor.consume(digits.len(), &layout);
        *restored.entry(value).or_default() += 1;
        changed = true;
    }
    if !changed || !cursor.remaining.is_empty() {
        return None;
    }
    let mut said: HashMap<u32, usize> = HashMap::new();
    for value in layout.words_before_run.iter().flatten() {
        *said.entry(*value).or_default() += 1;
    }
    let accounted = restored.iter().all(|(value, count)| {
        written.get(value).copied() == Some(count + said.get(value).copied().unwrap_or(0))
    });
    accounted.then(|| result + &cleaned[last..])
}

fn is_letter(grapheme: &str) -> bool {
    grapheme.chars().next().is_some_and(char::is_alphabetic)
}

fn is_number(grapheme: &str) -> bool {
    grapheme.chars().next().is_some_and(char::is_numeric)
}

fn is_word_part(grapheme: &str) -> bool {
    is_letter(grapheme) || is_number(grapheme) || grapheme == "'" || grapheme == "’"
}

pub fn words(text: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut word = String::new();
    for grapheme in text.graphemes(true) {
        if is_word_part(grapheme) {
            word.push_str(grapheme);
        } else if !word.is_empty() {
            result.push(std::mem::take(&mut word));
        }
    }
    if !word.is_empty() {
        result.push(word);
    }
    result
}

pub fn digit_sequence(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}

fn is_subsequence(short: &str, long: &str) -> bool {
    let mut remaining = short.chars().peekable();
    for character in long.chars() {
        if remaining.peek() == Some(&character) {
            remaining.next();
        }
    }
    remaining.peek().is_none()
}

fn distance(lhs: &str, rhs: &str) -> usize {
    let a: Vec<char> = lhs.chars().collect();
    let b: Vec<char> = rhs.chars().collect();
    if a.is_empty() {
        return b.len();
    }
    if b.is_empty() {
        return a.len();
    }
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut current = vec![i + 1];
        for (j, y) in b.iter().enumerate() {
            current.push(
                (previous[j + 1] + 1)
                    .min(current[j] + 1)
                    .min(previous[j] + usize::from(x != y)),
            );
        }
        previous = current;
    }
    previous[b.len()]
}

pub fn self_corrects(text: &str) -> bool {
    let lowered = text.to_lowercase();
    if OPENING_NO.is_match(&lowered) {
        return true;
    }
    let spaced = format!(" {} ", words(&lowered).join(" "));
    SELF_CORRECTION_PHRASES
        .iter()
        .any(|phrase| spaced.contains(&format!(" {phrase} ")))
}

pub fn negations(text: &str) -> HashSet<String> {
    let mut result = HashSet::new();
    let normalized = text.to_lowercase().replace('’', "'");
    let mut sentences: Vec<Vec<&str>> = vec![Vec::new()];
    for grapheme in normalized.graphemes(true) {
        if matches!(grapheme, "." | "!" | "?" | "\n") {
            sentences.push(Vec::new());
        } else {
            sentences.last_mut().expect("one sentence").push(grapheme);
        }
    }
    for sentence in sentences {
        let mut opening = true;
        for word in words(&sentence.concat()) {
            if opening && FILLER_WORDS.contains(&word.as_str()) {
                continue;
            }
            if word.ends_with("n't") || word == "cannot" {
                result.insert("not".to_string());
            } else if NEGATION_WORDS.contains(&word.as_str()) && !(opening && word == "no") {
                result.insert(word);
            }
            opening = false;
        }
    }
    result
}

pub fn names(text: &str) -> Vec<String> {
    fn finish(word: &mut String, starts_sentence: &mut bool, result: &mut Vec<String>) {
        if word.is_empty() {
            return;
        }
        let mut parts = word.graphemes(true);
        let first = parts.next().unwrap_or_default();
        let capitalized = first.chars().next().is_some_and(char::is_uppercase)
            && parts.any(|g| g.chars().next().is_some_and(char::is_lowercase));
        if !*starts_sentence
            && word != "I"
            && !word.starts_with("I'")
            && !word.starts_with("I’")
            && capitalized
        {
            result.push(word.clone());
        }
        *starts_sentence = false;
        word.clear();
    }
    let mut result = Vec::new();
    let mut starts_sentence = true;
    let mut word = String::new();
    for grapheme in text.graphemes(true) {
        if is_word_part(grapheme) {
            word.push_str(grapheme);
        } else {
            finish(&mut word, &mut starts_sentence, &mut result);
            if matches!(grapheme, "." | "!" | "?" | "\n") {
                starts_sentence = true;
            }
        }
    }
    finish(&mut word, &mut starts_sentence, &mut result);
    result
}

fn folded(value: &str) -> String {
    value
        .nfd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

pub fn missing_names(spoken: &str, cleaned: &str, glossary: Option<&str>) -> Vec<String> {
    missing_names_with_screen_terms(spoken, cleaned, glossary, &[])
}

pub fn missing_names_with_screen_terms(
    spoken: &str,
    cleaned: &str,
    glossary: Option<&str>,
    screen_terms: &[String],
) -> Vec<String> {
    let cleaned_lower: Vec<String> = words(cleaned).iter().map(|w| w.to_lowercase()).collect();
    let written: HashSet<&str> = cleaned_lower.iter().map(String::as_str).collect();
    let combined_glossary = match (glossary, screen_terms.is_empty()) {
        (Some(g), true) => g.to_string(),
        (None, true) => String::new(),
        (Some(g), false) => format!("{g} {}", screen_terms.join(" ")),
        (None, false) => screen_terms.join(" "),
    };
    let respelling_set: HashSet<String> = words(&combined_glossary)
        .iter()
        .map(|w| folded(&w.to_lowercase()))
        .collect();
    let mut available_respellings: Vec<String> = cleaned_lower
        .iter()
        .map(|w| folded(w))
        .filter(|w| respelling_set.contains(w))
        .collect();
    let spoken_words: Vec<String> = words(spoken).iter().map(|w| folded(w)).collect();
    let mut unmatched_names = Vec::new();
    for name in names(spoken) {
        let key = name.to_lowercase();
        if written.contains(key.as_str()) {
            let key_folded = folded(&key);
            if let Some(pos) = available_respellings.iter().position(|r| r == &key_folded) {
                available_respellings.remove(pos);
            }
        } else {
            unmatched_names.push(name);
        }
    }
    if unmatched_names.is_empty() || available_respellings.is_empty() {
        return unmatched_names;
    }
    let candidates = |name: &str| {
        let key = folded(name);
        let mut options = Vec::new();
        for (index, term) in available_respellings.iter().enumerate() {
            if distance(term, &key) <= 2 {
                options.push(index);
                continue;
            }
            if term.chars().count() <= key.chars().count() || !term.contains(&key) {
                continue;
            }
            let matches = |joined: String| term.contains(&joined) || distance(term, &joined) <= 2;
            if spoken_words.iter().enumerate().any(|(i, word)| {
                word == &key
                    && ((i > 0 && matches(format!("{}{key}", spoken_words[i - 1])))
                        || (i + 1 < spoken_words.len()
                            && matches(format!("{key}{}", spoken_words[i + 1]))))
            }) {
                options.push(index);
            }
        }
        options
    };
    let edges: Vec<_> = unmatched_names
        .iter()
        .map(|name| candidates(name))
        .collect();
    let missing = unmatched(&edges, available_respellings.len());
    if missing.is_empty() {
        return Vec::new();
    }
    let parts: Vec<_> = unmatched_names.iter().map(|name| folded(name)).collect();
    let mut groups = Vec::new();
    let mut i = 0;
    while i < parts.len() {
        let mut next = i + 1;
        let mut group = edges[i].clone();
        let mut joined = parts[i].clone();
        for (end, part) in parts.iter().enumerate().skip(i + 1) {
            joined.push_str(part);
            if !available_respellings.iter().any(|s| s.starts_with(&joined)) {
                break;
            }
            let options: Vec<_> = available_respellings
                .iter()
                .enumerate()
                .filter_map(|(slot, term)| (term == &joined).then_some(slot))
                .collect();
            let span = &parts[i..=end];
            if !options.is_empty() && spoken_words.windows(span.len()).any(|words| words == span) {
                group = options;
                next = end + 1;
            }
        }
        groups.push(group);
        i = next;
    }
    if groups.len() < edges.len() && unmatched(&groups, available_respellings.len()).is_empty() {
        return Vec::new();
    }
    missing
        .into_iter()
        .map(|i| unmatched_names[i].clone())
        .collect()
}

fn unmatched(choices: &[Vec<usize>], slots: usize) -> Vec<usize> {
    fn assign(
        name: usize,
        search: usize,
        choices: &[Vec<usize>],
        owners: &mut [Option<usize>],
        visited: &mut [Option<usize>],
    ) -> bool {
        for &index in &choices[name] {
            if visited[index] == Some(search) {
                continue;
            }
            visited[index] = Some(search);
            if let Some(previous) = owners[index]
                && !assign(previous, search, choices, owners, visited)
            {
                continue;
            }
            owners[index] = Some(name);
            return true;
        }
        false
    }
    let mut owners = vec![None; slots];
    let mut visited = vec![None; slots];
    (0..choices.len())
        .filter(|&i| !assign(i, i, choices, &mut owners, &mut visited))
        .collect()
}

fn spoken_letter(word: &str) -> Option<&'static str> {
    match word {
        "ay" => Some("a"),
        "bee" => Some("b"),
        "see" | "sea" => Some("c"),
        "dee" => Some("d"),
        "ee" => Some("e"),
        "ef" => Some("f"),
        "gee" => Some("g"),
        "aitch" => Some("h"),
        "eye" => Some("i"),
        "jay" => Some("j"),
        "kay" => Some("k"),
        "el" => Some("l"),
        "em" => Some("m"),
        "en" => Some("n"),
        "oh" => Some("o"),
        "pee" => Some("p"),
        "cue" | "queue" => Some("q"),
        "ar" | "are" => Some("r"),
        "ess" => Some("s"),
        "tee" | "tea" => Some("t"),
        "you" => Some("u"),
        "vee" => Some("v"),
        "double" => Some("w"),
        "ex" => Some("x"),
        "why" => Some("y"),
        "zee" | "zed" => Some("z"),
        _ => None,
    }
}

fn screen_term_matches_spoken(candidate: &str, spoken: &str) -> bool {
    if candidate.is_empty() || spoken.is_empty() {
        return false;
    }
    let candidate_len = candidate.chars().count();
    let spoken_len = spoken.chars().count();
    let limit = if candidate_len.min(spoken_len) <= 3 {
        1
    } else {
        2
    };
    if distance(candidate, spoken) <= limit {
        return true;
    }
    candidate_len >= 4
        && spoken_len >= 4
        && candidate_len.min(spoken_len) * 2 >= candidate_len.max(spoken_len)
        && (candidate.contains(spoken) || spoken.contains(candidate))
}

fn dropped_spoken_words(spoken_folded: &[String], cleaned_folded: &[String]) -> Vec<String> {
    let mut remaining: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for word in cleaned_folded {
        *remaining.entry(word.as_str()).or_insert(0) += 1;
    }
    let rows = spoken_folded.len();
    let cols = cleaned_folded.len();
    let mut retained = vec![false; rows];
    if rows > 0 && cols > 0 && rows.saturating_mul(cols) <= 40_000 {
        let mut table = vec![vec![0usize; cols + 1]; rows + 1];
        for r in (0..rows).rev() {
            for c in (0..cols).rev() {
                table[r][c] = if spoken_folded[r] == cleaned_folded[c] {
                    table[r + 1][c + 1] + 1
                } else {
                    table[r + 1][c].max(table[r][c + 1])
                };
            }
        }
        let (mut r, mut c) = (0, 0);
        while r < rows && c < cols {
            if spoken_folded[r] == cleaned_folded[c] {
                retained[r] = true;
                if let Some(count) = remaining.get_mut(spoken_folded[r].as_str()) {
                    *count = count.saturating_sub(1);
                }
                r += 1;
                c += 1;
            } else if table[r + 1][c] >= table[r][c + 1] {
                r += 1;
            } else {
                c += 1;
            }
        }
    }
    for (index, word) in spoken_folded.iter().enumerate() {
        if retained[index] {
            continue;
        }
        if let Some(count) = remaining.get_mut(word.as_str())
            && *count > 0
        {
            *count -= 1;
            retained[index] = true;
        }
    }
    spoken_folded
        .iter()
        .enumerate()
        .filter(|&(index, word)| !retained[index] && !FILLER_WORDS.contains(&word.as_str()))
        .map(|(_, word)| word.clone())
        .collect()
}

fn consume_compound_split(
    added_ordered: &[String],
    index: usize,
    dropped_spoken: &[String],
    used: &mut [bool],
) -> Option<usize> {
    let max_end = added_ordered.len().min(index + 4);
    if max_end < index + 2 {
        return None;
    }
    let first = &added_ordered[index];
    for end in (index + 2..=max_end).rev() {
        let joined = added_ordered[index..end].concat();
        let joined_len = joined.chars().count();
        for (dropped_index, spoken) in dropped_spoken.iter().enumerate() {
            if used[dropped_index] {
                continue;
            }
            let spoken_len = spoken.chars().count();
            let limit = if joined_len.min(spoken_len) <= 3 {
                1
            } else {
                2
            };
            let joined_distance = distance(&joined, spoken);
            if joined_distance <= limit && joined_distance < distance(first, spoken) {
                used[dropped_index] = true;
                return Some(end);
            }
        }
    }
    None
}

fn consume_dropped_spoken_span(added: &str, dropped_spoken: &[String], used: &mut [bool]) -> bool {
    for start in 0..dropped_spoken.len() {
        if used[start] {
            continue;
        }
        let mut literal = String::new();
        let mut phonetic = String::new();
        let upper = dropped_spoken.len().min(start + 4);
        for (offset, piece) in dropped_spoken[start..upper].iter().enumerate() {
            let slot = start + offset;
            if used[slot] {
                break;
            }
            literal.push_str(piece);
            phonetic.push_str(spoken_letter(piece).unwrap_or(piece));
            if screen_term_matches_spoken(added, &literal)
                || (phonetic != literal && screen_term_matches_spoken(added, &phonetic))
            {
                for flag in &mut used[start..=slot] {
                    *flag = true;
                }
                return true;
            }
        }
    }
    false
}

pub fn injected_screen_terms(
    spoken: &str,
    cleaned: &str,
    glossary: Option<&str>,
    screen_terms: &[String],
) -> Vec<String> {
    if screen_terms.is_empty() {
        return Vec::new();
    }
    let spoken_folded: Vec<String> = words(spoken)
        .iter()
        .map(|w| folded(&w.to_lowercase()))
        .collect();
    let cleaned_folded: Vec<String> = words(cleaned)
        .iter()
        .map(|w| folded(&w.to_lowercase()))
        .collect();
    let spoken_set: HashSet<&str> = spoken_folded.iter().map(String::as_str).collect();
    let glossary_set: HashSet<String> = words(glossary.unwrap_or_default())
        .iter()
        .map(|w| folded(&w.to_lowercase()))
        .collect();
    let screen_word_set: HashSet<String> = screen_terms
        .iter()
        .flat_map(|term| words(term))
        .map(|w| folded(&w.to_lowercase()))
        .collect();

    let mut added_ordered: Vec<String> = Vec::new();
    for key in &cleaned_folded {
        if screen_word_set.contains(key)
            && !spoken_set.contains(key.as_str())
            && !glossary_set.contains(key)
        {
            added_ordered.push(key.clone());
        }
    }
    if added_ordered.is_empty() {
        return Vec::new();
    }

    let dropped_spoken = dropped_spoken_words(&spoken_folded, &cleaned_folded);
    if added_ordered.len() > 1 && added_ordered.len() <= dropped_spoken.len() {
        let options: Vec<_> = added_ordered
            .iter()
            .map(|term| {
                dropped_spoken
                    .iter()
                    .enumerate()
                    .filter_map(|(i, word)| screen_term_matches_spoken(term, word).then_some(i))
                    .collect()
            })
            .collect();
        if unmatched(&options, dropped_spoken.len()).is_empty() {
            return Vec::new();
        }
    }
    let mut used = vec![false; dropped_spoken.len()];
    let mut injected = Vec::new();
    let mut index = 0;
    while index < added_ordered.len() {
        if let Some(next_index) =
            consume_compound_split(&added_ordered, index, &dropped_spoken, &mut used)
        {
            index = next_index;
            continue;
        }
        let added = &added_ordered[index];
        if !consume_dropped_spoken_span(added, &dropped_spoken, &mut used) {
            injected.push(added.clone());
        }
        index += 1;
    }
    injected
}

pub fn says_number_words(text: &str) -> bool {
    words(&text.to_lowercase())
        .iter()
        .any(|w| NUMBER_WORDS.contains(&w.as_str()))
}

pub fn number_words_account_for(written: &str, spoken: &str) -> bool {
    if !says_number_words(spoken) {
        return false;
    }
    if words(&spoken.to_lowercase())
        .iter()
        .any(|w| MAGNITUDE_WORDS.contains(&w.as_str()))
    {
        return true;
    }
    let mut kept_as_words: Vec<u32> = tokens(written)
        .iter()
        .filter_map(|t| number_value(t.text))
        .collect();
    let mut sayable = String::new();
    for token in tokens(spoken) {
        if token.is_digits() {
            sayable.push_str(token.text);
            continue;
        }
        let Some(value) = number_value(token.text) else {
            continue;
        };
        if let Some(kept) = kept_as_words.iter().position(|w| *w == value) {
            kept_as_words.remove(kept);
        } else {
            sayable.push_str(&value.to_string());
        }
    }
    is_subsequence(&digit_sequence(written), &sayable)
}

pub fn broken(spoken: &str, cleaned: &str, glossary: Option<&str>) -> Vec<Reason> {
    broken_with_screen_terms(spoken, cleaned, glossary, &[])
}

pub fn broken_with_screen_terms(
    spoken: &str,
    cleaned: &str,
    glossary: Option<&str>,
    screen_terms: &[String],
) -> Vec<Reason> {
    let corrects = self_corrects(spoken);
    let mut reasons = Vec::new();
    let heard = digit_sequence(spoken);
    let written = digit_sequence(cleaned);
    if heard != written {
        let added = is_subsequence(&heard, &written) && number_words_account_for(cleaned, spoken);
        let dropped = is_subsequence(&written, &heard) && corrects;
        if !added && !dropped {
            reasons.push(Reason::Digits);
        }
    }
    if !corrects && !negations(spoken).is_empty() && negations(cleaned).is_empty() {
        reasons.push(Reason::Negation);
    }
    if !corrects
        && !missing_names_with_screen_terms(spoken, cleaned, glossary, screen_terms).is_empty()
    {
        reasons.push(Reason::Names);
    }
    if !screen_terms.is_empty()
        && !injected_screen_terms(spoken, cleaned, glossary, screen_terms).is_empty()
    {
        reasons.push(Reason::ScreenTerm);
    }
    reasons
}

impl WordLock {
    pub fn kept(
        self,
        spoken: &str,
        cleaned: &str,
        glossary: Option<&str>,
    ) -> (String, Vec<Reason>) {
        self.kept_with_screen_terms(spoken, cleaned, glossary, &[])
    }

    pub fn kept_with_screen_terms(
        self,
        spoken: &str,
        cleaned: &str,
        glossary: Option<&str>,
        screen_terms: &[String],
    ) -> (String, Vec<Reason>) {
        if self != WordLock::DigitsNamesNegation {
            return (cleaned.to_string(), Vec::new());
        }
        let broken_now = broken_with_screen_terms(spoken, cleaned, glossary, screen_terms);
        if (broken_now.is_empty() || broken_now == [Reason::Digits])
            && digit_sequence(spoken) != digit_sequence(cleaned)
            && let Some(restored) = restoring_digits(spoken, cleaned)
            && broken_with_screen_terms(spoken, &restored, glossary, screen_terms).is_empty()
        {
            return (restored, Vec::new());
        }
        if broken_now.is_empty() {
            (cleaned.to_string(), Vec::new())
        } else {
            (spoken.to_string(), broken_now)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Reason::{Digits, Names, Negation};

    fn check(spoken: &str, cleaned: &str) -> Vec<Reason> {
        broken(spoken, cleaned, None)
    }

    const PRODUCTION: WordLock = WordLock::DigitsNamesNegation;

    #[test]
    fn dictation_word_lock_fluent_cleanup_passes() {
        assert_eq!(
            check(
                "um so the meeting is at 3 tomorrow",
                "The meeting is at 3 tomorrow."
            ),
            []
        );
        assert_eq!(
            check(
                "lets ship the 6 fixes tomorrow",
                "Let's ship the 6 fixes tomorrow."
            ),
            []
        );
        assert_eq!(
            check(
                "we are not ready we are not ready yet",
                "We are not ready yet."
            ),
            []
        );
        assert_eq!(
            check("call 14:30 with Orion", "Call at 14:30 with Orion."),
            []
        );
    }

    #[test]
    fn dictation_word_lock_digits_must_stay_as_spoken() {
        assert_eq!(
            check(
                "Can you send me the 4 slides before noon?",
                "Can you send me the four slides before noon?"
            ),
            [Digits],
            "spelled out"
        );
        assert_eq!(
            check(
                "Javi mi sutra da li dolaziš na 3 sastanka.",
                "Javi mi sutra da li dolaziš na tri sastanka."
            ),
            [Digits],
            "in any language"
        );
        assert_eq!(
            check("we meet at 3", "We meet at 3 or 4."),
            [Digits],
            "a digit is never invented"
        );
        assert_eq!(check("the budget is 120", "The budget is 1,200."), [Digits]);
    }

    #[test]
    fn dictation_word_lock_negation_must_not_disappear() {
        assert_eq!(
            check("i'm not ready to sign yet", "I'm ready to sign."),
            [Negation]
        );
        assert_eq!(check("don't send the draft", "Send the draft."), [Negation]);
        assert_eq!(
            check("we never ship on fridays", "We ship on Fridays."),
            [Negation]
        );
        assert_eq!(
            check("i can't make the call", "I cannot make the call."),
            [],
            "same negation, other spelling"
        );
        assert_eq!(check("don't merge it", "Do not merge it."), []);
        assert_eq!(
            check(
                "uh no I don't think that works",
                "I don't think that works."
            ),
            [],
            "an opening \"no\" is an answer, not a negation"
        );
        assert_eq!(
            check("there is no budget left", "There is budget left."),
            [Negation]
        );
    }

    #[test]
    fn dictation_word_lock_names_must_survive_unless_respelled_from_the_glossary() {
        assert_eq!(
            check("send it to Mila Novak today", "Send it to Mila today."),
            [Names]
        );
        assert_eq!(
            broken(
                "send it to Mila Novack today",
                "Send it to Mila Novak today.",
                Some("Mila Novak, Orion")
            ),
            [],
            "a respelling to a glossary term is a fix"
        );
        assert_eq!(
            check(
                "send it to Mila Novack today",
                "Send it to Mila Novak today."
            ),
            [Names]
        );
        assert_eq!(
            check("I think I'll call later", "I'll call later."),
            [],
            "\"I\" is not a name"
        );
        assert_eq!(
            check("Marko said yes", "He said yes."),
            [],
            "a sentence's first word isn't treated as a name"
        );
    }

    #[test]
    fn name_corrections_can_reassign_an_earlier_match_without_sharing_it() {
        let term = "CotypingWindowText";
        let joined = "Check CotypingWindowText today.";
        let parts = "check Co Typing Window Text today";
        assert_eq!(broken(parts, joined, Some(term)), []);
        let split = "check Co Typing in Window Text today";
        assert_eq!(broken(split, joined, Some(term)), [Names]);
        let spoken = "tell Nadia and Nadjia about it";
        let terms = ["Nadja".to_string(), "Nida".to_string()];
        let first = "Tell Nadja and Nida about it.";
        let second = "Tell Nida and Nadja about it.";
        for cleaned in [first, second] {
            assert_eq!(broken(spoken, cleaned, Some("Nadja Nida")), []);
            assert_eq!(broken_with_screen_terms(spoken, cleaned, None, &terms), []);
        }
        assert_eq!(
            broken(spoken, "Tell Nadja about it.", Some("Nadja Nida")),
            [Names]
        );
        assert_eq!(
            broken(
                "check Co Typing today",
                "Check Cotyping today.",
                Some("Cotyping")
            ),
            []
        );
        assert_eq!(
            broken(
                "check Co Typing and Cotypin today",
                "Check Cotyping today.",
                Some("Cotyping")
            ),
            [Names]
        );
    }

    #[test]
    fn dictation_word_lock_real_speech_recognition_does_not_trip_the_lock() {
        assert_eq!(
            check(
                "we checked the items Related to the order Was it shipped",
                "We checked the items related to the order. Was it shipped?"
            ),
            [],
            "a capital that only marks a missed sentence start may be lowered"
        );
        assert_eq!(
            check(
                "the bill came to 1500 dollars",
                "The bill came to 1,500 dollars."
            ),
            [],
            "grouping only"
        );
        assert_eq!(
            check(
                "the bill came to 1500 dollars",
                "The bill came to 1 500 dollars."
            ),
            []
        );
        assert_eq!(
            check("it was twelve hundred dollars", "It was 1200 dollars."),
            [],
            "spoken numbers may become digits"
        );
        assert_eq!(
            check("meet me at 930 tomorrow", "Meet me at 9:30 tomorrow."),
            [],
            "same digits, a time's colon added"
        );
        assert_eq!(check("the code is 213 292", "The code is 213-292."), []);
        assert_eq!(
            check("there was not anything left", "There was nothing left."),
            [],
            "negation by meaning"
        );
        assert_eq!(check("we are not done", "We are done."), [Negation]);
        assert_eq!(
            check("ask Zorana to call", "Ask Zarana to call."),
            [Names],
            "a respelled name still counts"
        );
    }

    #[test]
    fn dictation_word_lock_a_self_correction_may_drop_what_it_corrects() {
        assert_eq!(check("let's meet at 3, no, 4", "Let's meet at 4."), []);
        assert_eq!(check("send it to Ana I mean Mila", "Send it to Mila."), []);
        assert_eq!(
            check("let's meet at 3, no, 4", "Let's meet at 4 or 5."),
            [Digits],
            "inventing a digit still breaks it"
        );
    }

    #[test]
    fn dictation_word_lock_a_time_or_decimal_spelled_out_keeps_the_transcript() {
        let lock = PRODUCTION;
        let time = lock.kept(
            "um the call is at 3:30 tomorrow",
            "The call is at three thirty tomorrow.",
            None,
        );
        assert_eq!(time.0, "um the call is at 3:30 tomorrow");
        assert_eq!(time.1, [Digits]);
        let decimal = lock.kept(
            "it grew 2.5 percent",
            "It grew two point five percent.",
            None,
        );
        assert_eq!(decimal.0, "it grew 2.5 percent");
        let mixed = lock.kept("at 3:30 for 2 weeks", "At 3:30 for two weeks.", None);
        assert_eq!(mixed.0, "At 3:30 for 2 weeks.");
    }

    #[test]
    fn dictation_word_lock_spelled_out_numbers_are_turned_back_into_the_spoken_digits() {
        let lock = PRODUCTION;
        let text = |spoken: &str, cleaned: &str| lock.kept(spoken, cleaned, None).0;
        assert_eq!(
            text(
                "uh the last 3 releases slipped",
                "The last three releases slipped."
            ),
            "The last 3 releases slipped.",
            "cleanup is kept and the digit comes back"
        );
        assert_eq!(
            text(
                "we need 2 or 3 people for about 25 minutes",
                "We need two or three people for about twenty-five minutes."
            ),
            "We need 2 or 3 people for about 25 minutes."
        );
        assert_eq!(
            text("one of us will call at 3", "One of us will call at three."),
            "One of us will call at 3.",
            "a pronoun \"one\" is left alone"
        );
        let serbian = lock.kept(
            "Javi mi sutra da li dolaziš na 3 sastanka.",
            "Javi mi sutra da li dolaziš na tri sastanka.",
            None,
        );
        assert_eq!(serbian.0, "Javi mi sutra da li dolaziš na 3 sastanka.");
        assert_eq!(
            serbian.1,
            [Digits],
            "only English number words are turned back"
        );
        assert_eq!(
            lock.kept("we meet at 3", "We meet at three or 4.", None).1,
            [Digits],
            "an invented digit still keeps the transcript"
        );
        assert_eq!(restoring_digits("no digits here", "No digits here."), None);
        assert_eq!(
            text(
                "honestly the last 3 releases slipped and I would rather wait",
                "Honestly, the last three releases slipped, and I would rather wait."
            ),
            "Honestly, the last 3 releases slipped, and I would rather wait.",
            "an everyday \"rather\" or \"wait\" doesn't let a spelled-out digit through"
        );
        assert_eq!(
            text("let's meet at 3, no, 4", "Let's meet at 4."),
            "Let's meet at 4.",
            "a real self-correction is left as cleaned"
        );
    }

    #[test]
    fn dictation_word_lock_a_spoken_number_word_is_not_mistaken_for_the_digit_to_restore() {
        let lock = PRODUCTION;
        assert_eq!(
            lock.kept(
                "one of us needs 1 ticket",
                "One of us needs one ticket.",
                None
            )
            .0,
            "One of us needs 1 ticket.",
            "the spoken \"one\" stays a word; the spoken digit comes back"
        );
        assert_eq!(
            lock.kept(
                "book 2 rooms for two nights",
                "Book two rooms for two nights.",
                None
            )
            .0,
            "Book 2 rooms for two nights."
        );
        let dropped = lock.kept(
            "one one of us needs 1 ticket",
            "Of us needs one ticket.",
            None,
        );
        assert_eq!(
            dropped.0, "one one of us needs 1 ticket",
            "when the words don't line up the transcript is kept"
        );
        assert_eq!(dropped.1, [Digits]);
        let ambiguous = lock.kept(
            "one of us needs 1 ticket and one pass",
            "Someone needs one ticket and one pass.",
            None,
        );
        assert_eq!(
            ambiguous.0, "one of us needs 1 ticket and one pass",
            "a spoken number word that cleanup dropped leaves no way to tell which word was the digit"
        );
        assert_eq!(ambiguous.1, [Digits]);
    }

    #[test]
    fn dictation_word_lock_added_digits_must_come_from_the_spoken_number_words() {
        let lock = PRODUCTION;
        let invented = lock.kept(
            "we need 3 slides and one summary",
            "We need 34 slides and one summary.",
            None,
        );
        assert_eq!(
            invented.1,
            [Digits],
            "a number word elsewhere doesn't excuse an invented digit"
        );
        assert_eq!(invented.0, "we need 3 slides and one summary");
        let still_said = lock.kept(
            "we need 3 slides and four summaries",
            "We need 34 slides and four summaries.",
            None,
        );
        assert_eq!(
            still_said.1,
            [Digits],
            "a number word that is still there as a word explains no digit"
        );
        assert_eq!(
            lock.kept(
                "twelve of them arrive at 3",
                "12 of them arrive at 3.",
                None
            )
            .1,
            []
        );
        assert_eq!(
            lock.kept(
                "it was twenty twenty six by then",
                "It was 2026 by then.",
                None
            )
            .1,
            []
        );
        assert_eq!(
            lock.kept("about twelve hundred dollars", "About 1200 dollars.", None)
                .1,
            [],
            "hundreds and thousands are not converted, so they stay allowed"
        );
    }

    #[test]
    fn dictation_word_lock_keeps_the_transcript_only_when_on() {
        let spoken = "Can you send me the 4 slides?";
        let cleaned = "Can you send me the 4 or 5 slides?";
        assert_eq!(WordLock::default(), WordLock::DigitsNamesNegation);
        assert_eq!(PRODUCTION.kept(spoken, cleaned, None).0, spoken);
        assert_eq!(PRODUCTION.kept(spoken, cleaned, None).1, [Digits]);
        assert_eq!(WordLock::Off.kept(spoken, cleaned, None).0, cleaned);
        assert_eq!(
            PRODUCTION
                .kept(spoken, "Can you send me the 4 slides?", None)
                .0,
            "Can you send me the 4 slides?"
        );
    }

    #[test]
    fn dictation_word_lock_screen_terms_allow_respellings_and_block_injections() {
        let lock = PRODUCTION;
        let terms = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            lock.kept_with_screen_terms(
                "send it to Bogosavlevic today",
                "Send it to Bogosavljević today.",
                None,
                &terms(&["Bogosavljević"]),
            )
            .0,
            "Send it to Bogosavljević today."
        );
        assert_eq!(
            lock.kept_with_screen_terms(
                "check Co Typing in lokalbot",
                "Check Cotyping in LokalBot.",
                None,
                &terms(&["Cotyping", "LokalBot"]),
            )
            .0,
            "Check Cotyping in LokalBot."
        );
        assert_eq!(
            lock.kept_with_screen_terms(
                "try queue wen next",
                "Try Qwen next.",
                None,
                &terms(&["Qwen"]),
            )
            .0,
            "Try Qwen next."
        );
        assert_eq!(
            lock.kept_with_screen_terms(
                "the Linux app renders with gee pee you eye",
                "The Linux app renders with GPUI.",
                None,
                &terms(&["GPUI"]),
            )
            .0,
            "The Linux app renders with GPUI."
        );
        assert_eq!(
            lock.kept_with_screen_terms(
                "we should reuse co typing window text for dictation",
                "We should reuse CotypingWindowText for dictation.",
                None,
                &terms(&["CotypingWindowText"]),
            )
            .0,
            "We should reuse CotypingWindowText for dictation."
        );
        assert_eq!(
            lock.kept_with_screen_terms(
                "local bot keeps everything on device",
                "LokalBot keeps everything on device.",
                None,
                &terms(&["LokalBot"]),
            )
            .0,
            "LokalBot keeps everything on device."
        );
        let swapped_with_drop = lock.kept_with_screen_terms(
            "I will bring all the chairs.",
            "Ana, I will bring the chairs.",
            None,
            &terms(&["Ana"]),
        );
        assert_eq!(swapped_with_drop.1, [Reason::ScreenTerm]);
        assert_eq!(swapped_with_drop.0, "I will bring all the chairs.");

        let injected = lock.kept_with_screen_terms(
            "I will bring 7 chairs.",
            "Ana, I will bring 7 chairs.",
            None,
            &terms(&["Ana"]),
        );
        assert_eq!(injected.1, [Reason::ScreenTerm]);
        assert_eq!(injected.0, "I will bring 7 chairs.");

        let expanded = lock.kept_with_screen_terms(
            "send it to Bogosavlevic",
            "Send it to Stevan Bogosavljević.",
            None,
            &terms(&["Stevan", "Bogosavljević"]),
        );
        assert_eq!(expanded.1, [Reason::ScreenTerm]);
        assert_eq!(expanded.0, "send it to Bogosavlevic");

        let smuggled = lock.kept_with_screen_terms(
            "send it to Nadjia",
            "Send the Juniper draft to Nadja.",
            None,
            &terms(&["Nadja", "Juniper"]),
        );
        assert_eq!(smuggled.1, [Reason::ScreenTerm]);
        assert_eq!(smuggled.0, "send it to Nadjia");

        let partial_containment = lock.kept_with_screen_terms(
            "ask anna about the release",
            "Ask Annabelle about the release.",
            None,
            &terms(&["Annabelle"]),
        );
        assert_eq!(partial_containment.1, [Reason::ScreenTerm]);
        assert_eq!(partial_containment.0, "ask anna about the release");

        let reused_spoken = lock.kept_with_screen_terms(
            "send it to Nadjia",
            "Send it to Nadja and Nadya.",
            None,
            &terms(&["Nadja", "Nadya"]),
        );
        assert_eq!(reused_spoken.1, [Reason::ScreenTerm]);
        assert_eq!(reused_spoken.0, "send it to Nadjia");

        let duplicate_word_preserved = lock.kept_with_screen_terms(
            "we should reuse co typing before typing",
            "We should reuse Cotyping before typing.",
            None,
            &terms(&["Cotyping"]),
        );
        assert!(duplicate_word_preserved.1.is_empty());
        assert_eq!(
            duplicate_word_preserved.0,
            "We should reuse Cotyping before typing."
        );

        let split_compound = lock.kept_with_screen_terms(
            "check lokalbot today",
            "Check Lokal Bot today.",
            None,
            &terms(&["Lokal", "Bot"]),
        );
        assert!(split_compound.1.is_empty());
        assert_eq!(split_compound.0, "Check Lokal Bot today.");

        let split_compound_with_extra = lock.kept_with_screen_terms(
            "check lokalbot today",
            "Check Lokal Bot Annabelle today.",
            None,
            &terms(&["Lokal", "Bot", "Annabelle"]),
        );
        assert_eq!(split_compound_with_extra.1, [Reason::ScreenTerm]);
        assert_eq!(split_compound_with_extra.0, "check lokalbot today");

        let repeated_same_term = lock.kept_with_screen_terms(
            "send it to Nadjia",
            "Send it to Nadja and Nadja.",
            None,
            &terms(&["Nadja"]),
        );
        assert_eq!(repeated_same_term.1, [Reason::ScreenTerm]);
        assert_eq!(repeated_same_term.0, "send it to Nadjia");

        let collapsed_two_names = lock.kept_with_screen_terms(
            "tell Nadjia and Nadya about it",
            "Tell Nadja about it.",
            None,
            &terms(&["Nadja"]),
        );
        assert!(collapsed_two_names.1.contains(&Reason::Names));
        assert_eq!(collapsed_two_names.0, "tell Nadjia and Nadya about it");

        let collapsed_with_literal_name = lock.kept_with_screen_terms(
            "tell Nadja and Nadya about it",
            "Tell Nadja about it.",
            None,
            &terms(&["Nadja"]),
        );
        assert!(collapsed_with_literal_name.1.contains(&Reason::Names));
        assert_eq!(
            collapsed_with_literal_name.0,
            "tell Nadja and Nadya about it"
        );
    }
}
