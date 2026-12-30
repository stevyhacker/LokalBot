use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;
use std::sync::Arc;

use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};

use super::catalog::{DETECTOR, LANGUAGES, PACKS, VAD};
use super::{CancelToken, Result, SyncError, acquire, check};

const DETECTOR_CODE: &str = "auto";
const REVISION: &str = "0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239";

pub(super) struct Asset<'a> {
    pub(super) name: &'static str,
    pub(super) bytes: u64,
    pub(super) digest: &'a str,
    pub(super) compressed_bytes: u64,
    pub(super) compressed_digest: &'a str,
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

impl Asset<'_> {
    fn present(&self, dir: &Path) -> bool {
        dir.join(self.name)
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() == self.bytes)
    }

    pub(super) fn verified(&self, dir: &Path) -> bool {
        matches(&dir.join(self.name), self.bytes, self.digest)
    }

    fn remove(&self, dir: &Path) -> Result<()> {
        for suffix in ["", ".partial"] {
            if let Err(e) = fs::remove_file(dir.join(format!("{}{suffix}", self.name)))
                && e.kind() != io::ErrorKind::NotFound
            {
                return Err(e.into());
            }
        }
        Ok(())
    }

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

pub(super) struct Pack {
    pub(super) codes: &'static [&'static str],
    pub(super) model: Asset<'static>,
}

pub(super) fn decoder(language: &str) -> &str {
    if language == "cnr" { "bs" } else { language }
}

pub(super) fn select(dir: &Path, language: &str) -> Result<&'static Pack> {
    let mut options = PACKS
        .iter()
        .filter(|pack| pack.codes.contains(&decoder(language)));
    let preferred = options
        .next()
        .ok_or_else(|| SyncError::invalid("Unsupported language"))?;
    if preferred.model.present(dir) {
        return Ok(preferred);
    }
    Ok(options
        .find(|pack| pack.model.present(dir))
        .unwrap_or(preferred))
}

fn requested(dir: &Path, code: &str) -> Result<&'static Pack> {
    if code == DETECTOR_CODE {
        Ok(&DETECTOR)
    } else {
        select(dir, code)
    }
}

impl Pack {
    fn missing(&self, dir: &Path) -> Vec<&Asset<'static>> {
        [&self.model, &VAD]
            .into_iter()
            .filter(|asset| !asset.verified(dir))
            .collect()
    }

    pub(super) fn load(&self, dir: &Path) -> Result<super::Models> {
        if !self.missing(dir).is_empty() {
            return Err(SyncError::invalid("Missing speech model"));
        }
        super::Models::load_file(dir.join(self.model.name), dir.join(VAD.name))
            .map_err(SyncError::invalid)
    }
}

#[derive(uniffi::Record)]
pub struct PhoneSpeechLanguage {
    pub code: String,
    pub name: String,
    pub english: String,
    pub downloaded: bool,
}

#[derive(uniffi::Record)]
pub struct PhoneSpeechSetup {
    pub languages: Vec<PhoneSpeechLanguage>,
    pub detector: PhonePackStatus,
    pub pack: Option<PhonePackStatus>,
}

#[derive(uniffi::Record)]
pub struct PhonePackStatus {
    pub code: String,
    pub contents: Vec<String>,
    pub sources: Vec<PhonePackSource>,
    pub download_mib: u64,
    pub removable: bool,
}

#[derive(uniffi::Record)]
pub struct PhonePackSource {
    pub url: String,
    pub bytes: u64,
}

#[uniffi::export]
pub fn default_phone_language(locale: String) -> String {
    let normalized = locale.replace('_', "-").to_lowercase();
    let parts: Vec<_> = normalized.split('-').collect();
    let base = parts[0];
    let code = match base {
        "sr" if parts.contains(&"latn") => "sr_latn",
        "zh" if parts.contains(&"hant")
            || !parts.contains(&"hans")
                && parts.iter().any(|p| matches!(*p, "tw" | "hk" | "mo")) =>
        {
            "zh-Hant"
        }
        "zh" => "zh-Hans",
        "uz" if parts.contains(&"cyrl") => "uz-Cyrl",
        "uz" => "uz-Latn",
        "nb" | "no" => "no-Bokmål",
        "nn" => "no-Nynorsk",
        "ckb" => "ku-Sorani",
        "kmr" | "ku" => "ku-Kurmanji",
        "iw" => "he",
        "in" => "id",
        _ => LANGUAGES
            .iter()
            .find(|(code, _, _)| code.eq_ignore_ascii_case(&normalized))
            .or_else(|| LANGUAGES.iter().find(|(code, _, _)| *code == base))
            .map_or("en", |(code, _, _)| *code),
    };
    code.to_owned()
}

