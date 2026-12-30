use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

use super::{CancelToken, Result, SyncError, acquire, check};
use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use std::sync::Arc;

const REVISION: &str = "0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239";
pub(super) const MODELS: [Asset<'static>; 2] = [
    Asset {
        name: "bg-sr-hr-bs-sl-mk.tzf",
        bytes: 41_178_617,
        digest: "e368b3d48c6cf6d33f7b601eda3eed32c29240ac84ee03950daedcc41e4f9eb3",
        compressed_bytes: 36_792_910,
        compressed_digest: "5a0818f88129b4ca15a6e5684901329a056661d9b8b8025d69ac8bb242d9d189",
    },
    Asset {
        name: "silero_vad.onnx",
        bytes: 2_204_103,
        digest: "f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31",
        compressed_bytes: 1_936_861,
        compressed_digest: "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13",
    },
];

pub(super) struct Asset<'a> {
    pub(super) name: &'static str,
    bytes: u64,
    digest: &'a str,
    compressed_bytes: u64,
    compressed_digest: &'a str,
}

fn matches(path: &Path, size: u64, expected: &str) -> bool {
    let Ok(file) = File::open(path) else {
        return false;
    };
    if file.metadata().map(|m| m.len()).ok() != Some(size) {
        return false;
    }
    let mut hash = Sha256::new();
    std::io::copy(&mut file.take(size + 1), &mut hash).ok() == Some(size)
        && format!("{:x}", hash.finalize()) == expected
}

pub(super) fn ready(dir: &Path) -> bool {
    MODELS
        .iter()
        .all(|m| matches(&dir.join(m.name), m.bytes, m.digest))
}

impl Asset<'_> {
    fn install(&self, dir: &Path, compressed: &Path, cancel: &CancelToken) -> Result<()> {
        check(Some(cancel))?;
        if !matches(compressed, self.compressed_bytes, self.compressed_digest) {
            return Err(SyncError::invalid("Invalid pack digest"));
        }
        let partial = dir.join(format!("{}.partial", self.name));
        let result = (|| {
            check(Some(cancel))?;
            let mut decoded = GzDecoder::new(File::open(compressed)?).take(self.bytes + 1);
            if io::copy(&mut decoded, &mut File::create(&partial)?)? != self.bytes
                || !matches(&partial, self.bytes, self.digest)
            {
                return Err(SyncError::invalid("Invalid unpacked model"));
            }
            check(Some(cancel))?;
            fs::rename(&partial, dir.join(self.name))?;
            Ok(())
        })();
        let _ = fs::remove_file(partial);
        result
    }
}

#[derive(uniffi::Record)]
pub struct PhonePackSource {
    pub url: String,
    pub bytes: u64,
}

#[uniffi::export]
pub fn phone_pack_sources() -> Vec<PhonePackSource> {
    MODELS
        .iter()
        .map(|model| PhonePackSource {
            url: format!(
                "https://huggingface.co/TelegramMessenger/TinyASR/resolve/{REVISION}/models/{}.gz",
                model.name
            ),
            bytes: model.compressed_bytes,
        })
        .collect()
}

#[uniffi::export]
pub fn phone_pack_ready(directory: String) -> bool {
    ready(Path::new(&directory))
}

#[uniffi::export]
pub fn install_phone_pack(
    directory: String,
    downloads: Vec<String>,
    cancel: Arc<CancelToken>,
) -> Result<()> {
    let _guard = acquire()?;
    if downloads.len() != MODELS.len() {
        return Err(SyncError::invalid("Incomplete speech pack"));
    }
    let dir = Path::new(&directory);
    fs::create_dir_all(dir)?;
    for (model, path) in MODELS.iter().zip(downloads) {
        model.install(dir, Path::new(&path), &cancel)?;
    }
    Ok(())
}

#[uniffi::export]
pub fn remove_phone_pack(directory: String) -> Result<()> {
    let _guard = acquire()?;
    for model in MODELS {
        for suffix in ["", ".partial"] {
            let path = Path::new(&directory).join(format!("{}{suffix}", model.name));
            if let Err(e) = fs::remove_file(path)
                && e.kind() != io::ErrorKind::NotFound
            {
                return Err(e.into());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::GzEncoder};
    use std::io::Write;

    #[test]
    fn verifies_both_digests_and_preserves_the_last_good_file() {
        let dir = tempfile::tempdir().unwrap();
        let compressed = dir.path().join("model.gz");
        let output = dir.path().join("model");
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(b"verified").unwrap();
        let bytes = encoder.finish().unwrap();
        let digest = hex::encode(Sha256::digest(&bytes));
        let model = Asset {
            name: "model",
            bytes: 8,
            digest: "1c34f88707b55e6104c4eb20e71ffa3d33e414b71ef689a15fad0640d0ac58cb",
            compressed_bytes: bytes.len() as u64,
            compressed_digest: &digest,
        };
        fs::write(&compressed, &bytes).unwrap();
        let token = CancelToken::new();
        model.install(dir.path(), &compressed, &token).unwrap();
        fs::write(&compressed, vec![0; bytes.len()]).unwrap();
        assert!(model.install(dir.path(), &compressed, &token).is_err());
        fs::write(&compressed, &bytes).unwrap();
        let wrong = Asset {
            digest: "wrong",
            ..model
        };
        assert!(wrong.install(dir.path(), &compressed, &token).is_err());
        assert_eq!(fs::read(output).unwrap(), b"verified");
        assert!(!dir.path().join("model.partial").exists());
    }
}
