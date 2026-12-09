use std::collections::HashMap;
use std::sync::Arc;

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

pub struct GrammarFactory {
    factory: Arc<ParserFactory>,
    vocab_bytes: Arc<Vec<Vec<u8>>>,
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

        let mut trie_words = Vec::with_capacity(vocab_size);
        for (idx, raw) in vocab_bytes.iter().enumerate() {
            let tok = idx as i32;
            if idx as u32 == primary_eos {
                trie_words.push(b"\xFF<eos>".to_vec());
            } else if valid_eogs.contains(&tok)
                || raw.first() == Some(&TokTrie::SPECIAL_TOKEN_MARKER)
                || raw.len() > usize::from(u16::MAX)
            {
                trie_words.push(Vec::new());
            } else {
                trie_words.push(raw.clone());
            }
        }
        let mut info = TokRxInfo::new(vocab_size as u32, primary_eos);
        if let Some(&second_eos) = valid_eogs.get(1) {
            info.tok_end_of_turn = Some(second_eos as u32);
        }
        let trie = TokTrie::from(&info, &trie_words);
        let tok_env: TokEnv = Arc::new(ApproximateTokEnv::new(trie));
        let mut factory = ParserFactory::new_simple(&tok_env)?;
        factory.quiet();
        Ok(Self {
            factory: Arc::new(factory),
            vocab_bytes,
            primary_eos,
            eog_tokens: valid_eogs,
        })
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
                let matcher = LlgMatcher::new(factory.factory.create_parser(grammar));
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
                let grammar = TopLevelGrammar::from_lark(raw.to_string());
                let matcher = LlgMatcher::new(factory.factory.create_parser(grammar));
                if let Some(err) = matcher.get_error() {
                    return Err(anyhow!("failed to compile Lark grammar: {err}"));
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
            } => {
                let vob = matcher.compute_mask_or_eos()?;
                let word_count = vocab_size.div_ceil(32);
                let mut words = vec![0u32; word_count];
                let raw_slice = vob.as_slice();
                let copy_len = words.len().min(raw_slice.len());
                words[..copy_len].copy_from_slice(&raw_slice[..copy_len]);
                let rem = *vocab_size % 32;
                if rem != 0
                    && let Some(last) = words.last_mut()
                {
                    *last &= (1u32 << rem) - 1;
                }
                let eos_allowed = vob.is_allowed(*primary_eos);
                for &eog in eog_tokens.iter() {
                    if eog >= 0 && (eog as usize) < *vocab_size {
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
                    vocab_size: *vocab_size as u32,
                    words,
                })
            }
            Self::TokenHealPrefix {
                remaining,
                vocab_bytes,
                eog_tokens,
            } => {
                let vocab_size = vocab_bytes.len();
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
                for (idx, piece) in vocab_bytes.iter().enumerate() {
                    if piece.is_empty() || eog_tokens.contains(&(idx as i32)) {
                        continue;
                    }
                    if remaining.starts_with(piece.as_slice())
                        || piece.as_slice().starts_with(remaining.as_slice())
                    {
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
        }
    }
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
}
