use std::collections::HashMap;
use std::env;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;
use std::time::Instant;
use tinyasr::{Event, Models, Options, Session, Transcription, Word};

fn read_proc_mem_kb() -> (u64, u64) {
    let mut rss = 0u64;
    let mut hwm = 0u64;
    if let Ok(s) = fs::read_to_string("/proc/self/status") {
        for line in s.lines() {
            if let Some(rest) = line.strip_prefix("VmRSS:") {
                rss = rest.split_whitespace().next().and_then(|v| v.parse().ok()).unwrap_or(0);
            } else if let Some(rest) = line.strip_prefix("VmHWM:") {
                hwm = rest.split_whitespace().next().and_then(|v| v.parse().ok()).unwrap_or(0);
            }
        }
    }
    (rss, hwm)
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn read_wav_16k(path: &Path) -> Result<(Vec<f32>, f64), String> {
    let data = fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    if data.len() < 44 || &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return Err(format!("not RIFF/WAVE: {}", path.display()));
    }
    let mut pos = 12usize;
    let mut audio_format = 0u16;
    let mut channels = 0u16;
    let mut sample_rate = 0u32;
    let mut bits_per_sample = 0u16;
    let mut pcm_bytes: Option<&[u8]> = None;
    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let size = u32::from_le_bytes(data[pos + 4..pos + 8].try_into().unwrap()) as usize;
        pos += 8;
        let end = (pos + size).min(data.len());
        if id == b"fmt " && size >= 16 {
            audio_format = u16::from_le_bytes(data[pos..pos + 2].try_into().unwrap());
            channels = u16::from_le_bytes(data[pos + 2..pos + 4].try_into().unwrap());
            sample_rate = u32::from_le_bytes(data[pos + 4..pos + 8].try_into().unwrap());
            bits_per_sample = u16::from_le_bytes(data[pos + 14..pos + 16].try_into().unwrap());
        } else if id == b"data" {
            pcm_bytes = Some(&data[pos..end]);
            break;
        }
        pos = end + (size & 1);
    }
    let raw = pcm_bytes.ok_or_else(|| format!("no data chunk in {}", path.display()))?;
    if channels == 0 || sample_rate == 0 {
        return Err(format!("invalid fmt in {}", path.display()));
    }
    let ch = channels as usize;
    let mut mono = Vec::new();
    match (audio_format, bits_per_sample) {
        (1, 16) => {
            let frames = raw.len() / (2 * ch);
            mono.reserve(frames);
            for f in 0..frames {
                let mut acc = 0.0f32;
                for c in 0..ch {
                    let off = (f * ch + c) * 2;
                    let s = i16::from_le_bytes([raw[off], raw[off + 1]]);
                    acc += (s as f32) / 32768.0;
                }
                mono.push(acc / (ch as f32));
            }
        }
        (3, 32) => {
            let frames = raw.len() / (4 * ch);
            mono.reserve(frames);
            for f in 0..frames {
                let mut acc = 0.0f32;
                for c in 0..ch {
                    let off = (f * ch + c) * 4;
                    let s = f32::from_le_bytes(raw[off..off + 4].try_into().unwrap());
                    acc += s;
                }
                mono.push(acc / (ch as f32));
            }
        }
        _ => return Err(format!("unsupported wav format={audio_format} bits={bits_per_sample} in {}", path.display())),
    }
    let pcm = if sample_rate != 16_000 {
        tinyasr::lid::resample(&mono, sample_rate, 16_000)
    } else {
        mono
    };
    let dur = pcm.len() as f64 / 16_000.0;
    Ok((pcm, dur))
}

fn words_to_text(words: &[Word]) -> String {
    let mut text = String::new();
    for w in words {
        if !text.is_empty() && !w.join && !w.text.starts_with('\n') && !text.ends_with('\n') {
            text.push(' ');
        }
        text.push_str(&w.text);
    }
    text
}

struct TsStats {
    aligned_words: usize,
    mono_violations: usize,
    neg_dur: usize,
    oob_words: usize,
    max_end_s: f64,
    first_start_s: f64,
}