pub(super) fn status(dir: &Path, pack: &Pack, code: &str, vad_ready: bool) -> PhonePackStatus {
    let mut contents = Vec::new();
    for &(language, name, _) in LANGUAGES {
        if pack.codes.contains(&decoder(language)) {
            let label = name.split(" (").next().unwrap_or(name).to_owned();
            if !contents.contains(&label) {
                contents.push(label);
            }
        }
    }
    let sources: Vec<_> = [&pack.model, &VAD]
        .into_iter()
        .zip([pack.model.verified(dir), vad_ready])
        .filter(|(_, ready)| !ready)
        .map(|(model, _)| PhonePackSource {
            url: format!(
                "https://huggingface.co/TelegramMessenger/TinyASR/resolve/{REVISION}/models/{}.gz",
                model.name
            ),
            bytes: model.compressed_bytes,
        })
        .collect();
    let bytes = sources.iter().map(|source| source.bytes).sum::<u64>();
    PhonePackStatus {
        code: code.into(),
        contents,
        sources,
        download_mib: bytes.div_ceil(1_048_576),
        removable: dir.join(pack.model.name).is_file()
            || (code != DETECTOR_CODE && dir.join(VAD.name).is_file() && !has_models(dir)),
    }
}

#[uniffi::export]
pub fn phone_speech_setup(
    directory: String,
    language: String,
    detect_recording: Option<String>,
    cancel: Arc<CancelToken>,
) -> Result<PhoneSpeechSetup> {
    check(Some(&cancel))?;
    let dir = Path::new(&directory);
    let _guard = detect_recording.as_ref().map(|_| acquire()).transpose()?;
    let vad_ready = VAD.verified(dir);
    let detector = status(dir, &DETECTOR, DETECTOR_CODE, vad_ready);
    let code = match detect_recording {
        None => Some(language),
        Some(_) if !detector.sources.is_empty() => None,
        Some(file) => super::detect::language(dir, Path::new(&file), &language, &cancel)?,
    };
    let selected = code.as_deref().map(|code| select(dir, code)).transpose()?;
    let pack = selected
        .zip(code)
        .map(|(pack, code)| status(dir, pack, &code, vad_ready));
    let mut downloaded = std::collections::HashSet::new();
    if vad_ready {
        for candidate in PACKS {
            let ready = match (selected, &pack) {
                (Some(current), Some(status)) if current.model.name == candidate.model.name => {
                    status.sources.is_empty()
                }
                _ => candidate.model.present(dir),
            };
            if ready {
                downloaded.extend(candidate.codes.iter().copied());
            }
        }
    }
    let mut languages: Vec<_> = LANGUAGES
        .iter()
        .map(|&(code, name, english)| PhoneSpeechLanguage {
            code: code.into(),
            name: name.into(),
            english: english.into(),
            downloaded: downloaded.contains(decoder(code)),
        })
        .collect();
    languages.sort_by_key(|language| !language.downloaded);
    check(Some(&cancel))?;
    Ok(PhoneSpeechSetup {
        languages,
        detector,
        pack,
    })
}

#[uniffi::export]
pub fn install_phone_pack(
    directory: String,
    language: String,
    downloads: Vec<String>,
    cancel: Arc<CancelToken>,
) -> Result<()> {
    let _guard = acquire()?;
    check(Some(&cancel))?;
    let dir = Path::new(&directory);
    let pack = requested(dir, &language)?;
    let missing = pack.missing(dir);
    if downloads.len() != missing.len() {
        return Err(SyncError::invalid("Incomplete speech pack"));
    }
    fs::create_dir_all(dir)?;
    for (model, path) in missing.into_iter().zip(downloads) {
        model.install(dir, Path::new(&path), &cancel)?;
    }
    Ok(())
}

fn has_models(dir: &Path) -> bool {
    dir.join(DETECTOR.model.name).is_file()
        || PACKS.iter().any(|pack| dir.join(pack.model.name).is_file())
}

#[uniffi::export]
pub fn remove_phone_pack(directory: String, language: String) -> Result<()> {
    let _guard = acquire()?;
    let dir = Path::new(&directory);
    requested(dir, &language)?.model.remove(dir)?;
    if !has_models(dir) {
        VAD.remove(dir)?;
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
