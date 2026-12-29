#![allow(clippy::missing_safety_doc)]

use std::ffi::{CStr, CString, c_char, c_int};
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::ptr;
use std::sync::Mutex;

use flate2::read::GzDecoder;
use serde::Serialize;
use tinyasr::{Models, Transcription, Word};

pub struct LbTinyAsrModel {
    inner: Mutex<Models>,
}

pub struct LbTinyAsrLid {
    inner: Mutex<tinyasr::lid::Model>,
}

#[derive(Serialize)]
struct LidResponse {
    language: Option<String>,
    probability: f32,
}

#[derive(Serialize)]
struct TranscribeWord {
    text: String,
    start: f32,
    end: f32,
    join: bool,
}

#[derive(Serialize)]
struct TranscribeResponse {
    text: String,
    words: Vec<TranscribeWord>,
}

fn ffi_catch<T>(fallback: T, f: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(fallback)
}

fn c_str_opt(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .ok()
        .map(ToOwned::to_owned)
}

fn write_c_string(out: *mut *mut c_char, text: &str) -> bool {
    if out.is_null() {
        return false;
    }
    let sanitized = text.replace('\0', " ");
    let Ok(c_str) = CString::new(sanitized) else {
        return false;
    };
    unsafe { *out = c_str.into_raw() };
    true
}

fn write_error(error_out: *mut *mut c_char, message: &str) {
    let _ = write_c_string(error_out, message);
}

fn samples_slice<'a>(samples: *const f32, sample_count: usize) -> Option<&'a [f32]> {
    if sample_count == 0 {
        return Some(&[]);
    }
    if samples.is_null() || sample_count > (isize::MAX as usize) / std::mem::size_of::<f32>() {
        return None;
    }
    Some(unsafe { std::slice::from_raw_parts(samples, sample_count) })
}

