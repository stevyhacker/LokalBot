#[derive(Clone, Debug, Default)]
pub struct Utf8StreamDecoder {
    pending: Vec<u8>,
}

impl Utf8StreamDecoder {
    pub fn push(&mut self, bytes: &[u8]) -> String {
        if bytes.is_empty() && self.pending.is_empty() {
            return String::new();
        }
        self.pending.extend_from_slice(bytes);
        let mut out = String::new();
        loop {
            match std::str::from_utf8(&self.pending) {
                Ok(valid) => {
                    out.push_str(valid);
                    self.pending.clear();
                    break;
                }
                Err(err) => {
                    let valid_up_to = err.valid_up_to();
                    if valid_up_to > 0 {
                        if let Ok(valid) = std::str::from_utf8(&self.pending[..valid_up_to]) {
                            out.push_str(valid);
                        }
                        self.pending.drain(..valid_up_to);
                    }
                    if let Some(invalid_len) = err.error_len() {
                        out.push('\u{FFFD}');
                        let drop_len = invalid_len.min(self.pending.len());
                        self.pending.drain(..drop_len);
                    } else {
                        break;
                    }
                }
            }
        }
        out
    }

    pub fn finish(&mut self) -> String {
        if self.pending.is_empty() {
            return String::new();
        }
        let leftover = std::mem::take(&mut self.pending);
        String::from_utf8_lossy(&leftover).into_owned()
    }

    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reassembles_cyrillic_accented_latin_and_emoji_across_tokens() {
        let mut decoder = Utf8StreamDecoder::default();
        let text = "Здраво завршено 🚀!";
        let raw = text.as_bytes();
        let mut rebuilt = String::new();
        for &byte in raw {
            rebuilt.push_str(&decoder.push(&[byte]));
        }
        rebuilt.push_str(&decoder.finish());
        assert_eq!(rebuilt, text);
        assert!(!decoder.has_pending());
    }

    #[test]
    fn replaces_invalid_bytes_without_corrupting_following_utf8() {
        let mut decoder = Utf8StreamDecoder::default();
        let mut out = String::new();
        out.push_str(&decoder.push(&[0xFF, 0xC5]));
        out.push_str(&decoder.push(&[0xA1]));
        out.push_str(&decoder.finish());
        assert_eq!(out, "\u{FFFD}š");
    }

    #[test]
    fn flushes_truncated_tail_only_on_finish() {
        let mut decoder = Utf8StreamDecoder::default();
        assert_eq!(decoder.push(&[0xF0, 0x9F]), "");
        assert!(decoder.has_pending());
        assert_eq!(decoder.finish(), "\u{FFFD}");
        assert!(!decoder.has_pending());
    }
}
