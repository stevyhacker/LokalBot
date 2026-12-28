use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use anyhow::{Result, anyhow};
use llguidance::api::TopLevelGrammar;
use llguidance::{Matcher as LlgMatcher, ParserFactory};
use lokalbot_infer_proto::{GrammarKind, GrammarSpec};
use sha2::{Digest as _, Sha256};
use toktrie::{ApproximateTokEnv, TokEnv, TokRxInfo, TokTrie};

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

type PrefixBuckets = [Vec<(u32, Vec<u8>)>; 256];

pub struct GrammarFactory {
    factory: OnceLock<std::result::Result<Arc<ParserFactory>, String>>,
    vocab_bytes: Arc<Vec<Vec<u8>>>,
    prefix_buckets: Arc<PrefixBuckets>,
    primary_eos: u32,
    eog_tokens: Vec<i32>,
}

impl GrammarFactory {
    pub fn new(vocab_bytes: Arc<Vec<Vec<u8>>>, eog_tokens: Vec<i32>) -> Result<Self> {
        if vocab_bytes.is_empty() {
            return Err(anyhow!("cannot build grammar factory for empty vocabulary"));
        }
        let vocab_size = vocab_bytes.len();
        let valid_eogs: Vec<i32> = eog_tokens
            .into_iter()
            .filter(|&t| t >= 0 && (t as usize) < vocab_size)
            .collect();
        let primary_eos = valid_eogs.first().copied().unwrap_or(0) as u32;
        let eog_set: HashSet<i32> = valid_eogs.iter().copied().collect();
        let mut buckets: PrefixBuckets = std::array::from_fn(|_| Vec::new());
        for (idx, piece) in vocab_bytes.iter().enumerate() {
            if let Some(&first_byte) = piece.first()
                && !eog_set.contains(&(idx as i32))
            {
                buckets[usize::from(first_byte)].push((idx as u32, piece.clone()));
            }
        }
        Ok(Self {
            factory: OnceLock::new(),
            vocab_bytes,
            prefix_buckets: Arc::new(buckets),
            primary_eos,
            eog_tokens: valid_eogs,
        })
    }

    fn parser_factory(&self) -> Result<&Arc<ParserFactory>> {
        let initialized = self.factory.get_or_init(|| {
            let vocab_size = self.vocab_bytes.len();
            let eog_set: HashSet<i32> = self.eog_tokens.iter().copied().collect();
            let mut trie_words = Vec::with_capacity(vocab_size);
            for (idx, raw) in self.vocab_bytes.iter().enumerate() {
                let tok = idx as i32;
                if idx as u32 == self.primary_eos {
                    trie_words.push(b"\xFF<eos>".to_vec());
                } else if eog_set.contains(&tok)
                    || raw.first() == Some(&TokTrie::SPECIAL_TOKEN_MARKER)
                    || raw.len() > usize::from(u16::MAX)
                {
                    trie_words.push(Vec::new());
                } else {
                    trie_words.push(raw.clone());
                }
            }
            let mut info = TokRxInfo::new(vocab_size as u32, self.primary_eos);
            if let Some(&second_eos) = self.eog_tokens.get(1) {
                info.tok_end_of_turn = Some(second_eos as u32);
            }
            let trie = TokTrie::from(&info, &trie_words);
            let tok_env: TokEnv = Arc::new(ApproximateTokEnv::new(trie));
            let mut factory = ParserFactory::new_simple(&tok_env).map_err(|err| err.to_string())?;
            factory.quiet();
            Ok(Arc::new(factory))
        });
        initialized.as_ref().map_err(|err| anyhow!("{err}"))
    }

    pub fn is_llg_initialized(&self) -> bool {
        self.factory.get().is_some()
    }

    pub fn vocab_size(&self) -> usize {
        self.vocab_bytes.len()
    }

    pub fn vocab_bytes(&self) -> &Arc<Vec<Vec<u8>>> {
        &self.vocab_bytes
    }

    pub fn eog_tokens(&self) -> &[i32] {
        &self.eog_tokens
    }
}

pub enum GrammarMatcher {
    Llg {
        matcher: Box<LlgMatcher>,
        vocab_size: usize,
        primary_eos: u32,
        eog_tokens: Vec<i32>,
        finished: bool,
    },
    TokenHealPrefix {
        remaining: Vec<u8>,
        vocab_bytes: Arc<Vec<Vec<u8>>>,
        prefix_buckets: Arc<PrefixBuckets>,
        eog_tokens: Vec<i32>,
    },
}

