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
    assert!(install_phone_pack(path.clone(), files, CancelToken::new()).is_err());
    assert!(!phone_pack_ready(path.clone()));
    assert!(
        transcribe_on_device(
            path.clone(),
            "missing.aac".into(),
            "en".into(),
            CancelToken::new()
        )
        .is_err()
    );
    assert!(fs::read_dir(&path).unwrap().count() == 1);
    for model in pack::MODELS {
        fs::write(dir.path().join(model.name), b"short").unwrap();
    }
    remove_phone_pack(path).unwrap();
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
    let files = phone_pack_sources()
        .into_iter()
        .map(|source| {
            fixture
                .join(source.url.rsplit('/').next().unwrap())
                .to_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    install_phone_pack(directory.clone(), files, CancelToken::new()).unwrap();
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
