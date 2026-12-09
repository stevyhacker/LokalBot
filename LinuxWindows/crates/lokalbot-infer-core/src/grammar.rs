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
pub enum JsonValueType {
    Any,
    String,
    Number,
    Integer,
    Boolean,
    Array,
    Object,
    Null,
}

impl JsonValueType {
    fn from_schema_str(raw: Option<&str>) -> Self {
        match raw {
            Some("string") => Self::String,
            Some("number") => Self::Number,
            Some("integer") => Self::Integer,
            Some("boolean") => Self::Boolean,
            Some("array") => Self::Array,
            Some("object") => Self::Object,
            Some("null") => Self::Null,
            _ => Self::Any,
        }
    }

    fn allows_start_byte(self, b: u8) -> bool {
        match self {
            Self::Any => true,
            Self::String => b == b'"',
            Self::Number | Self::Integer => b == b'-' || b.is_ascii_digit(),
            Self::Boolean => b == b't' || b == b'f',
            Self::Array => b == b'[',
            Self::Object => b == b'{',
            Self::Null => b == b'n',
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsonPropertyRule {
    pub name: String,
    pub value_type: JsonValueType,
    pub enum_values: Vec<String>,
}

impl JsonPropertyRule {
    fn has_enum_prefix(&self, prefix: &[u8]) -> bool {
        self.enum_values
            .iter()
            .any(|v| v.as_bytes().starts_with(prefix))
    }

    fn matches_enum(&self, candidate: &[u8]) -> bool {
        self.enum_values.iter().any(|v| v.as_bytes() == candidate)
    }
}

const MAX_SCHEMA_PROPERTIES: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsonSchemaRules {
    pub root_object_only: bool,
    pub strict_properties: bool,
    pub properties: Vec<JsonPropertyRule>,
    pub required_mask: u64,
    pub all_props_mask: u64,
}

impl Default for JsonSchemaRules {
    fn default() -> Self {
        Self {
            root_object_only: true,
            strict_properties: false,
            properties: Vec::new(),
            required_mask: 0,
            all_props_mask: 0,
        }
    }
}

impl JsonSchemaRules {
    pub fn from_schema_json(payload: Option<&str>) -> Self {
        let Some(raw) = payload else {
            return Self::default();
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) else {
            return Self::default();
        };
        let root_object_only = value
            .get("type")
            .and_then(|t| t.as_str())
            .map(|t| t == "object")
            .unwrap_or(true);
        let mut properties = Vec::new();
        if let Some(props) = value.get("properties").and_then(|p| p.as_object()) {
            for (name, prop_val) in props.iter().take(MAX_SCHEMA_PROPERTIES) {
                if name.len() > MAX_KEY_BYTES {
                    continue;
                }
                let enum_values: Vec<String> = prop_val
                    .get("enum")
                    .and_then(|e| e.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|item| item.as_str().map(ToOwned::to_owned))
                            .filter(|s| s.len() <= MAX_KEY_BYTES)
                            .collect()
                    })
                    .unwrap_or_default();
                let mut value_type =
                    JsonValueType::from_schema_str(prop_val.get("type").and_then(|t| t.as_str()));
                if value_type == JsonValueType::Any && !enum_values.is_empty() {
                    value_type = JsonValueType::String;
                }
                properties.push(JsonPropertyRule {
                    name: name.clone(),
                    value_type,
                    enum_values,
                });
            }
        }
        let strict_properties = !properties.is_empty()
            && value.get("additionalProperties").and_then(|v| v.as_bool()) == Some(false);
        let all_props_mask = if properties.len() >= 64 {
            u64::MAX
        } else if properties.is_empty() {
            0
        } else {
            (1u64 << properties.len()) - 1
        };
        let mut required_mask = 0u64;
        if let Some(req_arr) = value.get("required").and_then(|r| r.as_array()) {
            for item in req_arr {
                if let Some(name) = item.as_str()
                    && let Some(idx) = properties.iter().position(|p| p.name == name)
                    && idx < 64
                {
                    required_mask |= 1u64 << idx;
                }
            }
        }
        Self {
            root_object_only,
            strict_properties,
            properties,
            required_mask,
            all_props_mask,
        }
    }

    fn has_unseen_key_prefix(&self, prefix: &[u8], seen_props: u64) -> bool {
        self.properties.iter().enumerate().any(|(idx, p)| {
            (idx >= 64 || (seen_props & (1u64 << idx)) == 0)
                && p.name.as_bytes().starts_with(prefix)
        })
    }

    fn find_property(&self, name: &[u8]) -> Option<u8> {
        self.properties
            .iter()
            .position(|p| p.name.as_bytes() == name)
            .and_then(|idx| u8::try_from(idx).ok())
    }

    fn find_unseen_property(&self, name: &[u8], seen_props: u64) -> Option<u8> {
        self.properties
            .iter()
            .enumerate()
            .position(|(idx, p)| {
                (idx >= 64 || (seen_props & (1u64 << idx)) == 0) && p.name.as_bytes() == name
            })
            .and_then(|idx| u8::try_from(idx).ok())
    }

    fn property(&self, idx: u8) -> Option<&JsonPropertyRule> {
        if idx == u8::MAX {
            None
        } else {
            self.properties.get(idx as usize)
        }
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
const MAX_KEY_BYTES: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JsonPrefixState {
    root_object_only: bool,
    started: bool,
    finished: bool,
    depth: u8,
    stack: [ContainerState; MAX_JSON_DEPTH],
    atom: AtomState,
    active_prop: u8,
    seen_props: u64,
    key_len: u8,
    key_overflow: bool,
    key_buf: [u8; MAX_KEY_BYTES],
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
            active_prop: u8::MAX,
            seen_props: 0,
            key_len: 0,
            key_overflow: false,
            key_buf: [0u8; MAX_KEY_BYTES],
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

    fn reset_key_buf(&mut self) {
        self.key_len = 0;
        self.key_overflow = false;
    }

    fn push_key_byte(&mut self, b: u8) {
        if (self.key_len as usize) < MAX_KEY_BYTES {
            self.key_buf[self.key_len as usize] = b;
            self.key_len += 1;
        } else {
            self.key_overflow = true;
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
            let next = match *top {
                ContainerState::ObjectValue => ContainerState::ObjectCommaOrEnd,
                ContainerState::ArrayStart | ContainerState::ArrayValue => {
                    ContainerState::ArrayCommaOrEnd
                }
                other => other,
            };
            *top = next;
            if self.depth == 1 && next == ContainerState::ObjectCommaOrEnd {
                self.active_prop = u8::MAX;
                self.reset_key_buf();
            }
        } else {
            self.finished = true;
            self.active_prop = u8::MAX;
            self.reset_key_buf();
        }
    }

    fn finish_key(&mut self) {
        self.atom = AtomState::None;
        if let Some(top) = self.stack_last_mut() {
            *top = ContainerState::ObjectColon;
        }
    }

    fn start_value_byte_with_rules(&mut self, b: u8, rules: &JsonSchemaRules) -> bool {
        if self.root_object_only && !self.started && b != b'{' {
            return false;
        }
        if self.depth == 1
            && self.stack_last() == Some(ContainerState::ObjectValue)
            && let Some(prop) = rules.property(self.active_prop)
            && !prop.value_type.allows_start_byte(b)
        {
            return false;
        }
        self.started = true;
        match b {
            b'{' => self.stack_push(ContainerState::ObjectStart),
            b'[' => self.stack_push(ContainerState::ArrayStart),
            b'"' => {
                if self.depth == 1 && self.stack_last() == Some(ContainerState::ObjectValue) {
                    self.reset_key_buf();
                }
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
        let rules = JsonSchemaRules {
            root_object_only: self.root_object_only,
            strict_properties: false,
            properties: Vec::new(),
            required_mask: 0,
            all_props_mask: 0,
        };
        self.advance_byte_with_rules(b, &rules)
    }

    pub fn advance_byte_with_rules(&mut self, b: u8, rules: &JsonSchemaRules) -> bool {
        if let AtomState::String {
            mut escaped,
            mut unicode_left,
            for_key,
        } = self.atom
        {
            let checking_top_key = self.depth == 1 && for_key && !rules.properties.is_empty();
            let checking_enum = self.depth == 1
                && !for_key
                && rules
                    .property(self.active_prop)
                    .is_some_and(|p| !p.enum_values.is_empty());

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
                if checking_top_key && rules.strict_properties || checking_enum {
                    return false;
                }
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
                if checking_top_key && rules.strict_properties || checking_enum {
                    return false;
                }
                self.atom = AtomState::String {
                    escaped: true,
                    unicode_left: 0,
                    for_key,
                };
                return true;
            }
            if b == b'"' {
                if for_key {
                    if checking_top_key {
                        let matched = if self.key_overflow {
                            None
                        } else if rules.strict_properties {
                            rules.find_unseen_property(
                                &self.key_buf[..self.key_len as usize],
                                self.seen_props,
                            )
                        } else {
                            rules.find_property(&self.key_buf[..self.key_len as usize])
                        };
                        if rules.strict_properties && matched.is_none() {
                            return false;
                        }
                        if let Some(idx) = matched
                            && (idx as usize) < 64
                        {
                            self.seen_props |= 1u64 << idx;
                        }
                        self.active_prop = matched.unwrap_or(u8::MAX);
                        self.reset_key_buf();
                    }
                    self.finish_key();
                } else {
                    if checking_enum
                        && let Some(prop) = rules.property(self.active_prop)
                        && (self.key_overflow
                            || !prop.matches_enum(&self.key_buf[..self.key_len as usize]))
                    {
                        return false;
                    }
                    self.finish_value();
                }
                return true;
            }
            if checking_top_key {
                self.push_key_byte(b);
                if rules.strict_properties
                    && (self.key_overflow
                        || !rules.has_unseen_key_prefix(
                            &self.key_buf[..self.key_len as usize],
                            self.seen_props,
                        ))
                {
                    return false;
                }
            } else if checking_enum {
                self.push_key_byte(b);
                if let Some(prop) = rules.property(self.active_prop)
                    && (self.key_overflow
                        || !prop.has_enum_prefix(&self.key_buf[..self.key_len as usize]))
                {
                    return false;
                }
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
            let integer_only = self.depth == 1
                && rules
                    .property(self.active_prop)
                    .is_some_and(|p| p.value_type == JsonValueType::Integer);
            let next_stage = match (stage, b) {
                (NumberStage::AfterSign, b'0') => Some(NumberStage::LeadingZero),
                (NumberStage::AfterSign, b'1'..=b'9') => Some(NumberStage::IntDigits),
                (NumberStage::IntDigits, b'0'..=b'9') => Some(NumberStage::IntDigits),
                (NumberStage::LeadingZero | NumberStage::IntDigits, b'.') if !integer_only => {
                    Some(NumberStage::AfterDot)
                }
                (NumberStage::AfterDot | NumberStage::FracDigits, b'0'..=b'9') => {
                    Some(NumberStage::FracDigits)
                }
                (
                    NumberStage::LeadingZero | NumberStage::IntDigits | NumberStage::FracDigits,
                    b'e' | b'E',
                ) if !integer_only => Some(NumberStage::AfterExp),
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
            None => self.start_value_byte_with_rules(b, rules),
            Some(ContainerState::ObjectStart) => match b {
                b'}' => {
                    if self.depth == 1
                        && (self.seen_props & rules.required_mask) != rules.required_mask
                    {
                        return false;
                    }
                    self.stack_pop();
                    self.finish_value();
                    true
                }
                b'"' => {
                    if self.depth == 1 {
                        self.reset_key_buf();
                    }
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
                    if self.depth == 1 {
                        self.reset_key_buf();
                    }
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
            Some(ContainerState::ObjectValue) => self.start_value_byte_with_rules(b, rules),
            Some(ContainerState::ObjectCommaOrEnd) => match b {
                b',' => {
                    if self.depth == 1
                        && rules.strict_properties
                        && (self.seen_props & rules.all_props_mask) == rules.all_props_mask
                    {
                        return false;
                    }
                    if let Some(top) = self.stack_last_mut() {
                        *top = ContainerState::ObjectKey;
                    }
                    true
                }
                b'}' => {
                    if self.depth == 1
                        && (self.seen_props & rules.required_mask) != rules.required_mask
                    {
                        return false;
                    }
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
                    self.start_value_byte_with_rules(b, rules)
                }
            }
            Some(ContainerState::ArrayValue) => self.start_value_byte_with_rules(b, rules),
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

    fn is_unconstrained_string(&self, rules: &JsonSchemaRules) -> bool {
        let AtomState::String {
            escaped: false,
            unicode_left: 0,
            for_key,
        } = self.atom
        else {
            return false;
        };
        if self.depth != 1 {
            return true;
        }
        if for_key {
            rules.properties.is_empty()
        } else {
            rules
                .property(self.active_prop)
                .is_none_or(|p| p.enum_values.is_empty())
        }
    }

    pub fn advance_str(&mut self, piece: &str) -> bool {
        let rules = JsonSchemaRules {
            root_object_only: self.root_object_only,
            ..Default::default()
        };
        self.advance_str_with_rules(piece, &rules)
    }

    pub fn advance_str_with_rules(&mut self, piece: &str, rules: &JsonSchemaRules) -> bool {
        if self.is_unconstrained_string(rules)
            && piece.bytes().all(|b| b >= 0x20 && b != b'"' && b != b'\\')
        {
            return true;
        }
        for b in piece.bytes() {
            if !self.advance_byte_with_rules(b, rules) {
                return false;
            }
        }
        true
    }

    pub fn can_accept(&self, piece: &str) -> bool {
        let rules = JsonSchemaRules {
            root_object_only: self.root_object_only,
            ..Default::default()
        };
        self.can_accept_with_rules(piece, &rules)
    }

    pub fn can_accept_with_rules(&self, piece: &str, rules: &JsonSchemaRules) -> bool {
        if piece.is_empty() {
            return false;
        }
        if self.is_unconstrained_string(rules)
            && piece.bytes().all(|b| b >= 0x20 && b != b'"' && b != b'\\')
        {
            return true;
        }
        if self.finished {
            return piece.bytes().all(|b| b.is_ascii_whitespace());
        }
        let mut copy = *self;
        copy.advance_str_with_rules(piece, rules)
    }
}

#[derive(Clone, Debug)]
pub enum GrammarMatcher {
    Json {
        state: JsonPrefixState,
        rules: JsonSchemaRules,
    },
    TokenHealPrefix {
        remaining: String,
    },
}

impl GrammarMatcher {
    pub fn from_spec(spec: &GrammarSpec) -> Option<Self> {
        match spec.kind {
            GrammarKind::None => None,
            GrammarKind::JsonSchema => {
                let rules = JsonSchemaRules::from_schema_json(spec.payload.as_deref());
                let state = JsonPrefixState::new(rules.root_object_only);
                Some(Self::Json { state, rules })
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
            Self::Json { state, .. } => state.is_complete(),
            Self::TokenHealPrefix { remaining } => remaining.is_empty(),
        }
    }

    pub fn is_finished(&self) -> bool {
        match self {
            Self::Json { state, .. } => state.is_finished(),
            Self::TokenHealPrefix { .. } => false,
        }
    }

    pub fn needs_mask(&self) -> bool {
        match self {
            Self::Json { .. } => true,
            Self::TokenHealPrefix { remaining } => !remaining.is_empty(),
        }
    }

    pub fn advance(&mut self, piece: &str) -> bool {
        match self {
            Self::Json { state, rules } => state.advance_str_with_rules(piece, rules),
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
            Self::Json { state, rules } => {
                if state.finished {
                    for idx in 0..vocab_size {
                        if is_eog(idx as i32) && complete {
                            words[idx / 32] |= 1u32 << (idx % 32);
                            any_allowed = true;
                        }
                    }
                } else {
                    let unconstrained = state.is_unconstrained_string(rules);
                    let mut allowed_first = [false; 128];
                    if !unconstrained {
                        for (b, slot) in allowed_first.iter_mut().enumerate() {
                            let mut probe = *state;
                            *slot = probe.advance_byte_with_rules(b as u8, rules);
                        }
                    }
                    for (idx, piece) in vocab_pieces.iter().enumerate() {
                        if is_eog(idx as i32) {
                            if complete {
                                words[idx / 32] |= 1u32 << (idx % 32);
                                any_allowed = true;
                            }
                            continue;
                        }
                        let bytes = piece.as_bytes();
                        let Some(&first) = bytes.first() else {
                            continue;
                        };
                        let allow = if unconstrained {
                            if bytes.iter().all(|&b| b >= 0x20 && b != b'"' && b != b'\\') {
                                true
                            } else {
                                state.can_accept_with_rules(piece, rules)
                            }
                        } else if (first as usize) >= 128 || !allowed_first[first as usize] {
                            false
                        } else if bytes.len() == 1 {
                            true
                        } else {
                            state.can_accept_with_rules(piece, rules)
                        };
                        if allow {
                            words[idx / 32] |= 1u32 << (idx % 32);
                            any_allowed = true;
                        }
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
    fn json_schema_enforces_strict_properties_types_and_string_enums() {
        let schema = r#"{
            "type": "object",
            "properties": {
                "day": {"type": "string", "enum": ["Monday", "Tuesday"]},
                "count": {"type": "integer"},
                "done": {"type": "boolean"}
            },
            "required": ["day", "count", "done"],
            "additionalProperties": false
        }"#;
        let vocab = vec![
            "<eos>".to_string(),
            "\"day\"".to_string(),
            "\"bogus\"".to_string(),
            "\"Monday\"".to_string(),
            "\"Friday\"".to_string(),
            "42".to_string(),
            "3.14".to_string(),
            "true".to_string(),
            "\"count\"".to_string(),
            "\"done\"".to_string(),
            "}".to_string(),
            ",".to_string(),
        ];
        let spec = GrammarSpec {
            kind: GrammarKind::JsonSchema,
            payload: Some(schema.into()),
        };
        let mut matcher = GrammarMatcher::from_spec(&spec).unwrap();
        let bit =
            |mask: &TokenBitmaskRef, idx: usize| (mask.words[idx / 32] & (1 << (idx % 32))) != 0;

        assert!(matcher.advance("{"));
        let key_mask = matcher.build_bitmask(&vocab, |t| t == 0);
        assert!(bit(&key_mask, 1));
        assert!(!bit(&key_mask, 2));
        assert!(bit(&key_mask, 8));
        assert!(bit(&key_mask, 9));
        assert!(!bit(&key_mask, 10));

        assert!(matcher.advance("\"day\":"));
        let enum_mask = matcher.build_bitmask(&vocab, |t| t == 0);
        assert!(bit(&enum_mask, 3));
        assert!(!bit(&enum_mask, 4));
        assert!(!bit(&enum_mask, 5));

        assert!(matcher.advance("\"Monday\""));
        let after_first = matcher.build_bitmask(&vocab, |t| t == 0);
        assert!(!bit(&after_first, 10));
        assert!(bit(&after_first, 11));

        assert!(matcher.advance(","));
        let second_key_mask = matcher.build_bitmask(&vocab, |t| t == 0);
        assert!(!bit(&second_key_mask, 1));
        assert!(bit(&second_key_mask, 8));
        assert!(bit(&second_key_mask, 9));

        assert!(matcher.advance("\"count\":"));
        let int_mask = matcher.build_bitmask(&vocab, |t| t == 0);
        assert!(bit(&int_mask, 5));
        assert!(!bit(&int_mask, 6));
        assert!(!bit(&int_mask, 7));

        assert!(matcher.advance("42,\"done\":"));
        let bool_mask = matcher.build_bitmask(&vocab, |t| t == 0);
        assert!(bit(&bool_mask, 7));
        assert!(!bit(&bool_mask, 5));

        assert!(matcher.advance("true"));
        let after_all = matcher.build_bitmask(&vocab, |t| t == 0);
        assert!(bit(&after_all, 10));
        assert!(!bit(&after_all, 11));

        assert!(matcher.advance("}"));
        assert!(matcher.is_finished());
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
