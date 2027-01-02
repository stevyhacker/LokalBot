use super::*;
use tempfile::tempdir;

static SPEECH_JOB: Mutex<()> = Mutex::new(());

fn manual(directory: String, language: &str) -> PhoneSpeechSetup {
    phone_speech_setup(directory, language.into(), None, CancelToken::new()).unwrap()
}

#[test]
fn adts_decode_is_bounded_and_keeps_the_last_fraction_of_a_second() {
    let dir = tempdir().unwrap();
    let audio = dir.path().join("silence.aac");
    let frame = [
        0xff, 0xf1, 0x4c, 0x40, 0x01, 0x7f, 0xfc, 0x01, 0x18, 0x20, 0x07,
    ];
    fs::write(&audio, frame.repeat(96)).unwrap();
    let stop = CancelToken::new();
    let blocks = decode(File::open(&audio).unwrap(), &stop).unwrap();
    let counts = blocks
        .map(|pcm| {
            let pcm = pcm.unwrap();
            assert!(pcm.iter().all(|x| x.abs() < 0.0001));
            pcm.len()
        })
        .collect::<Vec<_>>();
    assert_eq!(counts, [16000, 16000, 768]);

    for bytes in 1..frame.len() {
        let mut interrupted = frame.repeat(96);
        interrupted.extend_from_slice(&frame[..bytes]);
        fs::write(&audio, interrupted).unwrap();
        let samples = decode(File::open(&audio).unwrap(), &stop)
            .unwrap()
            .map(|part| part.unwrap().len())
            .sum::<usize>();
        assert_eq!(samples, 32768, "partial frame length {bytes}");
    }

    let mut blocks = decode(File::open(&audio).unwrap(), &stop).unwrap();
    assert_eq!(blocks.next().unwrap().unwrap().len(), 16000);
    stop.cancel();
    assert!(blocks.next().unwrap().is_err());
    drop(blocks);
    for invalid in [&frame[..8], b"not an AAC file"] {
        fs::write(&audio, invalid).unwrap();
        let token = CancelToken::new();
        let result = decode(File::open(&audio).unwrap(), &token)
            .and_then(|mut blocks| blocks.next().transpose());
        assert!(result.is_err());
    }
}