fn check_timestamps(words: &[Word], duration: f64) -> TsStats {
    let mut mono = 0usize;
    let mut neg = 0usize;
    let mut oob = 0usize;
    let mut prev_start = -1.0f64;
    let mut max_end = 0.0f64;
    let mut first_start = -1.0f64;
    for w in words {
        let t0 = w.start as f64;
        let t1 = w.end as f64;
        if first_start < 0.0 {
            first_start = t0;
        }
        if t0 < prev_start - 1e-4 {
            mono += 1;
        }
        if t1 < t0 - 1e-4 {
            neg += 1;
        }
        if t1 > duration + 0.15 || t0 < -0.05 {
            oob += 1;
        }
        prev_start = t0;
        if t1 > max_end {
            max_end = t1;
        }
    }
    TsStats {
        aligned_words: words.len(),
        mono_violations: mono,
        neg_dur: neg,
        oob_words: oob,
        max_end_s: max_end,
        first_start_s: if first_start < 0.0 { 0.0 } else { first_start },
    }
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let mut models_dir = String::new();
    let mut packs_arg: Vec<(String, String)> = Vec::new();
    let mut threads: usize = 4;
    let mut cmd = String::from("info");
    let mut jobs_path = String::new();
    let mut out_path = String::new();
    let mut use_para = false;
    let mut lid_candidates_override: Option<String> = None;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--models-dir" => { i += 1; models_dir = args[i].clone(); }
            "--pack" => {
                i += 1;
                let parts: Vec<&str> = args[i].splitn(2, '=').collect();
                packs_arg.push((parts[0].to_string(), parts[1].to_string()));
            }
            "--threads" => { i += 1; threads = args[i].parse().unwrap(); }
            "--cmd" => { i += 1; cmd = args[i].clone(); }
            "--jobs" => { i += 1; jobs_path = args[i].clone(); }
            "--out" => { i += 1; out_path = args[i].clone(); }
            "--para" => { use_para = true; }
            "--lid-candidates" => { i += 1; lid_candidates_override = Some(args[i].clone()); }
            other => {
                eprintln!("Unknown arg: {other}");
                std::process::exit(2);
            }
        }
        i += 1;
    }

    let (rss0, _) = read_proc_mem_kb();
    let mdir = Path::new(&models_dir);
    let vad_path = mdir.join("silero_vad.onnx");
    let vad_bytes = fs::read(&vad_path).expect("read silero_vad.onnx");

    let t_lid0 = Instant::now();
    let mut lid = tinyasr::lid::Model::from_file(mdir.join("tinylid.bin")).expect("load tinylid");
    lid.set_vad(&vad_bytes).expect("set_vad on tinylid");
    lid.set_threads(threads);
    let lid_load_ms = t_lid0.elapsed().as_secs_f64() * 1000.0;
    let (rss_after_lid, _) = read_proc_mem_kb();

    let mut pack_order: Vec<String> = Vec::new();
    let mut packs: HashMap<String, Models> = HashMap::new();
    let mut pack_load_ms: Vec<(String, f64, Vec<String>, u64)> = Vec::new();
    let mut lang_to_pack: HashMap<String, String> = HashMap::new();
    let mut all_candidates: Vec<String> = Vec::new();

    for (name, fname) in &packs_arg {
        let p = mdir.join(fname);
        let t0 = Instant::now();
        let mut m = Models::load_file(&p, &vad_path).unwrap_or_else(|e| panic!("load {name}: {e}"));
        if use_para {
            m.set_para_file(Some(&mdir.join("tinypar.tpar"))).expect("set_para_file");
        }
        m.set_threads(threads);
        let dt = t0.elapsed().as_secs_f64() * 1000.0;
        let langs: Vec<String> = m.langs().iter().map(|s| s.to_string()).collect();
        let (rss_now, _) = read_proc_mem_kb();
        for l in &langs {
            let key = l.to_lowercase();
            lang_to_pack.entry(key).or_insert_with(|| name.clone());
            let base = l.split(['-', '_']).next().unwrap().to_lowercase();
            lang_to_pack.entry(base).or_insert_with(|| name.clone());
            if !all_candidates.iter().any(|c| c.eq_ignore_ascii_case(l)) {
                all_candidates.push(l.clone());
            }
        }
        pack_load_ms.push((name.clone(), dt, langs, rss_now));
        pack_order.push(name.clone());
        packs.insert(name.clone(), m);
    }

    let candidates_vec: Vec<String> = if let Some(ref ov) = lid_candidates_override {
        ov.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
    } else {
        all_candidates.clone()
    };
    let candidates_ref: Vec<&str> = candidates_vec.iter().map(|s| s.as_str()).collect();

    if cmd == "info" {
        let (rss1, hwm1) = read_proc_mem_kb();
        print!("{{");
        print!(
            "\"version\":{},\"threads\":{},\"rss_init_kb\":{},\"rss_after_lid_kb\":{},\"rss_after_packs_kb\":{},\"hwm_kb\":{},\"lid_load_ms\":{:.2},\"lid_languages\":[",
            tinyasr::version(), threads, rss0, rss_after_lid, rss1, hwm1, lid_load_ms
        );
        for (idx, l) in lid.languages().iter().enumerate() {
            if idx > 0 { print!(","); }
            print!("{}", json_escape(l));
        }
        print!("],\"packs\":[");
        for (idx, (name, dt, langs, rss_now)) in pack_load_ms.iter().enumerate() {
            if idx > 0 { print!(","); }
            print!(
                "{{\"name\":{},\"load_ms\":{:.2},\"rss_kb\":{},\"langs\":[",
                json_escape(name), dt, rss_now
            );
            for (li, l) in langs.iter().enumerate() {
                if li > 0 { print!(","); }
                print!("{}", json_escape(l));
            }
            print!("]}}");
        }
        println!("]}}");
        return;
    }

    if cmd == "run" {
        let infile = BufReader::new(File::open(&jobs_path).expect("open jobs"));
        let mut out = BufWriter::new(File::create(&out_path).expect("create out"));
        let mut count = 0usize;
        let t_total = Instant::now();
        let mut total_audio = 0.0f64;

        for line_res in infile.lines() {
            let line = line_res.expect("read job line");
            if line.trim().is_empty() || line.starts_with('#') {
                continue;
            }
            let cols: Vec<&str> = line.split('\t').collect();
            if cols.len() < 7 {
                eprintln!("Bad job row (need >=7 cols): {line}");
                continue;
            }
            let id = cols[0];
            let wav_path = cols[1];
            let pack_req = cols[2];
            let lang_req = cols[3];
            let mode = cols[4];
            let beam: usize = cols[5].parse().unwrap_or(4);
            let ctx_mode = cols[6];
            let ctx_text = if cols.len() > 7 { cols[7] } else { "" };

            let (pcm, dur) = match read_wav_16k(Path::new(wav_path)) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("Error reading wav for {id}: {e}");
                    continue;
                }
            };
            total_audio += dur;

            let mut lid_lang = String::new();
            let mut lid_prob = 0.0f32;
            let mut lid_ms = 0.0f64;

            let (pack_used, lang_used, no_speech_lid): (String, String, bool) = if lang_req == "auto" {
                let t0 = Instant::now();
                let cand_slice: Vec<&str> = if pack_req != "auto" {
                    packs.get(pack_req).map(|m| m.langs()).unwrap_or_else(|| candidates_ref.clone())
                } else {
                    candidates_ref.clone()
                };
                let det = lid.detect(&pcm, &cand_slice);
                lid_ms = t0.elapsed().as_secs_f64() * 1000.0;
                match det {
                    Some((lg, p)) => {
                        lid_lang = lg.clone();
                        lid_prob = p;
                        let chosen_pack = if pack_req != "auto" {
                            pack_req.to_string()
                        } else {
                            let k1 = lg.to_lowercase();
                            let k2 = lg.split(['-', '_']).next().unwrap().to_lowercase();
                            lang_to_pack.get(&k1).or_else(|| lang_to_pack.get(&k2)).cloned().unwrap_or_else(|| pack_order[0].clone())
                        };
                        (chosen_pack, lg, false)
                    }
                    None => {
                        lid_lang = "nospeech".to_string();
                        (pack_req.to_string(), String::new(), true)
                    }
                }
            } else {
                let chosen_pack = if pack_req != "auto" {
                    pack_req.to_string()
                } else {
                    let k1 = lang_req.to_lowercase();
                    let k2 = lang_req.split(['-', '_']).next().unwrap().to_lowercase();
                    lang_to_pack.get(&k1).or_else(|| lang_to_pack.get(&k2)).cloned().unwrap_or_else(|| pack_order[0].clone())
                };
                (chosen_pack, lang_req.to_string(), false)
            };

            let mut all_words: Vec<Word> = Vec::new();
            let mut commit_events = 0usize;
            let mut partial_events = 0usize;
            let mut eou_events = 0usize;
            let mut err_str = String::new();

            let t_dec0 = Instant::now();
            if !no_speech_lid {
                if let Some(m) = packs.get(&pack_used) {
                    if mode == "file" {
                        match Transcription::new(m, &lang_used, beam) {
                            Ok(mut tr) => {
                                if !ctx_text.is_empty() {
                                    if ctx_mode == "context" {
                                        tr.set_context(&[(ctx_text, 2.0)], 0.0);
                                    } else if ctx_mode == "phrases" {
                                        let ph: Vec<&str> = ctx_text.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
                                        tr.set_context_phrases(&ph, 0.0);
                                    }
                                }
                                for chunk in pcm.chunks(16_000) {
                                    tr.push(chunk);
                                    while let Some(ws) = tr.next() {
                                        all_words.extend(ws);
                                    }
                                }
                                tr.finish();
                                while let Some(ws) = tr.next() {
                                    all_words.extend(ws);
                                }
                            }
                            Err(e) => err_str = e,
                        }
                    } else if mode == "session" {
                        let opt = Options { beam, ..Options::default() };
                        match Session::new(m, &lang_used, opt) {
                            Ok(mut sess) => {
                                if !ctx_text.is_empty() {
                                    if ctx_mode == "context" {
                                        sess.set_context(&[(ctx_text, 2.0)], 0.0);
                                    } else if ctx_mode == "phrases" {
                                        let ph: Vec<&str> = ctx_text.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
                                        sess.set_context_phrases(&ph, 0.0);
                                    }
                                }
                                let mut handle = |ev: Event| match ev {
                                    Event::Commit(ws) => {
                                        commit_events += 1;
                                        all_words.extend(ws);
                                    }
                                    Event::Replace(ws) => {
                                        all_words = ws;
                                    }
                                    Event::Partial { .. } => {
                                        partial_events += 1;
                                    }
                                    Event::Eou { .. } => {
                                        eou_events += 1;
                                    }
                                };
                                for chunk in pcm.chunks(5_120) {
                                    for ev in sess.push(chunk) {
                                        handle(ev);
                                    }
                                }
                                for ev in sess.finish() {
                                    handle(ev);
                                }
                            }
                            Err(e) => err_str = e,
                        }
                    }
                } else {
                    err_str = format!("unknown pack: {pack_used}");
                }
            }
            let decode_ms = t_dec0.elapsed().as_secs_f64() * 1000.0;
            let hyp = words_to_text(&all_words);
            let ts = check_timestamps(&all_words, dur);
            let (rss_kb, hwm_kb) = read_proc_mem_kb();

            writeln!(
                out,
                "{{\"id\":{},\"pack\":{},\"lang_req\":{},\"lang_used\":{},\"lid_lang\":{},\"lid_prob\":{:.4},\"lid_ms\":{:.2},\"mode\":{},\"beam\":{},\"ctx_mode\":{},\"audio_s\":{:.3},\"decode_ms\":{:.2},\"hypothesis\":{},\"words_count\":{},\"timestamps\":{{\"aligned_words\":{},\"unaligned_words\":0,\"alignment_error\":{},\"mono_violations\":{},\"neg_dur\":{},\"oob_words\":{},\"first_start_s\":{:.3},\"max_end_s\":{:.3}}},\"session\":{{\"commits\":{},\"partials\":{},\"eou\":{}}},\"rss_kb\":{},\"hwm_kb\":{}}}",
                json_escape(id),
                json_escape(&pack_used),
                json_escape(lang_req),
                json_escape(&lang_used),
                json_escape(&lid_lang),
                lid_prob,
                lid_ms,
                json_escape(mode),
                beam,
                json_escape(ctx_mode),
                dur,
                decode_ms,
                json_escape(&hyp),
                all_words.len(),
                ts.aligned_words,
                if err_str.is_empty() { "null".to_string() } else { json_escape(&err_str) },
                ts.mono_violations,
                ts.neg_dur,
                ts.oob_words,
                ts.first_start_s,
                ts.max_end_s,
                commit_events,
                partial_events,
                eou_events,
                rss_kb,
                hwm_kb,
            ).unwrap();
            count += 1;
            if count % 200 == 0 {
                let el = t_total.elapsed().as_secs_f64();
                eprintln!("Progress: {count} jobs, audio={total_audio:.1}s, wall={el:.1}s, RTFx={:.1}x", total_audio / el.max(1e-6));
            }
        }
        out.flush().unwrap();
        let el = t_total.elapsed().as_secs_f64();
        let (rss_end, hwm_end) = read_proc_mem_kb();
        eprintln!("Done: {count} jobs, audio={total_audio:.1}s, wall={el:.2}s, RTFx={:.1}x, RSS={}KB, HWM={}KB", total_audio / el.max(1e-6), rss_end, hwm_end);
    }
}
