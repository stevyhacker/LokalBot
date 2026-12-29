use std::collections::HashMap;

use crate::backend::{AnchorId, AnchorKey};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrefixAnchor {
    pub id: AnchorId,
    pub key: AnchorKey,
    pub token_count: u32,
    pub approx_bytes: u64,
    pub last_used_seq: u64,
}

pub struct PrefixAnchorStore {
    max_bytes: u64,
    used_bytes: u64,
    seq: u64,
    next_id: u64,
    entries: HashMap<AnchorKey, PrefixAnchor>,
}

impl PrefixAnchorStore {
    pub fn new(max_bytes: u64) -> Self {
        Self {
            max_bytes,
            used_bytes: 0,
            seq: 0,
            next_id: 1,
            entries: HashMap::new(),
        }
    }

    pub fn max_bytes(&self) -> u64 {
        self.max_bytes
    }

    pub fn used_bytes(&self) -> u64 {
        self.used_bytes
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn insert(
        &mut self,
        key: AnchorKey,
        token_count: u32,
        approx_bytes: u64,
    ) -> (AnchorId, Vec<AnchorId>) {
        let id = AnchorId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        let evicted = self.insert_with_id(id, key, token_count, approx_bytes);
        (id, evicted)
    }

    pub fn insert_with_id(
        &mut self,
        id: AnchorId,
        key: AnchorKey,
        token_count: u32,
        approx_bytes: u64,
    ) -> Vec<AnchorId> {
        let mut evicted = Vec::new();
        if let Some(previous) = self.entries.remove(&key) {
            self.used_bytes = self.used_bytes.saturating_sub(previous.approx_bytes);
            if previous.id != id {
                evicted.push(previous.id);
            }
        }
        if approx_bytes > self.max_bytes {
            evicted.push(id);
            return evicted;
        }
        while self.used_bytes.saturating_add(approx_bytes) > self.max_bytes
            && !self.entries.is_empty()
        {
            let Some(victim_key) = self
                .entries
                .values()
                .min_by_key(|a| a.last_used_seq)
                .map(|a| a.key.clone())
            else {
                break;
            };
            if let Some(removed) = self.entries.remove(&victim_key) {
                self.used_bytes = self.used_bytes.saturating_sub(removed.approx_bytes);
                evicted.push(removed.id);
            }
        }
        self.seq = self.seq.saturating_add(1);
        self.next_id = self.next_id.max(id.0.saturating_add(1));
        self.used_bytes = self.used_bytes.saturating_add(approx_bytes);
        self.entries.insert(
            key.clone(),
            PrefixAnchor {
                id,
                key,
                token_count,
                approx_bytes,
                last_used_seq: self.seq,
            },
        );
        evicted
    }

    pub fn peek(&self, key: &AnchorKey) -> Option<&PrefixAnchor> {
        self.entries.get(key)
    }

    pub fn remove(&mut self, key: &AnchorKey) -> Option<AnchorId> {
        let removed = self.entries.remove(key)?;
        self.used_bytes = self.used_bytes.saturating_sub(removed.approx_bytes);
        Some(removed.id)
    }

    pub fn lookup(&mut self, key: &AnchorKey) -> Option<&PrefixAnchor> {
        if self.entries.contains_key(key) {
            self.seq = self.seq.saturating_add(1);
            if let Some(entry) = self.entries.get_mut(key) {
                entry.last_used_seq = self.seq;
            }
        }
        self.entries.get(key)
    }

    pub fn remove_for_model(&mut self, model_hash: &str) -> Vec<AnchorId> {
        let keys: Vec<AnchorKey> = self
            .entries
            .keys()
            .filter(|k| k.model_hash == model_hash)
            .cloned()
            .collect();
        let mut removed = Vec::with_capacity(keys.len());
        for key in keys {
            if let Some(entry) = self.entries.remove(&key) {
                self.used_bytes = self.used_bytes.saturating_sub(entry.approx_bytes);
                removed.push(entry.id);
            }
        }
        removed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_snapshot_is_discarded_without_displacing_other_tasks() {
        let mut store = PrefixAnchorStore::new(100);
        let key = |name: &str| AnchorKey {
            model_hash: "model".into(),
            prefix_key: name.into(),
        };
        let (id, _) = store.insert(key("ask"), 8, 60);
        let (large, evicted) = store.insert(key("notes"), 64, 140);
        assert_eq!(evicted, vec![large]);
        assert_eq!(store.lookup(&key("ask")).unwrap().id, id);
        assert!(store.lookup(&key("notes")).is_none());
        assert_eq!(store.used_bytes(), 60);
        assert_eq!(store.insert_with_id(id, key("ask"), 64, 120), vec![id]);
        assert_eq!(store.used_bytes(), 0);
    }

    #[test]
    fn evicts_least_recently_used_prefix_anchor_when_budget_exceeded() {
        let mut store = PrefixAnchorStore::new(200);
        let k1 = AnchorKey {
            model_hash: "m1".into(),
            prefix_key: "meeting-1".into(),
        };
        let k2 = AnchorKey {
            model_hash: "m1".into(),
            prefix_key: "meeting-2".into(),
        };
        let k3 = AnchorKey {
            model_hash: "m1".into(),
            prefix_key: "meeting-3".into(),
        };
        let (id1, ev1) = store.insert(k1.clone(), 1024, 100);
        assert!(ev1.is_empty());
        let (id2, ev2) = store.insert(k2.clone(), 1024, 100);
        assert!(ev2.is_empty());
        assert_eq!(store.lookup(&k1).unwrap().id, id1);

        let (_id3, ev3) = store.insert(k3.clone(), 1024, 100);
        assert_eq!(ev3, vec![id2]);
        assert!(store.lookup(&k1).is_some());
        assert!(store.lookup(&k2).is_none());
        assert!(store.lookup(&k3).is_some());
    }
}