fn parse_candidates(csv: &str) -> Vec<String> {
    csv.split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

pub fn words_to_text(words: &[Word]) -> String {
    let mut text = String::new();
    for word in words {
        if !text.is_empty() && !word.join && !word.text.starts_with('\n') && !text.ends_with('\n') {
            text.push(' ');
        }
        text.push_str(&word.text);
    }
    text
}

pub fn gunzip_file(src: &Path, dst: &Path) -> io::Result<()> {
    let parent = dst.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let input = File::open(src)?;
    let mut decoder = GzDecoder::new(BufReader::new(input));
    let stem = dst
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("tinyasr");
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = parent.join(format!(".{stem}.gunzip-{pid}-{nanos}.tmp"));
    let result = (|| -> io::Result<()> {
        let out_file = File::create(&tmp)?;
        let mut writer = BufWriter::new(out_file);
        io::copy(&mut decoder, &mut writer)?;
        writer.flush()?;
        writer
            .into_inner()
            .map_err(|err| err.into_error())?
            .sync_all()?;
        Ok(())
    })();
    if let Err(err) = result {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp, dst) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

#[unsafe(no_mangle)]
pub extern "C" fn lb_tinyasr_version() -> c_int {
    ffi_catch(0, || tinyasr::version() as c_int)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lb_tinyasr_model_load(
    tzf_path: *const c_char,
    vad_path: *const c_char,
    threads: c_int,
    error_out: *mut *mut c_char,
) -> *mut LbTinyAsrModel {
    ffi_catch(ptr::null_mut(), || {
        let Some(tzf) = c_str_opt(tzf_path) else {
            write_error(error_out, "invalid tzf_path");
            return ptr::null_mut();
        };
        let Some(vad) = c_str_opt(vad_path) else {
            write_error(error_out, "invalid vad_path");
            return ptr::null_mut();
        };
        match Models::load_file(Path::new(&tzf), Path::new(&vad)) {
            Ok(mut models) => {
                let n = if threads <= 0 {
                    4
                } else {
                    (threads as usize).clamp(1, 8)
                };
                models.set_threads(n);
                Box::into_raw(Box::new(LbTinyAsrModel {
                    inner: Mutex::new(models),
                }))
            }
            Err(err) => {
                write_error(error_out, err);
                ptr::null_mut()
            }
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lb_tinyasr_model_free(model: *mut LbTinyAsrModel) {
    ffi_catch((), || {
        if !model.is_null() {
            unsafe { drop(Box::from_raw(model)) };
        }
    });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lb_tinyasr_lid_load(
    lid_path: *const c_char,
    vad_path: *const c_char,
    threads: c_int,
    error_out: *mut *mut c_char,
) -> *mut LbTinyAsrLid {
    ffi_catch(ptr::null_mut(), || {
        let Some(lid_str) = c_str_opt(lid_path) else {
            write_error(error_out, "invalid lid_path");
            return ptr::null_mut();
        };
        let Some(vad_str) = c_str_opt(vad_path) else {
            write_error(error_out, "invalid vad_path");
            return ptr::null_mut();
        };
        let vad_bytes = match fs::read(Path::new(&vad_str)) {
            Ok(bytes) => bytes,
            Err(err) => {
                write_error(error_out, &format!("could not read vad: {err}"));
                return ptr::null_mut();
            }
        };
        let mut model = match tinyasr::lid::Model::from_file(Path::new(&lid_str)) {
            Ok(model) => model,
            Err(err) => {
                write_error(error_out, err);
                return ptr::null_mut();
            }
        };
        if let Err(err) = model.set_vad(&vad_bytes) {
            write_error(error_out, err);
            return ptr::null_mut();
        }
        let n = if threads <= 0 {
            4
        } else {
            (threads as usize).clamp(1, 8)
        };
        model.set_threads(n);
        Box::into_raw(Box::new(LbTinyAsrLid {
            inner: Mutex::new(model),
        }))
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lb_tinyasr_lid_free(lid: *mut LbTinyAsrLid) {
    ffi_catch((), || {
        if !lid.is_null() {
            unsafe { drop(Box::from_raw(lid)) };
        }
    });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lb_tinyasr_lid_detect(
    lid: *mut LbTinyAsrLid,
    samples: *const f32,
    sample_count: usize,
    candidates_csv: *const c_char,
    json_out: *mut *mut c_char,
    error_out: *mut *mut c_char,
) -> c_int {
    ffi_catch(-5, || {
        if lid.is_null() || json_out.is_null() {
            write_error(error_out, "null lid or json_out");
            return -1;
        }
        let Some(pcm) = samples_slice(samples, sample_count) else {
            write_error(error_out, "invalid audio buffer");
            return -1;
        };
        let candidates_owned = c_str_opt(candidates_csv)
            .map(|csv| parse_candidates(&csv))
            .unwrap_or_default();
        let candidates: Vec<&str> = candidates_owned.iter().map(String::as_str).collect();
        let lid_ref = unsafe { &*lid };
        let Ok(guard) = lid_ref.inner.lock() else {
            write_error(error_out, "lid mutex poisoned");
            return -2;
        };
        let detected = if pcm.is_empty() {
            None
        } else {
            guard.detect(pcm, &candidates)
        };
        let response = match detected {
            Some((language, probability)) => LidResponse {
                language: Some(language),
                probability,
            },
            None => LidResponse {
                language: None,
                probability: 0.0,
            },
        };
        let Ok(json) = serde_json::to_string(&response) else {
            write_error(error_out, "failed to serialize lid response");
            return -3;
        };
        if !write_c_string(json_out, &json) {
            write_error(error_out, "failed to allocate lid response");
            return -4;
        }
        0
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lb_tinyasr_transcribe(
    model: *mut LbTinyAsrModel,
    samples: *const f32,
    sample_count: usize,
    language: *const c_char,
    context_phrases_json: *const c_char,
    beam_width: c_int,
    json_out: *mut *mut c_char,
    error_out: *mut *mut c_char,
) -> c_int {
    ffi_catch(-5, || {
        if model.is_null() || json_out.is_null() {
            write_error(error_out, "null model or json_out");
            return -1;
        }
        let Some(pcm) = samples_slice(samples, sample_count) else {
            write_error(error_out, "invalid audio buffer");
            return -1;
        };
        let Some(lang) = c_str_opt(language).filter(|l| !l.trim().is_empty()) else {
            write_error(error_out, "missing language");
            return -1;
        };
        let phrases: Vec<String> = match c_str_opt(context_phrases_json) {
            Some(raw) if !raw.trim().is_empty() => {
                match serde_json::from_str::<Vec<String>>(&raw) {
                    Ok(parsed) => parsed
                        .into_iter()
                        .map(|p| p.trim().to_string())
                        .filter(|p| !p.is_empty())
                        .collect(),
                    Err(err) => {
                        write_error(error_out, &format!("invalid context_phrases_json: {err}"));
                        return -1;
                    }
                }
            }
            _ => Vec::new(),
        };
        let beam = if beam_width <= 0 {
            tinyasr::DEFAULT_BEAM
        } else {
            (beam_width as usize).clamp(1, 8)
        };
        let model_ref = unsafe { &*model };
        let Ok(guard) = model_ref.inner.lock() else {
            write_error(error_out, "model mutex poisoned");
            return -2;
        };
        let mut all_words: Vec<Word> = Vec::new();
        if !pcm.is_empty() {
            let mut tr = match Transcription::new(&guard, &lang, beam) {
                Ok(tr) => tr,
                Err(err) => {
                    write_error(error_out, &err);
                    return -2;
                }
            };
            if !phrases.is_empty() {
                let refs: Vec<&str> = phrases.iter().map(String::as_str).collect();
                tr.set_context_phrases(&refs, 0.0);
            }
            for chunk in pcm.chunks(16_000) {
                tr.push(chunk);
                for words in tr.by_ref() {
                    all_words.extend(words);
                }
            }
            tr.finish();
            for words in tr {
                all_words.extend(words);
            }
        }
        let text = words_to_text(&all_words);
        let response = TranscribeResponse {
            text,
            words: all_words
                .into_iter()
                .map(|w| TranscribeWord {
                    text: w.text,
                    start: w.start,
                    end: w.end,
                    join: w.join,
                })
                .collect(),
        };
        let Ok(json) = serde_json::to_string(&response) else {
            write_error(error_out, "failed to serialize transcription response");
            return -3;
        };
        if !write_c_string(json_out, &json) {
            write_error(error_out, "failed to allocate transcription response");
            return -4;
        }
        0
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lb_tinyasr_gunzip_file(
    src_path: *const c_char,
    dst_path: *const c_char,
    error_out: *mut *mut c_char,
) -> c_int {
    ffi_catch(-5, || {
        let Some(src) = c_str_opt(src_path) else {
            write_error(error_out, "invalid src_path");
            return -1;
        };
        let Some(dst) = c_str_opt(dst_path) else {
            write_error(error_out, "invalid dst_path");
            return -1;
        };
        match gunzip_file(Path::new(&src), Path::new(&dst)) {
            Ok(()) => 0,
            Err(err) => {
                write_error(error_out, &format!("gunzip failed: {err}"));
                -2
            }
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lb_tinyasr_string_free(s: *mut c_char) {
    ffi_catch((), || {
        if !s.is_null() {
            unsafe { drop(CString::from_raw(s)) };
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;

    #[test]
    fn version_is_v10() {
        assert_eq!(lb_tinyasr_version(), 10);
    }

    #[test]
    fn words_to_text_respects_join_and_newlines() {
        let words = vec![
            Word {
                text: "Hello".into(),
                start: 0.0,
                end: 0.3,
                join: false,
            },
            Word {
                text: "world.".into(),
                start: 0.4,
                end: 0.8,
                join: false,
            },
            Word {
                text: "你".into(),
                start: 1.0,
                end: 1.2,
                join: false,
            },
            Word {
                text: "好".into(),
                start: 1.2,
                end: 1.4,
                join: true,
            },
        ];
        assert_eq!(words_to_text(&words), "Hello world. 你好");
    }

    #[test]
    fn parse_candidates_trims_and_skips_empty_entries() {
        assert_eq!(
            parse_candidates(" en, sr_latn , , uk "),
            vec!["en", "sr_latn", "uk"]
        );
        assert!(parse_candidates(" , ").is_empty());
    }

    #[test]
    fn gunzip_file_roundtrips_and_rejects_corrupt_input() {
        let dir = tempfile::tempdir().unwrap();
        let gz_path = dir.path().join("sample.bin.gz");
        let out_path = dir.path().join("nested").join("sample.bin");
        let payload = b"tinyasr gunzip roundtrip payload 1234567890";
        {
            let file = File::create(&gz_path).unwrap();
            let mut encoder = GzEncoder::new(file, Compression::default());
            encoder.write_all(payload).unwrap();
            encoder.finish().unwrap();
        }
        let c_src = CString::new(gz_path.to_string_lossy().as_bytes()).unwrap();
        let c_dst = CString::new(out_path.to_string_lossy().as_bytes()).unwrap();
        let mut err_ptr: *mut c_char = ptr::null_mut();
        let rc = unsafe { lb_tinyasr_gunzip_file(c_src.as_ptr(), c_dst.as_ptr(), &mut err_ptr) };
        assert_eq!(rc, 0);
        assert!(err_ptr.is_null());
        assert_eq!(fs::read(&out_path).unwrap(), payload);

        let bad_path = dir.path().join("corrupt.gz");
        let bad_dst = dir.path().join("corrupt.bin");
        fs::write(&bad_path, b"not gzip data").unwrap();
        let c_bad = CString::new(bad_path.to_string_lossy().as_bytes()).unwrap();
        let c_bad_dst = CString::new(bad_dst.to_string_lossy().as_bytes()).unwrap();
        let rc =
            unsafe { lb_tinyasr_gunzip_file(c_bad.as_ptr(), c_bad_dst.as_ptr(), &mut err_ptr) };
        assert_ne!(rc, 0);
        assert!(!err_ptr.is_null());
        assert!(!bad_dst.exists());
        unsafe { lb_tinyasr_string_free(err_ptr) };
    }

    #[test]
    fn null_and_missing_file_arguments_fail_cleanly() {
        let mut err_ptr: *mut c_char = ptr::null_mut();
        let model = unsafe { lb_tinyasr_model_load(ptr::null(), ptr::null(), 4, &mut err_ptr) };
        assert!(model.is_null());
        assert!(!err_ptr.is_null());
        unsafe { lb_tinyasr_string_free(err_ptr) };

        let missing = CString::new("/nonexistent/tinyasr/model.tzf").unwrap();
        err_ptr = ptr::null_mut();
        let model =
            unsafe { lb_tinyasr_model_load(missing.as_ptr(), missing.as_ptr(), 4, &mut err_ptr) };
        assert!(model.is_null());
        assert!(!err_ptr.is_null());
        unsafe { lb_tinyasr_string_free(err_ptr) };

        let mut json_ptr: *mut c_char = ptr::null_mut();
        err_ptr = ptr::null_mut();
        let rc = unsafe {
            lb_tinyasr_transcribe(
                ptr::null_mut(),
                ptr::null(),
                0,
                ptr::null(),
                ptr::null(),
                4,
                &mut json_ptr,
                &mut err_ptr,
            )
        };
        assert_eq!(rc, -1);
        assert!(json_ptr.is_null());
        assert!(!err_ptr.is_null());
        unsafe { lb_tinyasr_string_free(err_ptr) };
    }
}
