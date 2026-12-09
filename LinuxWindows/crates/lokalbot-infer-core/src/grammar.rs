use std::collections::HashMap;

use lokalbot_infer_proto::{GrammarKind, GrammarSpec};
use sha2::{Digest as _, Sha256};

use crate::backend::TokenBitmaskRef;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct GrammarCacheKey {
    pub kind: GrammarKind,
    pub vocab_hash: String,
    pub schema_sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompiledGrammarHandle {
    pub key: GrammarCacheKey,
    pub compiled_bytes_len: usize,
    pub hit_count: u64,
    last_used_seq: u64,
}

pub struct GrammarCache {
    max_entries: usize,
    seq: u64,
    entries: HashMap<GrammarCacheKey, CompiledGrammarHandle>,
}

impl GrammarCache {
    pub fn new(max_entries: usize) -> Self {
        Self {
            max_entries: max_entries.max(1),
            seq: 0,
            entries: HashMap::new(),
        }
    }

    pub fn key_for(vocab_hash: &str, spec: &GrammarSpec) -> Option<GrammarCacheKey> {
        if spec.kind == GrammarKind::None {
            return None;
        }
        let payload = spec.payload.as_deref().unwrap_or("");
        let digest = hex::encode(Sha256::digest(payload.as_bytes()));
        Some(GrammarCacheKey {
            kind: spec.kind,
            vocab_hash: vocab_hash.to_string(),
            schema_sha256: digest,
        })
    }

    pub fn get_or_compile<F>(
        &mut self,
        vocab_hash: &str,
        spec: &GrammarSpec,
        compile: F,
    ) -> Option<(CompiledGrammarHandle, bool)>
    where
        F: FnOnce(&GrammarSpec) -> usize,
    {
        let key = Self::key_for(vocab_hash, spec)?;
        self.seq = self.seq.saturating_add(1);
        if let Some(existing) = self.entries.get_mut(&key) {
            existing.hit_count = existing.hit_count.saturating_add(1);
            existing.last_used_seq = self.seq;
            return Some((existing.clone(), true));
        }
        if self.entries.len() >= self.max_entries
            && let Some(victim) = self
                .entries
                .values()
                .min_by_key(|entry| entry.last_used_seq)
                .map(|entry| entry.key.clone())
        {
            self.entries.remove(&victim);
        }
        let compiled_bytes_len = compile(spec);
        let handle = CompiledGrammarHandle {
            key: key.clone(),
            compiled_bytes_len,
            hit_count: 0,
            last_used_seq: self.seq,
        };
        self.entries.insert(key, handle.clone());
        Some((handle, false))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ContainerState {
    ObjectStart,
    ObjectKey,
    ObjectColon,
    ObjectValue,
    ObjectCommaOrEnd,
    ArrayStart,
    ArrayValue,
    ArrayCommaOrEnd,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AtomState {
    None,
    String {
        escaped: bool,
        unicode_left: u8,
        for_key: bool,
    },
    Literal {
        target: &'static [u8],
        matched: usize,
    },
    Number {
        stage: NumberStage,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NumberStage {
    AfterSign,
    LeadingZero,
    IntDigits,
    AfterDot,
    FracDigits,
    AfterExp,
    ExpSign,
    ExpDigits,
}

const MAX_JSON_DEPTH: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JsonPrefixState {
    root_object_only: bool,
    started: bool,
    finished: bool,
    depth: u8,
    stack: [ContainerState; MAX_JSON_DEPTH],
    atom: AtomState,
}

impl JsonPrefixState {
    pub fn new(root_object_only: bool) -> Self {
        Self {
            root_object_only,
            started: false,
            finished: false,
            depth: 0,
            stack: [ContainerState::ObjectStart; MAX_JSON_DEPTH],
            atom: AtomState::None,
        }
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }

    fn stack_last(&self) -> Option<ContainerState> {
        if self.depth == 0 {
            None
        } else {
            Some(self.stack[self.depth as usize - 1])
        }
    }

    fn stack_last_mut(&mut self) -> Option<&mut ContainerState> {
        if self.depth == 0 {
            None
        } else {
            Some(&mut self.stack[self.depth as usize - 1])
        }
    }

    fn stack_push(&mut self, state: ContainerState) -> bool {
        if (self.depth as usize) >= MAX_JSON_DEPTH {
            return false;
        }
        self.stack[self.depth as usize] = state;
        self.depth += 1;
        true
    }

    fn stack_pop(&mut self) {
        if self.depth > 0 {
            self.depth -= 1;
        }
    }

    pub fn is_complete(&self) -> bool {
        if self.finished {
            return true;
        }
        if !self.started || self.depth != 0 {
            return false;
        }
        match self.atom {
            AtomState::None => true,
            AtomState::Number { stage } => matches!(
                stage,
                NumberStage::LeadingZero
                    | NumberStage::IntDigits
                    | NumberStage::FracDigits
                    | NumberStage::ExpDigits
            ),
            AtomState::Literal { target, matched } => matched == target.len(),
            AtomState::String { .. } => false,
        }
    }

    fn finish_value(&mut self) {
        self.atom = AtomState::None;
        if let Some(top) = self.stack_last_mut() {
            *top = match *top {
                ContainerState::ObjectValue => ContainerState::ObjectCommaOrEnd,
                ContainerState::ArrayStart | ContainerState::ArrayValue => {
                    ContainerState::ArrayCommaOrEnd
                }
                other => other,
            };
        } else {
            self.finished = true;
        }
    }

    fn finish_key(&mut self) {
        self.atom = AtomState::None;
        if let Some(top) = self.stack_last_mut() {
            *top = ContainerState::ObjectColon;
        }
    }

    fn start_value_byte(&mut self, b: u8) -> bool {
        if self.root_object_only && !self.started && b != b'{' {
            return false;
        }
        self.started = true;
        match b {
            b'{' => self.stack_push(ContainerState::ObjectStart),
            b'[' => self.stack_push(ContainerState::ArrayStart),
            b'"' => {
                self.atom = AtomState::String {
                    escaped: false,
                    unicode_left: 0,
                    for_key: false,
                };
                true
            }
            b't' => {
                self.atom = AtomState::Literal {
                    target: b"true",
                    matched: 1,
                };
                true
            }
            b'f' => {
                self.atom = AtomState::Literal {
                    target: b"false",
                    matched: 1,
                };
                true
            }
            b'n' => {
                self.atom = AtomState::Literal {
                    target: b"null",
                    matched: 1,
                };
                true
            }
            b'-' => {
                self.atom = AtomState::Number {
                    stage: NumberStage::AfterSign,
                };
                true
            }
            b'0' => {
                self.atom = AtomState::Number {
                    stage: NumberStage::LeadingZero,
                };
                true
            }
            b'1'..=b'9' => {
                self.atom = AtomState::Number {
                    stage: NumberStage::IntDigits,
                };
                true
            }
            _ => false,
        }
    }

    pub fn advance_byte(&mut self, b: u8) -> bool {
        if let AtomState::String {
            mut escaped,
            mut unicode_left,
            for_key,
        } = self.atom
        {
            if unicode_left > 0 {
                if !b.is_ascii_hexdigit() {
                    return false;
                }
                unicode_left -= 1;
                self.atom = AtomState::String {
                    escaped: false,
                    unicode_left,
                    for_key,
                };
                return true;
            }
            if escaped {
                match b {
                    b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => {
                        escaped = false;
                    }
                    b'u' => {
                        escaped = false;
                        unicode_left = 4;
                    }
                    _ => return false,
                }
                self.atom = AtomState::String {
                    escaped,
                    unicode_left,
                    for_key,
                };
                return true;
            }
            if b < 0x20 {
                return false;
            }
            if b == b'\\' {
                self.atom = AtomState::String {
                    escaped: true,
                    unicode_left: 0,
                    for_key,
                };
                return true;
            }
            if b == b'"' {
                if for_key {
                    self.finish_key();
                } else {
                    self.finish_value();
                }
                return true;
            }
            return true;
        }

        if let AtomState::Literal { target, matched } = self.atom {
            if matched < target.len() && target[matched] == b {
                let next = matched + 1;
                if next == target.len() {
                    self.finish_value();
                } else {
                    self.atom = AtomState::Literal {
                        target,
                        matched: next,
                    };
                }
                return true;
            }
            return false;
        }

        if let AtomState::Number { stage } = self.atom {
            let next_stage = match (stage, b) {
                (NumberStage::AfterSign, b'0') => Some(NumberStage::LeadingZero),
                (NumberStage::AfterSign, b'1'..=b'9') => Some(NumberStage::IntDigits),
                (NumberStage::IntDigits, b'0'..=b'9') => Some(NumberStage::IntDigits),
                (NumberStage::LeadingZero | NumberStage::IntDigits, b'.') => {
                    Some(NumberStage::AfterDot)
                }
                (NumberStage::AfterDot | NumberStage::FracDigits, b'0'..=b'9') => {
                    Some(NumberStage::FracDigits)
                }
                (
                    NumberStage::LeadingZero | NumberStage::IntDigits | NumberStage::FracDigits,
                    b'e' | b'E',
                ) => Some(NumberStage::AfterExp),
                (NumberStage::AfterExp, b'+' | b'-') => Some(NumberStage::ExpSign),
                (
                    NumberStage::AfterExp | NumberStage::ExpSign | NumberStage::ExpDigits,
                    b'0'..=b'9',
                ) => Some(NumberStage::ExpDigits),
                _ => None,
            };
            if let Some(ns) = next_stage {
                self.atom = AtomState::Number { stage: ns };
                return true;
            }
            let valid_end = matches!(
                stage,
                NumberStage::LeadingZero
                    | NumberStage::IntDigits
                    | NumberStage::FracDigits
                    | NumberStage::ExpDigits
            );
            if !valid_end {
                return false;
            }
            self.finish_value();
        }

        if b.is_ascii_whitespace() {
            return true;
        }
        if self.finished {
            return false;
        }

        match self.stack_last() {
            None => self.start_value_byte(b),
            Some(ContainerState::ObjectStart) => match b {
                b'}' => {
                    self.stack_pop();
                    self.finish_value();
                    true
                }
                b'"' => {
                    self.atom = AtomState::String {
                        escaped: false,
                        unicode_left: 0,
                        for_key: true,
                    };
                    true
                }
                _ => false,
            },
            Some(ContainerState::ObjectKey) => {
                if b == b'"' {
                    self.atom = AtomState::String {
                        escaped: false,
                        unicode_left: 0,
                        for_key: true,
                    };
                    true
                } else {
                    false
                }
            }
            Some(ContainerState::ObjectColon) => {
                if b == b':' {
                    if let Some(top) = self.stack_last_mut() {
                        *top = ContainerState::ObjectValue;
                    }
                    true
                } else {
                    false
                }
            }
            Some(ContainerState::ObjectValue) => self.start_value_byte(b),
            Some(ContainerState::ObjectCommaOrEnd) => match b {
                b',' => {
                    if let Some(top) = self.stack_last_mut() {
                        *top = ContainerState::ObjectKey;
                    }
                    true
                }
                b'}' => {
                    self.stack_pop();
                    self.finish_value();
                    true
                }
                _ => false,
            },
            Some(ContainerState::ArrayStart) => {
                if b == b']' {
                    self.stack_pop();
                    self.finish_value();
                    true
                } else {
                    self.start_value_byte(b)
                }
            }
            Some(ContainerState::ArrayValue) => self.start_value_byte(b),
            Some(ContainerState::ArrayCommaOrEnd) => match b {
                b',' => {
                    if let Some(top) = self.stack_last_mut() {
                        *top = ContainerState::ArrayValue;
                    }
                    true
                }
                b']' => {
                    self.stack_pop();
                    self.finish_value();
                    true
                }
                _ => false,
            },
        }
    }

    pub fn advance_str(&mut self, piece: &str) -> bool {
        if let AtomState::String {
            escaped: false,
            unicode_left: 0,
            ..
        } = self.atom
            && piece.bytes().all(|b| b >= 0x20 && b != b'"' && b != b'\\')
        {
            return true;
        }
        for b in piece.bytes() {
            if !self.advance_byte(b) {
                return false;
            }
        }
        true
    }

    pub fn can_accept(&self, piece: &str) -> bool {
        if piece.is_empty() {
            return false;
        }
        if let AtomState::String {
            escaped: false,
            unicode_left: 0,
            ..
        } = self.atom
            && piece.bytes().all(|b| b >= 0x20 && b != b'"' && b != b'\\')
        {
            return true;
        }
        if self.finished {
            return piece.bytes().all(|b| b.is_ascii_whitespace());
        }
        let mut copy = *self;
        copy.advance_str(piece)
    }
}

#[derive(Clone, Debug)]
pub enum GrammarMatcher {
    Json(JsonPrefixState),
    TokenHealPrefix { remaining: String },
}

impl GrammarMatcher {
    pub fn from_spec(spec: &GrammarSpec) -> Option<Self> {
        match spec.kind {
            GrammarKind::None => None,
            GrammarKind::JsonSchema => {
                let root_object_only = spec
                    .payload
                    .as_deref()
                    .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
                    .and_then(|v| {
                        v.get("type")
                            .and_then(|t| t.as_str())
                            .map(|t| t == "object")
                    })
                    .unwrap_or(true);
                Some(Self::Json(JsonPrefixState::new(root_object_only)))
            }
            GrammarKind::TokenHealPrefix => {
                let prefix = spec.payload.clone().unwrap_or_default();
                if prefix.is_empty() {
                    None
                } else {
                    Some(Self::TokenHealPrefix { remaining: prefix })
                }
            }
            GrammarKind::Lark => None,
        }
    }

    pub fn is_complete(&self) -> bool {
        match self {
            Self::Json(state) => state.is_complete(),
            Self::TokenHealPrefix { remaining } => remaining.is_empty(),
        }
    }

    pub fn is_finished(&self) -> bool {
        match self {
            Self::Json(state) => state.is_finished(),
            Self::TokenHealPrefix { .. } => false,
        }
    }

    pub fn needs_mask(&self) -> bool {
        match self {
            Self::Json(_) => true,
            Self::TokenHealPrefix { remaining } => !remaining.is_empty(),
        }
    }

    pub fn advance(&mut self, piece: &str) -> bool {
        match self {
            Self::Json(state) => state.advance_str(piece),
            Self::TokenHealPrefix { remaining } => {
                if remaining.is_empty() {
                    return true;
                }
                if let Some(rest) = remaining.strip_prefix(piece) {
                    *remaining = rest.to_string();
                    true
                } else if piece.starts_with(remaining.as_str()) {
                    remaining.clear();
                    true
                } else {
                    false
                }
            }
        }
    }

    pub fn build_bitmask(
        &self,
        vocab_pieces: &[String],
        is_eog: impl Fn(i32) -> bool,
    ) -> TokenBitmaskRef {
        let vocab_size = vocab_pieces.len();
        let word_count = vocab_size.div_ceil(32);
        let mut words = vec![0u32; word_count];
        let complete = self.is_complete();
        let mut any_allowed = false;

        match self {
            Self::Json(state) => {
                for (idx, piece) in vocab_pieces.iter().enumerate() {
                    let allow = if is_eog(idx as i32) {
                        complete
                    } else if state.finished {
                        false
                    } else {
                        state.can_accept(piece)
                    };
                    if allow {
                        words[idx / 32] |= 1u32 << (idx % 32);
                        any_allowed = true;
                    }
                }
            }
            Self::TokenHealPrefix { remaining } => {
                if remaining.is_empty() {
                    words.fill(u32::MAX);
                    any_allowed = true;
                } else {
                    for (idx, piece) in vocab_pieces.iter().enumerate() {
                        if piece.is_empty() || is_eog(idx as i32) {
                            continue;
                        }
                        if remaining.starts_with(piece.as_str())
                            || piece.starts_with(remaining.as_str())
                        {
                            words[idx / 32] |= 1u32 << (idx % 32);
                            any_allowed = true;
                        }
                    }
                }
            }
        }

        if !any_allowed {
            words.fill(u32::MAX);
        }
        TokenBitmaskRef {
            vocab_size: vocab_size as u32,
            words,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caches_compiled_grammars_by_content_hash_and_vocab() {
        let mut cache = GrammarCache::new(2);
        let schema = GrammarSpec {
            kind: GrammarKind::JsonSchema,
            payload: Some(r#"{"type":"object"}"#.into()),
        };
        let mut compiles = 0usize;
        let (h1, hit1) = cache
            .get_or_compile("vocab-a", &schema, |s| {
                compiles += 1;
                s.payload.as_ref().map_or(0, String::len)
            })
            .unwrap();
        assert!(!hit1);
        assert_eq!(h1.hit_count, 0);

        let (h2, hit2) = cache
            .get_or_compile("vocab-a", &schema, |_| {
                compiles += 1;
                0
            })
            .unwrap();
        assert!(hit2);
        assert_eq!(h2.hit_count, 1);
        assert_eq!(compiles, 1);

        let (_, hit_other_vocab) = cache
            .get_or_compile("vocab-b", &schema, |_| {
                compiles += 1;
                16
            })
            .unwrap();
        assert!(!hit_other_vocab);
        assert_eq!(compiles, 2);

        assert!(
            cache
                .get_or_compile("vocab-a", &GrammarSpec::default(), |_| 0)
                .is_none()
        );
    }

    #[test]
    fn json_grammar_matcher_masks_invalid_tokens_and_allows_eog_only_after_close() {
        let vocab = vec![
            "<eos>".to_string(),
            "hello".to_string(),
            "{".to_string(),
            "\"ok\"".to_string(),
            ":".to_string(),
            "true".to_string(),
            "}".to_string(),
        ];
        let spec = GrammarSpec {
            kind: GrammarKind::JsonSchema,
            payload: Some(r#"{"type":"object"}"#.into()),
        };
        let mut matcher = GrammarMatcher::from_spec(&spec).unwrap();
        let bit =
            |mask: &TokenBitmaskRef, idx: usize| (mask.words[idx / 32] & (1 << (idx % 32))) != 0;

        let m0 = matcher.build_bitmask(&vocab, |t| t == 0);
        assert!(!bit(&m0, 0));
        assert!(!bit(&m0, 1));
        assert!(bit(&m0, 2));

        assert!(matcher.advance("{"));
        assert!(matcher.advance("\"ok\""));
        assert!(matcher.advance(":"));
        assert!(matcher.advance("true"));
        assert!(!matcher.is_complete());

        let m_before_close = matcher.build_bitmask(&vocab, |t| t == 0);
        assert!(!bit(&m_before_close, 0));
        assert!(bit(&m_before_close, 6));

        assert!(matcher.advance("}"));
        assert!(matcher.is_complete());
        let m_done = matcher.build_bitmask(&vocab, |t| t == 0);
        assert!(bit(&m_done, 0));
        assert!(!bit(&m_done, 1));
    }

    #[test]
    fn token_heal_prefix_matcher_accepts_partial_and_superstring_tokens() {
        let vocab = vec![
            "<eos>".to_string(),
            "foo".to_string(),
            "hel".to_string(),
            "hello world".to_string(),
            "world".to_string(),
        ];
        let spec = GrammarSpec {
            kind: GrammarKind::TokenHealPrefix,
            payload: Some("hello".into()),
        };
        let mut matcher = GrammarMatcher::from_spec(&spec).unwrap();
        let bit =
            |mask: &TokenBitmaskRef, idx: usize| (mask.words[idx / 32] & (1 << (idx % 32))) != 0;

        let m0 = matcher.build_bitmask(&vocab, |t| t == 0);
        assert!(!bit(&m0, 0));
        assert!(!bit(&m0, 1));
        assert!(bit(&m0, 2));
        assert!(bit(&m0, 3));

        assert!(matcher.advance("hel"));
        assert!(!matcher.is_complete());
        assert!(matcher.advance("lo world"));
        assert!(matcher.is_complete());
    }
}