impl GrammarMatcher {
    pub fn from_spec(factory: &GrammarFactory, spec: &GrammarSpec) -> Result<Option<Self>> {
        match spec.kind {
            GrammarKind::None => Ok(None),
            GrammarKind::JsonSchema => {
                let raw = spec
                    .payload
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(r#"{"type":"object"}"#);
                let schema: serde_json::Value = serde_json::from_str(raw)
                    .map_err(|err| anyhow!("invalid JSON schema: {err}"))?;
                let grammar = TopLevelGrammar::from_json_schema(schema);
                let parser_factory = factory.parser_factory()?;
                let matcher = LlgMatcher::new(parser_factory.create_parser(grammar));
                if let Some(err) = matcher.get_error() {
                    return Err(anyhow!("failed to compile JSON schema grammar: {err}"));
                }
                Ok(Some(Self::Llg {
                    matcher: Box::new(matcher),
                    vocab_size: factory.vocab_size(),
                    primary_eos: factory.primary_eos,
                    eog_tokens: factory.eog_tokens.clone(),
                    finished: false,
                }))
            }
            GrammarKind::Lark => {
                let raw = spec
                    .payload
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| anyhow!("Lark grammar payload is empty"))?;
                let lark = if looks_like_gbnf(raw) {
                    gbnf_to_lark(raw)?
                } else {
                    raw.to_string()
                };
                let grammar = TopLevelGrammar::from_lark(lark);
                let parser_factory = factory.parser_factory()?;
                let matcher = LlgMatcher::new(parser_factory.create_parser(grammar));
                if let Some(err) = matcher.get_error() {
                    return Err(anyhow!("failed to compile grammar: {err}"));
                }
                Ok(Some(Self::Llg {
                    matcher: Box::new(matcher),
                    vocab_size: factory.vocab_size(),
                    primary_eos: factory.primary_eos,
                    eog_tokens: factory.eog_tokens.clone(),
                    finished: false,
                }))
            }
            GrammarKind::TokenHealPrefix => {
                let prefix = spec.payload.as_deref().unwrap_or("");
                if prefix.is_empty() {
                    return Ok(None);
                }
                Ok(Some(Self::TokenHealPrefix {
                    remaining: prefix.as_bytes().to_vec(),
                    vocab_bytes: Arc::clone(&factory.vocab_bytes),
                    prefix_buckets: Arc::clone(&factory.prefix_buckets),
                    eog_tokens: factory.eog_tokens.clone(),
                }))
            }
        }
    }

    pub fn is_finished(&self) -> bool {
        match self {
            Self::Llg {
                matcher, finished, ..
            } => *finished || matcher.is_stopped(),
            Self::TokenHealPrefix { .. } => false,
        }
    }

    pub fn needs_mask(&self) -> bool {
        match self {
            Self::Llg { .. } => true,
            Self::TokenHealPrefix { remaining, .. } => !remaining.is_empty(),
        }
    }

    pub fn consume_token(&mut self, token: i32, piece_bytes: &[u8]) -> Result<()> {
        match self {
            Self::Llg {
                matcher, finished, ..
            } => {
                if token >= 0 {
                    matcher.consume_token(token as u32)?;
                }
                if matcher.is_stopped() {
                    *finished = true;
                }
                Ok(())
            }
            Self::TokenHealPrefix { remaining, .. } => consume_prefix_bytes(remaining, piece_bytes),
        }
    }

    pub fn consume_bytes(&mut self, bytes: &[u8]) -> Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        match self {
            Self::Llg {
                matcher, finished, ..
            } => {
                let tokens = matcher.tok_env()?.tokenize_bytes(bytes);
                if !tokens.is_empty() {
                    matcher.consume_tokens(&tokens)?;
                }
                if matcher.is_stopped() {
                    *finished = true;
                }
                Ok(())
            }
            Self::TokenHealPrefix { remaining, .. } => consume_prefix_bytes(remaining, bytes),
        }
    }

    pub fn build_bitmask(&mut self) -> Result<TokenBitmaskRef> {
        match self {
            Self::Llg {
                matcher,
                vocab_size,
                primary_eos,
                eog_tokens,
                ..
            } => build_llg_bitmask(matcher, *vocab_size, *primary_eos, eog_tokens),
            Self::TokenHealPrefix {
                remaining,
                vocab_bytes,
                prefix_buckets,
                ..
            } => build_prefix_bitmask(remaining, vocab_bytes.len(), prefix_buckets),
        }
    }

    pub fn speculative_bitmasks(
        &mut self,
        proposals: &[i32],
    ) -> Result<(Vec<i32>, Vec<TokenBitmaskRef>)> {
        let first_mask = self.build_bitmask()?;
        if proposals.is_empty() {
            return Ok((Vec::new(), vec![first_mask]));
        }
        let mut accepted = Vec::with_capacity(proposals.len());
        let mut masks = Vec::with_capacity(1 + proposals.len());
        masks.push(first_mask);
        match self {
            Self::Llg {
                matcher,
                vocab_size,
                primary_eos,
                eog_tokens,
                ..
            } => {
                let mut spec_matcher = matcher.deep_clone();
                for &tok in proposals {
                    if tok < 0 || eog_tokens.contains(&tok) {
                        break;
                    }
                    if !masks.last().is_some_and(|m| m.allows(tok)) {
                        break;
                    }
                    if spec_matcher.consume_token(tok as u32).is_err() {
                        break;
                    }
                    match build_llg_bitmask(
                        &mut spec_matcher,
                        *vocab_size,
                        *primary_eos,
                        eog_tokens,
                    ) {
                        Ok(next_mask) => {
                            accepted.push(tok);
                            masks.push(next_mask);
                        }
                        Err(_) => break,
                    }
                }
            }
            Self::TokenHealPrefix {
                remaining,
                vocab_bytes,
                prefix_buckets,
                eog_tokens,
            } => {
                let saved_remaining = remaining.clone();
                for &tok in proposals {
                    if tok < 0 || eog_tokens.contains(&tok) {
                        break;
                    }
                    if !masks.last().is_some_and(|m| m.allows(tok)) {
                        break;
                    }
                    let piece = vocab_bytes
                        .get(tok as usize)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    if consume_prefix_bytes(remaining, piece).is_err() {
                        break;
                    }
                    match build_prefix_bitmask(remaining, vocab_bytes.len(), prefix_buckets) {
                        Ok(next_mask) => {
                            accepted.push(tok);
                            masks.push(next_mask);
                        }
                        Err(_) => break,
                    }
                }
                *remaining = saved_remaining;
            }
        }
        Ok((accepted, masks))
    }
}

