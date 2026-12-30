use std::fs;
use std::path::Path;

use phone_tinyasr::lid::{Mode, Model, SAMPLE_RATE};

use super::catalog::{DETECTOR, LANGUAGES, VAD};
use super::{CancelToken, Result, SyncError, check, decode, open_recording};

const WINDOW: usize = 10 * SAMPLE_RATE as usize;
const TARGET: usize = 15 * SAMPLE_RATE as usize;
const MIN_SPEECH: usize = 3 * SAMPLE_RATE as usize / 2;
const SHORT_SPEECH: usize = 4 * SAMPLE_RATE as usize;

fn confident(samples: usize, score: f32) -> bool {
    let minimum = if samples < SHORT_SPEECH { 0.80 } else { 0.60 };
    (minimum..=1.0).contains(&score)
}

fn route(tag: &str, preferred: &str) -> Option<String> {
    let code = match tag {
        "sr" if preferred == "sr" => "sr",
        "sr" => "sr_latn",
        "zh" if preferred == "zh-Hant" => preferred,
        "zh" => "zh-Hans",
        "no" if preferred == "no-Nynorsk" => preferred,
        "no" => "no-Bokmål",
        "uz" if matches!(preferred, "uz-Cyrl" | "uz-Latin-Russian") => preferred,
        "uz" => "uz-Latn",
        "hi" | "mr" | "ja" | "ar" if preferred.split('-').next() == Some(tag) => preferred,
        _ => tag,
    };
    LANGUAGES
        .iter()
        .find(|(candidate, _, _)| *candidate == code)
        .map(|(code, _, _)| (*code).into())
}

fn collect(model: &Model, window: &[f32], speech: &mut Vec<f32>) {
    if let Some(ranges) = model.speech_ranges(window) {
        for (start, end) in ranges {
            let count = (end - start).min(TARGET - speech.len());
            speech.extend_from_slice(&window[start..start + count]);
            if speech.len() == TARGET {
                break;
            }
        }
    }
}

pub(super) fn load(dir: &Path) -> Result<Model> {
    let mut model = Model::from_file(dir.join(DETECTOR.model.name)).map_err(SyncError::invalid)?;
    model
        .set_vad(&fs::read(dir.join(VAD.name))?)
        .map_err(SyncError::invalid)?;
    model.set_threads(2);
    Ok(model)
}

pub(super) fn identify(
    model: &Model,
    speech: &[f32],
    preferred: &str,
    cancel: &CancelToken,
) -> Result<Option<String>> {
    if speech.len() < MIN_SPEECH {
        return Ok(None);
    }
    check(Some(cancel))?;
    let probabilities = model.predict_parallel(speech, Mode::Fast);
    check(Some(cancel))?;
    Ok(model
        .top(&probabilities, 1)
        .first()
        .filter(|&&(_, score)| confident(speech.len(), score))
        .and_then(|&(tag, _)| route(tag, preferred)))
}

pub(super) fn language(
    dir: &Path,
    recording: &Path,
    preferred: &str,
    cancel: &CancelToken,
) -> Result<Option<String>> {
    check(Some(cancel))?;
    let file = open_recording(recording)?;
    let model = load(dir)?;
    let mut window = Vec::with_capacity(WINDOW);
    let mut speech = Vec::with_capacity(TARGET);
    for block in decode(file, cancel)? {
        window.extend(block?);
        if window.len() >= WINDOW {
            collect(&model, &window, &mut speech);
            window.clear();
            if speech.len() == TARGET {
                break;
            }
        }
    }
    if !window.is_empty() {
        collect(&model, &window, &mut speech);
    }
    identify(&model, &speech, preferred, cancel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_compatible_script_choices_without_confusing_languages() {
        for (tag, preference, code) in [
            ("sr", "en", "sr_latn"),
            ("sr", "sr", "sr"),
            ("bs", "cnr", "bs"),
            ("zh", "zh-Hant", "zh-Hant"),
            ("zh", "yue", "zh-Hans"),
            ("uz", "uz-Cyrl", "uz-Cyrl"),
            ("no", "no-Nynorsk", "no-Nynorsk"),
            ("no", "en", "no-Bokmål"),
            ("ja", "ja-Hira", "ja-Hira"),
            ("ar", "ar-EG", "ar-EG"),
            ("ku-Sorani", "ku-Kurmanji", "ku-Sorani"),
            ("es", "en", "es"),
        ] {
            assert_eq!(route(tag, preference).as_deref(), Some(code));
        }
    }

    #[test]
    #[ignore = "Requires the pinned TinyLID model"]
    fn every_supported_detector_label_maps_to_a_pack() {
        use std::io::Read;

        let fixture =
            std::path::PathBuf::from(std::env::var_os("LOKALBOT_PHONE_ASR_FIXTURES").unwrap());
        let input = fs::File::open(fixture.join("tinylid.bin.gz")).unwrap();
        let mut bytes = Vec::new();
        flate2::read::GzDecoder::new(input)
            .read_to_end(&mut bytes)
            .unwrap();
        let model = Model::from_bytes(&bytes).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut unsupported = Vec::new();
        let mut codes = std::collections::HashSet::new();
        for tag in model.languages() {
            if let Some(code) = route(tag, "en") {
                super::super::pack::select(dir.path(), &code).unwrap();
                assert!(codes.insert(code), "{tag}");
            } else {
                unsupported.push(tag.as_str());
            }
        }
        unsupported.sort_unstable();
        assert_eq!(unsupported, ["ca", "ne", "other", "sw", "tl"]);
        assert_eq!(codes.len(), 74);
    }

    #[test]
    fn brief_speech_needs_a_stronger_prediction() {
        for score in [f32::NAN, 0.0, 0.49, 0.59, 1.01] {
            assert!(!confident(TARGET, score));
        }
        assert!(!confident(MIN_SPEECH, 0.71));
        assert!(!confident(SHORT_SPEECH - 1, 0.79));
        assert!(confident(MIN_SPEECH, 0.8));
        assert!(confident(SHORT_SPEECH, 0.60));
    }

    #[test]
    fn an_unsupported_result_cannot_choose_a_pack() {
        for tag in ["other", "nospeech", "ca", "ne", "tl", "sw", "unknown"] {
            assert_eq!(route(tag, "en"), None);
        }
    }
}
