use super::*;
use tempfile::tempdir;

#[test]
fn adts_decode_is_bounded_and_keeps_the_last_fraction_of_a_second() {
    let dir = tempdir().unwrap();
    let audio = dir.path().join("silence.aac");
    let frame = [
        0xff, 0xf1, 0x4c, 0x40, 0x01, 0x7f, 0xfc, 0x01, 0x18, 0x20, 0x07,
    ];
    fs::write(&audio, frame.repeat(96)).unwrap();
    let mut counts = Vec::new();
    decode(File::open(&audio).unwrap(), &CancelToken::new(), |pcm| {
        counts.push(pcm.len());
        assert!(pcm.iter().all(|x| x.abs() < 0.0001));
    })
    .unwrap();
    assert_eq!(counts, [16000, 16000, 768]);

    let stop = CancelToken::new();
    let mut chunks = 0;
    let result = decode(File::open(&audio).unwrap(), &stop, |_| {
        chunks += 1;
        stop.cancel();
    });
    assert!(result.is_err());
    assert_eq!(chunks, 1);
    fs::write(&audio, b"not an AAC file").unwrap();
    assert!(
        decode(
            File::open(audio).unwrap(),
            &CancelToken::new(),
            |_| panic!()
        )
        .is_err()
    );
}

#[test]
fn late_or_cancelled_work_cannot_resurrect_a_deleted_recording_or_overwrite_a_transcript() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("id.aac");
    let file = path.to_str().unwrap().to_owned();
    let stop = CancelToken::new();
    fs::write(&path, b"audio").unwrap();
    save(&path, "old", &stop).unwrap();
    stop.cancel();
    assert!(save(&path, "new", &stop).is_err());
    assert_eq!(phone_transcript(file.clone()).as_deref(), Some("old"));
    fs::remove_file(&path).unwrap();
    assert!(phone_transcript(file).is_none());
    fs::remove_file(path.with_extension("txt")).unwrap();
    assert!(save(&path, "too late", &CancelToken::new()).is_err());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn bad_downloads_and_unsupported_languages_never_produce_a_transcript() {
    let dir = tempdir().unwrap();
    let path = dir.path().to_str().unwrap().to_owned();
    let invalid = dir.path().join("invalid.gz");
    fs::write(&invalid, b"short").unwrap();
    let files = vec![invalid.to_str().unwrap().to_owned(); 2];
    assert!(install_phone_pack(path.clone(), "en".into(), files, CancelToken::new()).is_err());
    assert_eq!(
        phone_pack_status(path.clone(), "en".into())
            .unwrap()
            .sources
            .len(),
        2
    );
    assert!(phone_pack_status(path.clone(), "../../en".into()).is_err());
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
    let fixture =
        std::path::PathBuf::from(std::env::var_os("LOKALBOT_PHONE_ASR_FIXTURES").unwrap());
    let temp = tempdir().unwrap();
    let directory = temp.path().to_str().unwrap().to_owned();
    let files = phone_pack_status(directory.clone(), "sr_latn".into())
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
        directory,
        path.clone(),
        "sr_latn".into(),
        CancelToken::new(),
    )
    .unwrap();
    assert_eq!(text.matches("blizu muzike").count(), 16);
    assert_eq!(phone_transcript(path), Some(text));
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
    let fixture =
        std::path::PathBuf::from(std::env::var_os("LOKALBOT_PHONE_ASR_FIXTURES").unwrap());
    let dir = tempdir().unwrap();
    let root = dir.path().to_str().unwrap().to_owned();
    let status = |code: &str| phone_pack_status(root.clone(), code.into()).unwrap();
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
    assert!(status("cnr").languages.iter().all(|lang| lang.downloaded));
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
    let state =
        |code: &str| phone_pack_status(dir.path().display().to_string(), code.into()).unwrap();
    let es = state("es");
    assert_eq!(es.download_mib, 33);
    assert_eq!(es.sources[0].url, state("pt").sources[0].url);
    assert_eq!(es.sources[1].url, state("de").sources[1].url);
    assert_eq!(state("cnr").sources[0].url, state("sr").sources[0].url);
    assert!(es.languages.iter().all(|lang| !lang.downloaded));
    assert!(!es.removable);
}