fn build_llg_bitmask(
    matcher: &mut LlgMatcher,
    vocab_size: usize,
    primary_eos: u32,
    eog_tokens: &[i32],
) -> Result<TokenBitmaskRef> {
    let vob = matcher.compute_mask_or_eos()?;
    let word_count = vocab_size.div_ceil(32);
    let mut words = vec![0u32; word_count];
    let raw_slice = vob.as_slice();
    let copy_len = words.len().min(raw_slice.len());
    words[..copy_len].copy_from_slice(&raw_slice[..copy_len]);
    let rem = vocab_size % 32;
    if rem != 0
        && let Some(last) = words.last_mut()
    {
        *last &= (1u32 << rem) - 1;
    }
    let eos_allowed = vob.is_allowed(primary_eos);
    for &eog in eog_tokens.iter() {
        if eog >= 0 && (eog as usize) < vocab_size {
            let idx = eog as usize;
            if eos_allowed {
                words[idx / 32] |= 1u32 << (idx % 32);
            } else {
                words[idx / 32] &= !(1u32 << (idx % 32));
            }
        }
    }
    if !words.iter().any(|&w| w != 0) {
        return Err(anyhow!("grammar mask allows no vocabulary tokens"));
    }
    Ok(TokenBitmaskRef {
        vocab_size: vocab_size as u32,
        words,
    })
}

fn build_prefix_bitmask(
    remaining: &[u8],
    vocab_size: usize,
    prefix_buckets: &PrefixBuckets,
) -> Result<TokenBitmaskRef> {
    let word_count = vocab_size.div_ceil(32);
    let mut words = vec![0u32; word_count];
    if remaining.is_empty() {
        words.fill(u32::MAX);
        let rem = vocab_size % 32;
        if rem != 0
            && let Some(last) = words.last_mut()
        {
            *last &= (1u32 << rem) - 1;
        }
        return Ok(TokenBitmaskRef {
            vocab_size: vocab_size as u32,
            words,
        });
    }
    let mut any_allowed = false;
    for &(tok_id, ref piece) in &prefix_buckets[usize::from(remaining[0])] {
        if remaining.starts_with(piece.as_slice()) || piece.as_slice().starts_with(remaining) {
            let idx = tok_id as usize;
            words[idx / 32] |= 1u32 << (idx % 32);
            any_allowed = true;
        }
    }
    if !any_allowed {
        return Err(anyhow!(
            "token-heal prefix grammar matched no vocabulary tokens"
        ));
    }
    Ok(TokenBitmaskRef {
        vocab_size: vocab_size as u32,
        words,
    })
}

fn consume_prefix_bytes(remaining: &mut Vec<u8>, piece: &[u8]) -> Result<()> {
    if remaining.is_empty() {
        return Ok(());
    }
    if remaining.starts_with(piece) {
        remaining.drain(..piece.len());
        Ok(())
    } else if piece.starts_with(remaining.as_slice()) {
        remaining.clear();
        Ok(())
    } else {
        Err(anyhow!("emitted token bytes did not match required prefix"))
    }
}

fn looks_like_gbnf(input: &str) -> bool {
    input
        .lines()
        .any(|line| split_gbnf_rule_header(strip_gbnf_line_comment(line)).is_some())
}