#[test]
fn late_or_cancelled_work_cannot_resurrect_a_deleted_recording_or_overwrite_a_transcript() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("id.aac");
    let file = path.to_str().unwrap().to_owned();
    let stop = CancelToken::new();
    fs::write(&path, b"audio").unwrap();
    let original = path.metadata().unwrap();
    save(&path, &original, "old", &stop).unwrap();
    stop.cancel();
    assert!(save(&path, &original, "new", &stop).is_err());
    fs::write(&path, b"replacement").unwrap();
    assert!(save(&path, &original, "stale", &CancelToken::new()).is_err());
    assert_eq!(phone_transcript(file.clone()).as_deref(), Some("old"));
    fs::remove_file(&path).unwrap();
    assert!(phone_transcript(file).is_none());
    fs::remove_file(path.with_extension("txt")).unwrap();
    assert!(save(&path, &original, "too late", &CancelToken::new()).is_err());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn bad_downloads_and_unsupported_languages_never_produce_a_transcript() {
    let _job = SPEECH_JOB.lock();
    let dir = tempdir().unwrap();
    let path = dir.path().to_str().unwrap().to_owned();
    let invalid = dir.path().join("invalid.gz");
    fs::write(&invalid, b"short").unwrap();
    let files = vec![invalid.to_str().unwrap().to_owned(); 2];
    assert!(install_phone_pack(path.clone(), "en".into(), files, CancelToken::new()).is_err());
    assert_eq!(manual(path.clone(), "en").pack.unwrap().sources.len(), 2);
    assert!(phone_speech_setup(path.clone(), "../../en".into(), None, CancelToken::new()).is_err());
    assert!(
        transcribe_on_device(
            path.clone(),
            "missing.aac".into(),
            "unknown".into(),
            CancelToken::new()
        )
        .is_err()
    );
    assert!(fs::read_dir(&path).unwrap().count() == 1);
    for model in [
        &pack::select(dir.path(), "en").unwrap().model,
        &catalog::VAD,
    ] {
        fs::write(dir.path().join(model.name), b"short").unwrap();
    }
    remove_phone_pack(path, "en".into()).unwrap();
    assert!(invalid.exists());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
#[ignore = "Needs the public Serbian FLEURS AAC clip and the two pinned model downloads"]
fn serbian_aac_repeats_survive_long_recordings() {
    let _job = SPEECH_JOB.lock();
    let fixture =
        std::path::PathBuf::from(std::env::var_os("LOKALBOT_PHONE_ASR_FIXTURES").unwrap());
    let temp = tempdir().unwrap();
    let directory = temp.path().to_str().unwrap().to_owned();
    let files = manual(directory.clone(), "sr_latn")
        .pack
        .unwrap()
        .sources
        .into_iter()
        .map(|source| {
            fixture
                .join(source.url.rsplit('/').next().unwrap())
                .to_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    install_phone_pack(
        directory.clone(),
        "sr_latn".into(),
        files,
        CancelToken::new(),
    )
    .unwrap();
    let clip = fs::read(fixture.join("sample.aac")).unwrap();
    let audio = temp.path().join("repeat.aac");
    fs::write(&audio, clip.repeat(16)).unwrap();
    let path = audio.to_str().unwrap().to_owned();
    let text = transcribe_on_device(
        directory.clone(),
        path.clone(),
        "sr_latn".into(),
        CancelToken::new(),
    )
    .unwrap();
    assert_eq!(text.matches("blizu muzike").count(), 16);
    assert_eq!(phone_transcript(path.clone()), Some(text));
    let mut interrupted = clip.clone();
    interrupted.extend_from_slice(&clip[..7]);
    fs::write(&audio, interrupted).unwrap();
    let recovered = transcribe_on_device(
        directory,
        path.clone(),
        "sr_latn".into(),
        CancelToken::new(),
    )
    .unwrap();
    assert_eq!(recovered.matches("blizu muzike").count(), 1);
    assert_eq!(phone_transcript(path), Some(recovered));
}

#[test]
fn selectable_languages_cover_the_pinned_decoders_and_only_use_trusted_paths() {
    use std::collections::HashSet;
    let dir = tempdir().unwrap();
    let mut seen = HashSet::new();
    let mut names = HashSet::new();
    for &(code, name, english) in catalog::LANGUAGES {
        assert!(seen.insert(code));
        assert!(!name.is_empty() && !english.is_empty());
        let selected = pack::select(dir.path(), code).unwrap();
        assert!(selected.codes.contains(&pack::decoder(code)));
    }
    for pack in catalog::PACKS {
        assert!(names.insert(pack.model.name));
        assert!(pack.model.name.ends_with(".tzf") && !pack.model.name.contains('/'));
        assert!(pack.codes.iter().all(|tag| seen.contains(tag)));
        for digest in [pack.model.digest, pack.model.compressed_digest] {
            assert_eq!(hex::decode(digest).unwrap().len(), 32);
        }
    }
    assert_eq!((names.len(), seen.len()), (37, 95));
    assert_eq!(pack::decoder("cnr"), "bs");
    assert_eq!(pack::decoder("sr"), "sr");
    assert_ne!(pack::decoder("sr"), pack::decoder("sr_latn"));
}

#[test]
fn locale_defaults_respect_scripts_regions_and_unknown_languages() {
    for (locale, expected) in [
        ("pt-BR", "pt"),
        ("en_GB", "en"),
        ("zh-TW", "zh-Hant"),
        ("zh-Hans-HK", "zh-Hans"),
        ("ar-EG", "ar-EG"),
        ("sr-Latn-ME", "sr_latn"),
        ("sr-Cyrl-RS", "sr"),
        ("cnr-ME", "cnr"),
        ("nb-NO", "no-Bokmål"),
        ("nn", "no-Nynorsk"),
        ("uz-Cyrl", "uz-Cyrl"),
        ("unknown", "en"),
    ] {
        assert_eq!(default_phone_language(locale.into()), expected);
    }
}

#[test]
fn a_shared_language_uses_an_existing_pack_instead_of_asking_for_a_second_download() {
    let dir = tempdir().unwrap();
    for (shared, first, second) in [("en", "ru", "es"), ("bn", "bn", "gu")] {
        let primary = &pack::select(dir.path(), first).unwrap().model;
        let other = &pack::select(dir.path(), second).unwrap().model;
        let chosen = || pack::select(dir.path(), shared).unwrap().model.name;
        assert_eq!(chosen(), primary.name);
        let file = File::create(dir.path().join(other.name)).unwrap();
        file.set_len(other.bytes).unwrap();
        assert_eq!(chosen(), other.name);
        file.set_len(2).unwrap();
        assert_eq!(chosen(), primary.name);
    }
}

#[test]
#[ignore = "Requires the pinned .gz model files in LOKALBOT_PHONE_ASR_FIXTURES"]
fn all_downloads_verify_and_open_every_decoder() {
    let _job = SPEECH_JOB.lock();
    let fixture =
        std::path::PathBuf::from(std::env::var_os("LOKALBOT_PHONE_ASR_FIXTURES").unwrap());
    let dir = tempdir().unwrap();
    let root = dir.path().to_str().unwrap().to_owned();
    let status = |code: &str| manual(root.clone(), code).pack.unwrap();
    let install = |code: &str, expected: usize| {
        let sources = status(code).sources;
        assert_eq!(sources.len(), expected, "{code}");
        let files = sources
            .iter()
            .map(|source| {
                fixture
                    .join(source.url.rsplit('/').next().unwrap())
                    .to_str()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        install_phone_pack(root.clone(), code.into(), files, CancelToken::new()).unwrap();
    };
    for (index, group) in catalog::PACKS.iter().enumerate() {
        let code = group
            .codes
            .iter()
            .find(|code| pack::select(dir.path(), code).unwrap().model.name == group.model.name)
            .unwrap();
        install(code, if index == 0 { 2 } else { 1 });
        let model = group.load(dir.path()).unwrap();
        assert_eq!(model.langs(), group.codes);
        for code in group.codes {
            let mut job = Transcription::new(&model, code, 1).unwrap();
            assert_eq!(job.lang(), *code);
            job.push(&[0.0; 16000]);
            job.finish();
            for _ in job {}
        }
    }
    assert!(
        manual(root.clone(), "cnr")
            .languages
            .iter()
            .all(|lang| lang.downloaded)
    );
    remove_phone_pack(root.clone(), "ru".into()).unwrap();
    assert!(status("en").sources.is_empty());
    assert_eq!(status("ru").sources.len(), 1);
    assert!(status("sr_latn").sources.is_empty());
    for group in &catalog::PACKS[1..] {
        let code = group
            .codes
            .iter()
            .find(|code| pack::select(dir.path(), code).unwrap().model.name == group.model.name)
            .unwrap();
        remove_phone_pack(root.clone(), (*code).into()).unwrap();
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn joined_scripts_keep_their_spacing_and_break_at_sentence_boundaries() {
    let mut text = "東京".repeat(40);
    let mut paragraph = 0;
    append_word(&mut text, &mut paragraph, "です。", true);
    append_word(&mut text, &mut paragraph, "次", true);
    append_word(&mut text, &mut paragraph, "の", true);
    assert!(text.ends_with("東京です。\n次の"));
    assert_eq!(&text[paragraph..], "次の");

    let mut text = "أين ".repeat(80);
    text.push('؟');
    append_word(&mut text, &mut 0, "هنا", false);
    assert!(text.ends_with("؟\nهنا"));
}

#[test]
fn initial_download_size_includes_the_detector_and_shared_languages_have_the_same_sources() {
    let dir = tempdir().unwrap();
    let state = |code: &str| manual(dir.path().display().to_string(), code).pack.unwrap();
    let es = state("es");
    assert_eq!(es.download_mib, 33);
    assert_eq!(es.sources[0].url, state("pt").sources[0].url);
    assert_eq!(es.sources[1].url, state("de").sources[1].url);
    assert_eq!(state("cnr").sources[0].url, state("sr").sources[0].url);
    assert!(
        manual(dir.path().display().to_string(), "es")
            .languages
            .iter()
            .all(|lang| !lang.downloaded)
    );
    assert!(!es.removable);
}

#[test]
fn detection_is_optional_and_missing_weights_do_not_pick_the_manual_language() {
    let _job = SPEECH_JOB.lock();
    let temp = tempdir().unwrap();
    let root = temp.path().display().to_string();
    let setup = manual(root.clone(), "es");
    assert_eq!(setup.pack.unwrap().sources.len(), 2);
    assert_eq!(setup.detector.download_mib, 6);
    let detect =
        |token| phone_speech_setup(root.clone(), "es".into(), Some("id.aac".into()), token);
    let setup = detect(CancelToken::new()).unwrap();
    assert!(setup.pack.is_none());
    assert_eq!(setup.detector.sources.len(), 2);
    assert!(setup.detector.sources[0].url.ends_with("/tinylid.bin.gz"));
    assert!(
        setup.detector.sources[1]
            .url
            .ends_with("/silero_vad.onnx.gz")
    );
    assert!(!setup.detector.removable);
    let token = CancelToken::new();
    token.cancel();
    assert!(detect(token).is_err());
    assert!(pack::select(temp.path(), &setup.detector.code).is_err());
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);
}

#[test]
#[ignore = "Requires the Serbian AAC clip, TinyLID, Silero VAD and the South Slavic pack"]
fn detects_serbian_after_silence_and_shares_the_voice_detector() {
    let _job = SPEECH_JOB.lock();
    let fixture =
        std::path::PathBuf::from(std::env::var_os("LOKALBOT_PHONE_ASR_FIXTURES").unwrap());
    let temp = tempdir().unwrap();
    let root = temp.path().display().to_string();
    let audio = temp.path().join("sample.aac");
    let recording = audio.display().to_string();
    let detect = |preference: &str| {
        phone_speech_setup(
            root.clone(),
            preference.into(),
            Some(recording.clone()),
            CancelToken::new(),
        )
        .unwrap()
    };
    let install = |model: PhonePackStatus| {
        let paths = model
            .sources
            .iter()
            .map(|s| {
                fixture
                    .join(s.url.rsplit('/').next().unwrap())
                    .display()
                    .to_string()
            })
            .collect();
        install_phone_pack(root.clone(), model.code, paths, CancelToken::new()).unwrap();
    };
    let silence = [
        0xff, 0xf1, 0x4c, 0x40, 0x01, 0x7f, 0xfc, 0x01, 0x18, 0x20, 0x07,
    ]
    .repeat(600);
    fs::write(&audio, &silence).unwrap();
    install(detect("en").detector);
    assert!(detect("en").pack.is_none());
    let clip = fs::read(fixture.join("sample.aac")).unwrap();
    fs::write(&audio, [&silence[..], &clip].concat()).unwrap();
    let setup = detect("en");
    assert!(setup.detector.sources.is_empty());
    let pack = setup.pack.unwrap();
    assert_eq!(pack.code, "sr_latn");
    assert_eq!(pack.sources.len(), 1);
    assert!(phone_transcript(recording.clone()).is_none());
    install(pack);
    let cyrillic = detect("sr").pack.unwrap();
    assert_eq!(cyrillic.code, "sr");
    assert!(cyrillic.sources.is_empty());
    let text = transcribe_on_device(
        root.clone(),
        recording.clone(),
        cyrillic.code,
        CancelToken::new(),
    )
    .unwrap();
    assert!(text.contains("близу музике"));
    remove_phone_pack(root.clone(), "sr".into()).unwrap();
    assert_eq!(detect("en").pack.unwrap().code, "sr_latn");
    install(manual(root.clone(), "sr").pack.unwrap());
    fs::write(temp.path().join(catalog::DETECTOR.model.name), b"bad").unwrap();
    let broken = detect("en");
    assert!(broken.pack.is_none());
    assert_eq!(broken.detector.sources.len(), 1);
    assert_eq!(broken.detector.download_mib, 4);
    remove_phone_pack(root.clone(), broken.detector.code).unwrap();
    assert!(manual(root.clone(), "sr").pack.unwrap().sources.is_empty());
    remove_phone_pack(root, "sr".into()).unwrap();
    assert!(!temp.path().join(catalog::VAD.name).exists());
    assert_eq!(phone_transcript(recording), Some(text));
}

#[test]
fn missing_detector_or_cancelled_scan_preserves_the_existing_preview() {
    let _guard = SPEECH_JOB.lock();
    let dir = tempdir().unwrap();
    let path = dir.path().join("test.aac");
    fs::write(&path, b"audio").unwrap();
    fs::write(path.with_extension("txt"), "existing").unwrap();
    let run = |token| {
        scan_phone_languages(
            dir.path().display().to_string(),
            path.display().to_string(),
            "en".into(),
            token,
        )
    };
    assert!(run(CancelToken::new()).is_err());
    let token = CancelToken::new();
    token.cancel();
    assert_eq!(run(token).err(), Some(SyncError::cancelled()));
    assert_eq!(
        fs::read_to_string(path.with_extension("txt")).unwrap(),
        "existing"
    );
}

#[test]
#[ignore = "Requires the mixed-language AAC fixtures and compressed models"]
fn language_changes_use_shared_packs_and_save_one_ordered_transcript() {
    let _guard = SPEECH_JOB.lock();
    let fixture =
        std::path::PathBuf::from(std::env::var_os("LOKALBOT_PHONE_ASR_FIXTURES").unwrap());
    let temp = tempdir().unwrap();
    let root = temp.path().display().to_string();
    let audio = temp.path().join("meeting.aac");
    let file = audio.display().to_string();
    let install = |model: PhonePackStatus| {
        let downloads = model
            .sources
            .iter()
            .map(|source| {
                fixture
                    .join(source.url.rsplit('/').next().unwrap())
                    .display()
                    .to_string()
            })
            .collect();
        install_phone_pack(root.clone(), model.code, downloads, CancelToken::new()).unwrap();
    };
    let scan = || {
        scan_phone_languages(root.clone(), file.clone(), "sr".into(), CancelToken::new()).unwrap()
    };
    install(manual(root.clone(), "en").detector);
    let gap = [
        0xff, 0xf1, 0x4c, 0x40, 0x01, 0x7f, 0xfc, 0x01, 0x18, 0x20, 0x07,
    ]
    .repeat(40);
    fs::write(&audio, gap.repeat(4)).unwrap();
    let silence = scan();
    assert!(silence.languages().is_empty());
    assert!(silence.next_pack(CancelToken::new()).unwrap().is_none());
    assert!(silence.transcribe(CancelToken::new()).is_err());
    let mut data = Vec::new();
    for name in ["en.aac", "es.aac", "sample.aac", "en.aac", "es.aac"] {
        data.extend(fs::read(fixture.join(name)).unwrap());
        data.extend_from_slice(&gap);
    }
    fs::write(&audio, data).unwrap();
    fs::write(audio.with_extension("txt"), "keep me").unwrap();
    let result = scan();
    assert_eq!(
        result.languages(),
        ["English", "Español", "Српски (ћирилица)"]
    );
    let first = result.next_pack(CancelToken::new()).unwrap().unwrap();
    assert_eq!(first.code, "es");
    install(first);
    let second = result.next_pack(CancelToken::new()).unwrap().unwrap();
    assert_eq!(second.code, "sr");
    assert!(result.transcribe(CancelToken::new()).is_err());
    install(second);
    assert!(result.next_pack(CancelToken::new()).unwrap().is_none());
    let cancel = CancelToken::new();
    cancel.cancel();
    assert!(result.transcribe(cancel).is_err());
    assert_eq!(phone_transcript(file.clone()).as_deref(), Some("keep me"));
    let text = result.transcribe(CancelToken::new()).unwrap();
    let lines = text.lines().collect::<Vec<_>>();
    assert_eq!(lines.len(), 5, "{text}");
    for (line, word) in lines
        .iter()
        .zip(["meeting", "reunión", "близу", "meeting", "reunión"])
    {
        assert!(line.to_lowercase().contains(word), "{line}");
    }
    assert_eq!(phone_transcript(file.clone()), Some(text.clone()));
    fs::write(&audio, gap).unwrap();
    assert!(result.transcribe(CancelToken::new()).is_err());
    assert_eq!(phone_transcript(file.clone()), Some(text));
    fs::remove_file(&audio).unwrap();
    assert!(result.next_pack(CancelToken::new()).is_err());
    assert!(result.transcribe(CancelToken::new()).is_err());
    assert!(phone_transcript(file).is_none());
}

#[test]
fn live_dictation_requires_a_verified_pack_and_releases_the_speech_lock() {
    let _guard = SPEECH_JOB.lock();
    let root = tempdir().unwrap();
    for language in ["en", "bad"] {
        assert!(
            PhoneDictation::new(
                root.path().display().to_string(),
                language.into(),
                String::new()
            )
            .is_err()
        );
        assert!(acquire().is_ok());
    }
}

#[test]
#[ignore = "Needs en.aac with Friday and notebook, en-ru-uk.tzf.gz and silero_vad.onnx.gz"]
fn live_dictation_streams_both_microphone_formats_without_saving_a_recording() {
    let _guard = SPEECH_JOB.lock();
    let fixture =
        std::path::PathBuf::from(std::env::var_os("LOKALBOT_PHONE_ASR_FIXTURES").unwrap());
    let temp = tempdir().unwrap();
    let root = temp.path().display().to_string();
    let pack = manual(root.clone(), "en").pack.unwrap();
    let downloads = pack
        .sources
        .iter()
        .map(|source| {
            fixture
                .join(source.url.rsplit('/').next().unwrap())
                .display()
                .to_string()
        })
        .collect();
    install_phone_pack(root.clone(), pack.code, downloads, CancelToken::new()).unwrap();
    let token = CancelToken::new();
    let pcm = decode(File::open(fixture.join("en.aac")).unwrap(), &token)
        .unwrap()
        .collect::<Result<Vec<_>>>()
        .unwrap()
        .concat();
    let start =
        || PhoneDictation::new(root.clone(), "en".into(), "notebook, pencil".into()).unwrap();
    for use_float in [false, true] {
        let job = start();
        assert!(acquire().is_err());
        for block in pcm.chunks(8000) {
            if use_float {
                let samples = resample(block, 16000, 48000);
                assert!(job.push_float32(
                    samples.iter().flat_map(|v| v.to_le_bytes()).collect(),
                    48000
                ));
            } else {
                assert!(
                    job.push_pcm16(
                        block
                            .iter()
                            .flat_map(|v| ((*v * 32768.) as i16).to_le_bytes())
                            .collect()
                    )
                );
            }
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while job.preview().is_empty() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(!job.preview().is_empty());
        let text = job.finish().unwrap().to_lowercase();
        assert_eq!(text.matches("friday").count(), 1, "{text}");
        assert!(text.contains("notebook"), "{text}");
        assert!(!job.push_pcm16(vec![0; 320]));
        assert!(job.finish().is_err());
    }
    let silence = start();
    assert!(silence.push_pcm16(vec![0; 32000]));
    assert!(silence.finish().unwrap().is_empty());
    assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
    let job = start();
    job.cancel();
    assert!(!job.push_pcm16(vec![0; 320]));
    assert!(job.finish().is_err());
}