fn strip_gbnf_line_comment(line: &str) -> &str {
    let mut in_string = false;
    let mut in_class = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if in_string {
            if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        if in_class {
            if ch == '\\' {
                escaped = true;
            } else if ch == ']' {
                in_class = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '[' => in_class = true,
            '#' => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn gbnf_rule_name_to_lark(name: &str) -> String {
    if name == "root" {
        return "start".to_string();
    }
    let normalized: String = name
        .chars()
        .map(|c| {
            if c == '-' {
                '_'
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect();
    if normalized == "start" {
        "gbnf_start".to_string()
    } else if normalized
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c == '_')
    {
        normalized
    } else {
        format!("r_{normalized}")
    }
}

fn split_gbnf_rule_header(line: &str) -> Option<(&str, &str)> {
    let trimmed = line.trim_start();
    let ident_len = trimmed
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'_')
        .count();
    if ident_len == 0 {
        return None;
    }
    let name = &trimmed[..ident_len];
    let after_name = trimmed[ident_len..].trim_start();
    let rhs = after_name.strip_prefix("::=")?;
    Some((name, rhs.trim()))
}

fn push_lark_string_char(out: &mut String, ch: char) {
    match ch {
        '"' => out.push_str("\\\""),
        '\\' => out.push_str("\\\\"),
        '\n' => out.push_str("\\n"),
        '\r' => out.push_str("\\r"),
        '\t' => out.push_str("\\t"),
        c if (c as u32) < 0x20 || c as u32 == 0x7F => {
            out.push_str(&format!("\\x{:02x}", c as u32));
        }
        c => out.push(c),
    }
}

fn decode_hex_escape(chars: &[char], idx: &mut usize, digits: usize) -> Result<char> {
    if *idx + digits > chars.len() {
        return Err(anyhow!("truncated GBNF hex escape"));
    }
    let hex: String = chars[*idx..*idx + digits].iter().collect();
    *idx += digits;
    let code =
        u32::from_str_radix(&hex, 16).map_err(|_| anyhow!("invalid GBNF hex escape: {hex}"))?;
    char::from_u32(code).ok_or_else(|| anyhow!("invalid Unicode scalar value: {hex}"))
}

fn translate_gbnf_rhs(rhs: &str, names: &HashMap<String, String>) -> Result<String> {
    let mut out = String::with_capacity(rhs.len() + 16);
    let chars: Vec<char> = rhs.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        match ch {
            '"' => {
                out.push('"');
                i += 1;
                let mut closed = false;
                while i < chars.len() {
                    let c = chars[i];
                    i += 1;
                    if c == '"' {
                        closed = true;
                        break;
                    }
                    if c == '\\' {
                        if i >= chars.len() {
                            return Err(anyhow!("unterminated GBNF string escape"));
                        }
                        let esc = chars[i];
                        i += 1;
                        match esc {
                            'n' => out.push_str("\\n"),
                            'r' => out.push_str("\\r"),
                            't' => out.push_str("\\t"),
                            '"' => out.push_str("\\\""),
                            '\\' => out.push_str("\\\\"),
                            'x' => {
                                let decoded = decode_hex_escape(&chars, &mut i, 2)?;
                                push_lark_string_char(&mut out, decoded);
                            }
                            'u' => {
                                let decoded = decode_hex_escape(&chars, &mut i, 4)?;
                                push_lark_string_char(&mut out, decoded);
                            }
                            'U' => {
                                let decoded = decode_hex_escape(&chars, &mut i, 8)?;
                                push_lark_string_char(&mut out, decoded);
                            }
                            other => push_lark_string_char(&mut out, other),
                        }
                    } else {
                        push_lark_string_char(&mut out, c);
                    }
                }
                if !closed {
                    return Err(anyhow!("unterminated GBNF string literal"));
                }
                out.push('"');
            }
            '[' => {
                out.push('/');
                out.push('[');
                i += 1;
                let mut closed = false;
                while i < chars.len() {
                    let c = chars[i];
                    i += 1;
                    if c == '\\' {
                        out.push('\\');
                        if i < chars.len() {
                            out.push(chars[i]);
                            i += 1;
                        }
                    } else if c == '/' {
                        out.push('\\');
                        out.push('/');
                    } else if c == ']' {
                        out.push(']');
                        closed = true;
                        break;
                    } else {
                        out.push(c);
                    }
                }
                if !closed {
                    return Err(anyhow!("unterminated GBNF character class"));
                }
                if i < chars.len() && matches!(chars[i], '*' | '+' | '?') {
                    out.push(chars[i]);
                    i += 1;
                }
                out.push('/');
            }
            '.' => {
                out.push_str("/./");
                i += 1;
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                let start = i;
                while i < chars.len()
                    && (chars[i].is_ascii_alphanumeric() || chars[i] == '-' || chars[i] == '_')
                {
                    i += 1;
                }
                let ident: String = chars[start..i].iter().collect();
                if let Some(mapped) = names.get(&ident) {
                    out.push_str(mapped);
                } else {
                    out.push_str(&gbnf_rule_name_to_lark(&ident));
                }
            }
            _ => {
                out.push(ch);
                i += 1;
            }
        }
    }
    Ok(out)
}

pub fn gbnf_to_lark(gbnf: &str) -> Result<String> {
    let mut rules: Vec<(String, String)> = Vec::new();
    for raw_line in gbnf.lines() {
        let stripped = strip_gbnf_line_comment(raw_line).trim();
        if stripped.is_empty() {
            continue;
        }
        if let Some((name, rhs)) = split_gbnf_rule_header(stripped) {
            rules.push((name.to_string(), rhs.to_string()));
        } else if let Some((_, prev_rhs)) = rules.last_mut() {
            prev_rhs.push(' ');
            prev_rhs.push_str(stripped);
        } else {
            return Err(anyhow!("invalid GBNF grammar line before first rule"));
        }
    }
    if rules.is_empty() {
        return Err(anyhow!("GBNF grammar contains no rules"));
    }
    let mut names = HashMap::with_capacity(rules.len());
    let mut used = HashSet::with_capacity(rules.len());
    let mut next_suffix: HashMap<String, usize> = HashMap::new();
    for (name, _) in &rules {
        if names.contains_key(name) {
            continue;
        }
        let base = gbnf_rule_name_to_lark(name);
        let candidate = if used.insert(base.clone()) {
            base
        } else {
            let suffix = next_suffix.entry(base.clone()).or_insert(2);
            loop {
                let next = format!("{base}_{}", *suffix);
                *suffix += 1;
                if used.insert(next.clone()) {
                    break next;
                }
            }
        };
        names.insert(name.clone(), candidate);
    }
    if !names.contains_key("root") {
        return Err(anyhow!("GBNF grammar must define a root rule"));
    }
    let mut out = String::new();
    for (name, rhs) in &rules {
        let lark_name = &names[name];
        let lark_rhs = translate_gbnf_rhs(rhs, &names)?;
        out.push_str(lark_name);
        out.push_str(": ");
        out.push_str(&lark_rhs);
        out.push('\n');
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn byte_factory() -> GrammarFactory {
        let mut vocab: Vec<Vec<u8>> = (0u8..=254u8).map(|b| vec![b]).collect();
        vocab.push(b"<eos>".to_vec());
        let eos_id = (vocab.len() - 1) as i32;
        GrammarFactory::new(Arc::new(vocab), vec![eos_id]).unwrap()
    }

    fn mask_allows(mask: &TokenBitmaskRef, token: i32) -> bool {
        let idx = token as usize;
        mask.words
            .get(idx / 32)
            .is_some_and(|w| (w & (1u32 << (idx % 32))) != 0)
    }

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
                999
            })
            .unwrap();
        assert!(hit2);
        assert_eq!(h2.hit_count, 1);
        assert_eq!(compiles, 1);
    }

    #[test]
    fn enforces_nested_meeting_notes_schema_arrays_enums_and_integers() {
        let factory = byte_factory();
        let schema = serde_json::json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["actions"],
            "properties": {
                "actions": {
                    "type": "array",
                    "maxItems": 2,
                    "items": {
                        "type": "object",
                        "additionalProperties": false,
                        "required": ["owner", "basis", "importance"],
                        "properties": {
                            "owner": {"type": "string", "enum": ["Stevan Bogosavljević", "unknown"]},
                            "basis": {"type": "string", "enum": ["commitment", "request"]},
                            "importance": {"type": "integer", "enum": [1, 2, 3, 4, 5]}
                        }
                    }
                }
            }
        });
        let spec = GrammarSpec {
            kind: GrammarKind::JsonSchema,
            payload: Some(schema.to_string()),
        };
        let mut matcher = GrammarMatcher::from_spec(&factory, &spec).unwrap().unwrap();
        let valid_json =
            r#"{"actions":[{"owner":"Stevan Bogosavljević","basis":"commitment","importance":5}]}"#;
        for &byte in valid_json.as_bytes() {
            let mask = matcher.build_bitmask().unwrap();
            assert!(
                mask_allows(&mask, i32::from(byte)),
                "expected byte 0x{byte:02X} ({:?}) to be allowed",
                byte as char
            );
            matcher.consume_token(i32::from(byte), &[byte]).unwrap();
        }
        let end_mask = matcher.build_bitmask().unwrap();
        assert!(mask_allows(&end_mask, 255));

        let mut bad_matcher = GrammarMatcher::from_spec(&factory, &spec).unwrap().unwrap();
        let prefix =
            r#"{"actions":[{"owner":"Stevan Bogosavljević","basis":"commitment","importance":"#;
        for &byte in prefix.as_bytes() {
            let _ = bad_matcher.build_bitmask().unwrap();
            bad_matcher.consume_token(i32::from(byte), &[byte]).unwrap();
        }
        let imp_mask = bad_matcher.build_bitmask().unwrap();
        assert!(mask_allows(&imp_mask, i32::from(b'5')));
        assert!(!mask_allows(&imp_mask, i32::from(b'9')));
    }

    #[test]
    fn allows_non_ascii_serbian_enum_and_split_utf8_bytes_without_failing_open() {
        let factory = byte_factory();
        let schema = serde_json::json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["status"],
            "properties": {
                "status": {"type": "string", "enum": ["završeno", "otvoreno"]}
            }
        });
        let spec = GrammarSpec {
            kind: GrammarKind::JsonSchema,
            payload: Some(schema.to_string()),
        };
        let mut matcher = GrammarMatcher::from_spec(&factory, &spec).unwrap().unwrap();
        let prefix = r#"{"status":"zavr"#;
        for &b in prefix.as_bytes() {
            let _ = matcher.build_bitmask().unwrap();
            matcher.consume_token(i32::from(b), &[b]).unwrap();
        }
        let mask = matcher.build_bitmask().unwrap();
        assert!(mask_allows(&mask, 0xC5));
        assert!(!mask_allows(&mask, i32::from(b'x')));
        matcher.consume_token(0xC5, &[0xC5]).unwrap();
        let mask2 = matcher.build_bitmask().unwrap();
        assert!(mask_allows(&mask2, 0xA1));
        assert!(!mask_allows(&mask2, i32::from(b's')));
    }

    #[test]
    fn token_heal_prefix_works_on_utf8_bytes_and_errors_when_unmatchable() {
        let vocab = vec![
            b"<eos>".to_vec(),
            " завр".as_bytes().to_vec(),
            " завршено".as_bytes().to_vec(),
            b" other".to_vec(),
        ];
        let factory = GrammarFactory::new(Arc::new(vocab), vec![0]).unwrap();
        let spec = GrammarSpec {
            kind: GrammarKind::TokenHealPrefix,
            payload: Some(" заврш".into()),
        };
        let mut matcher = GrammarMatcher::from_spec(&factory, &spec).unwrap().unwrap();
        let mask = matcher.build_bitmask().unwrap();
        assert!(!mask_allows(&mask, 0));
        assert!(mask_allows(&mask, 1));
        assert!(mask_allows(&mask, 2));
        assert!(!mask_allows(&mask, 3));

        let unmatchable = GrammarSpec {
            kind: GrammarKind::TokenHealPrefix,
            payload: Some("zzz".into()),
        };
        let mut failing = GrammarMatcher::from_spec(&factory, &unmatchable)
            .unwrap()
            .unwrap();
        assert!(failing.build_bitmask().is_err());
    }

    #[test]
    fn supports_lark_grammars_directly() {
        let factory = byte_factory();
        let spec = GrammarSpec {
            kind: GrammarKind::Lark,
            payload: Some("start: \"yes\" | \"no\"".into()),
        };
        let mut matcher = GrammarMatcher::from_spec(&factory, &spec).unwrap().unwrap();
        let mask = matcher.build_bitmask().unwrap();
        assert!(mask_allows(&mask, i32::from(b'y')));
        assert!(mask_allows(&mask, i32::from(b'n')));
        assert!(!mask_allows(&mask, i32::from(b'a')));
    }

    #[test]
    fn translates_gbnf_rules_to_lark_for_llguidance() {
        let factory = byte_factory();
        let spec = GrammarSpec {
            kind: GrammarKind::Lark,
            payload: Some("root ::= \"a\" | \"b\"".into()),
        };
        let mut matcher = GrammarMatcher::from_spec(&factory, &spec).unwrap().unwrap();
        let mask = matcher.build_bitmask().unwrap();
        assert!(mask_allows(&mask, i32::from(b'a')));
        assert!(mask_allows(&mask, i32::from(b'b')));
        assert!(!mask_allows(&mask, i32::from(b'c')));

        let multi = GrammarSpec {
            kind: GrammarKind::Lark,
            payload: Some(
                "# comment\nroot ::= item-list\nitem-list ::= [a-z]+ (\",\" [a-z]+)*\n".into(),
            ),
        };
        let mut m2 = GrammarMatcher::from_spec(&factory, &multi)
            .unwrap()
            .unwrap();
        let mask2 = m2.build_bitmask().unwrap();
        assert!(mask_allows(&mask2, i32::from(b'a')));
        assert!(!mask_allows(&mask2, i32::from(b'1')));
        m2.consume_token(i32::from(b'a'), b"a").unwrap();
        let mask3 = m2.build_bitmask().unwrap();
        assert!(mask_allows(&mask3, i32::from(b',')));
        assert!(mask_allows(&mask3, i32::from(b'z')));
        assert!(mask_allows(&mask3, factory.eog_tokens()[0]));

        let lark_regex = GrammarSpec {
            kind: GrammarKind::Lark,
            payload: Some("start: /::=/".into()),
        };
        let mut m3 = GrammarMatcher::from_spec(&factory, &lark_regex)
            .unwrap()
            .unwrap();
        let mask_r = m3.build_bitmask().unwrap();
        assert!(mask_allows(&mask_r, i32::from(b':')));
        assert!(!mask_allows(&mask_r, i32::from(b'a')));

        let case_collision = GrammarSpec {
            kind: GrammarKind::Lark,
            payload: Some("root ::= A a\nA ::= \"x\"\na ::= \"y\"\n".into()),
        };
        let mut m4 = GrammarMatcher::from_spec(&factory, &case_collision)
            .unwrap()
            .unwrap();
        let mask_c1 = m4.build_bitmask().unwrap();
        assert!(mask_allows(&mask_c1, i32::from(b'x')));
        assert!(!mask_allows(&mask_c1, i32::from(b'y')));
        m4.consume_token(i32::from(b'x'), b"x").unwrap();
        let mask_c2 = m4.build_bitmask().unwrap();
        assert!(mask_allows(&mask_c2, i32::from(b'y')));

        let unicode_gbnf = GrammarSpec {
            kind: GrammarKind::Lark,
            payload: Some("root ::= \"\\U0001F600\" | \"x\"".into()),
        };
        let mut m5 = GrammarMatcher::from_spec(&factory, &unicode_gbnf)
            .unwrap()
            .unwrap();
        let mask_u = m5.build_bitmask().unwrap();
        assert!(mask_allows(&mask_u, 0xF0));
        assert!(mask_allows(&mask_u, i32::from(b'x')));
        assert!(!mask_allows(&mask_u, i32::from(b'z')));
    }

    #[test]
    fn gbnf_to_lark_handles_many_case_collisions_and_taken_suffixes() {
        let mut gbnf = String::from("root ::= abcdefghij\nabcdefghij_2 ::= \"taken\"\n");
        let base = b"abcdefghij";
        for bits in 0usize..1024 {
            let mut variant = String::with_capacity(base.len());
            for (idx, ch) in base.iter().enumerate() {
                let c = if (bits >> idx) & 1 == 1 {
                    ch.to_ascii_uppercase()
                } else {
                    *ch
                };
                variant.push(c as char);
            }
            gbnf.push_str(&variant);
            gbnf.push_str(" ::= \"x\"\n");
        }
        let lark = gbnf_to_lark(&gbnf).unwrap();
        let defined: HashSet<&str> = lark
            .lines()
            .filter_map(|line| line.split(':').next())
            .collect();
        assert_eq!(defined.len(), 1026);
        assert!(defined.contains("start"));
        assert!(defined.contains("abcdefghij"));
        assert!(defined.contains("abcdefghij_2"));
        assert!(defined.contains("abcdefghij_1025"));
    }

    #[test]
    fn speculative_bitmasks_truncate_on_invalid_proposal_and_roll_back_cleanly() {
        let factory = byte_factory();
        let schema = serde_json::json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["ok"],
            "properties": {
                "ok": {"type": "boolean"}
            }
        });
        let spec = GrammarSpec {
            kind: GrammarKind::JsonSchema,
            payload: Some(schema.to_string()),
        };
        let mut matcher = GrammarMatcher::from_spec(&factory, &spec).unwrap().unwrap();
        let base_mask = matcher.build_bitmask().unwrap();

        let full_json: Vec<i32> = br#"{"ok":true}"#.iter().map(|&b| i32::from(b)).collect();
        let (accepted_all, masks_all) = matcher.speculative_bitmasks(&full_json).unwrap();
        assert_eq!(accepted_all, full_json);
        assert_eq!(masks_all.len(), full_json.len() + 1);
        assert!(mask_allows(masks_all.last().unwrap(), 255));
        assert!(!matcher.is_finished());
        assert_eq!(matcher.build_bitmask().unwrap(), base_mask);

        let with_bad: Vec<i32> = br#"{"ok":X}"#.iter().map(|&b| i32::from(b)).collect();
        let (accepted_prefix, masks_prefix) = matcher.speculative_bitmasks(&with_bad).unwrap();
        let expected_prefix: Vec<i32> = br#"{"ok":"#.iter().map(|&b| i32::from(b)).collect();
        assert_eq!(accepted_prefix, expected_prefix);
        assert_eq!(masks_prefix.len(), expected_prefix.len() + 1);
        assert!(mask_allows(masks_prefix.last().unwrap(), i32::from(b't')));
        assert!(!mask_allows(masks_prefix.last().unwrap(), i32::from(b'X')));
        assert_eq!(matcher.build_bitmask().unwrap(), base_mask);

        for &tok in &full_json {
            let m = matcher.build_bitmask().unwrap();
            assert!(mask_allows(&m, tok));
            matcher.consume_token(tok, &[tok as u8]).unwrap();
        }
        assert!(mask_allows(&matcher.build_bitmask().unwrap(), 255));
    }

    #[test]
    fn speculative_bitmasks_restore_token_heal_prefix_state() {
        let vocab = vec![
            b"<eos>".to_vec(),
            b"he".to_vec(),
            b"llo".to_vec(),
            b"!".to_vec(),
            b"zzz".to_vec(),
        ];
        let factory = GrammarFactory::new(Arc::new(vocab), vec![0]).unwrap();
        let spec = GrammarSpec {
            kind: GrammarKind::TokenHealPrefix,
            payload: Some("hello".into()),
        };
        let mut matcher = GrammarMatcher::from_spec(&factory, &spec).unwrap().unwrap();
        let base_mask = matcher.build_bitmask().unwrap();
        let (accepted, masks) = matcher.speculative_bitmasks(&[1, 2, 3, 0]).unwrap();
        assert_eq!(accepted, vec![1, 2, 3]);
        assert_eq!(masks.len(), 4);
        assert!(mask_allows(&masks[0], 1));
        assert!(mask_allows(&masks[1], 2));
        assert!(mask_allows(&masks[2], 3));
        assert!(mask_allows(&masks[3], 4));
        assert_eq!(matcher.build_bitmask().unwrap(), base_mask);
    }

    #[test]
    fn speculative_bitmasks_handle_lark_max_tokens_without_rollback_failure() {
        let factory = byte_factory();
        let spec = GrammarSpec {
            kind: GrammarKind::Lark,
            payload: Some("start: num\nnum[max_tokens=5]: /[0-9]+/".into()),
        };
        let mut matcher = GrammarMatcher::from_spec(&factory, &spec).unwrap().unwrap();
        let base_mask = matcher.build_bitmask().unwrap();

        let digits: Vec<i32> = b"12345".iter().map(|&b| i32::from(b)).collect();
        let (accepted, masks) = matcher.speculative_bitmasks(&digits).unwrap();
        assert_eq!(accepted, digits);
        assert_eq!(masks.len(), digits.len() + 1);
        assert!(!matcher.is_finished());
        assert_eq!(matcher.build_bitmask().unwrap(), base_mask);

        for &tok in &digits {
            let m = matcher.build_bitmask().unwrap();
            assert!(mask_allows(&m, tok));
            matcher.consume_token(tok, &[tok as u8]).unwrap();
        }
        assert!(mask_allows(&matcher.build_bitmask().unwrap(), 255));
    }

    #[test]
    fn token_heal_prefix_uses_bucket_index_without_initializing_llguidance() {
        let mut vocab = vec![
            b"<eos>".to_vec(),
            Vec::new(),
            b"he".to_vec(),
            b"hello".to_vec(),
            b"help".to_vec(),
            b"world".to_vec(),
            "школа".as_bytes().to_vec(),
            "ш".as_bytes().to_vec(),
        ];
        for i in 0..2_000u32 {
            vocab.push(format!("z{i}").into_bytes());
        }
        let factory = GrammarFactory::new(Arc::new(vocab), vec![0]).unwrap();
        assert!(!factory.is_llg_initialized());

        let spec = GrammarSpec {
            kind: GrammarKind::TokenHealPrefix,
            payload: Some("hel".into()),
        };
        let mut matcher = GrammarMatcher::from_spec(&factory, &spec).unwrap().unwrap();
        let mask = matcher.build_bitmask().unwrap();
        assert!(!factory.is_llg_initialized());
        assert!(!mask_allows(&mask, 0));
        assert!(!mask_allows(&mask, 1));
        assert!(mask_allows(&mask, 2));
        assert!(mask_allows(&mask, 3));
        assert!(mask_allows(&mask, 4));
        assert!(!mask_allows(&mask, 5));
        assert!(!mask_allows(&mask, 8));

        let utf8_spec = GrammarSpec {
            kind: GrammarKind::TokenHealPrefix,
            payload: Some("шк".into()),
        };
        let mut utf8_matcher = GrammarMatcher::from_spec(&factory, &utf8_spec)
            .unwrap()
            .unwrap();
        let utf8_mask = utf8_matcher.build_bitmask().unwrap();
        assert!(!factory.is_llg_initialized());
        assert!(mask_allows(&utf8_mask, 6));
        assert!(mask_allows(&utf8_mask, 7));
        assert!(!mask_allows(&utf8_mask, 2));

        let schema_spec = GrammarSpec {
            kind: GrammarKind::JsonSchema,
            payload: Some(r#"{"type":"object"}"#.into()),
        };
        let _ = GrammarMatcher::from_spec(&factory, &schema_spec).unwrap();
        assert!(factory.is_llg_initialized());
    }
}
