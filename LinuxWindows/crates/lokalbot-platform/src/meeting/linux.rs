use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use anyhow::{Context as _, bail};
use serde_json::Value;

use super::browser::BrowserDocument;
use super::{CaptureStream, Evidence, EvidenceSource, WindowTitle, browser_family};
use crate::process::{find_program, output_with_timeout};

const PACTL_TIMEOUT: Duration = Duration::from_secs(3);
const CALL_READ_INTERVAL: Duration = Duration::from_secs(4);
const SOURCE_REFRESH: Duration = Duration::from_secs(10);

#[derive(PartialEq, Eq)]
enum SourceKind {
    Input,
    Monitor,
}

pub(super) struct PulseEvidence {
    pactl: Option<PathBuf>,
    json: bool,
    sources: Option<(Instant, HashMap<u32, SourceKind>)>,
    windows: crate::activity::WindowLister,
    calls: crate::screen::BrowserCallReader,
    last_call_read: Option<(Instant, Vec<BrowserDocument>)>,
}

impl PulseEvidence {
    pub(super) fn new() -> Self {
        Self {
            pactl: find_program("pactl"),
            json: true,
            sources: None,
            windows: crate::activity::WindowLister::new(),
            calls: crate::screen::BrowserCallReader::new(),
            last_call_read: None,
        }
    }

    fn documents(&mut self, capturing: &[CaptureStream]) -> Vec<BrowserDocument> {
        let families: Vec<&'static str> = capturing
            .iter()
            .filter_map(|stream| browser_family(&stream.process_name))
            .collect();
        if families.is_empty() {
            self.last_call_read = None;
            return Vec::new();
        }
        if let Some((at, documents)) = &self.last_call_read
            && at.elapsed() < CALL_READ_INTERVAL
        {
            return documents.clone();
        }
        let documents = self.calls.read(&families, process_family);
        self.last_call_read = Some((Instant::now(), documents.clone()));
        documents
    }

    fn streams(&mut self) -> anyhow::Result<Vec<CaptureStream>> {
        let cached = self.sources.take();
        let outputs = self.source_outputs()?;
        if outputs.is_empty() {
            return Ok(Vec::new());
        }
        let snapshot = match cached {
            Some((at, sources))
                if at.elapsed() < SOURCE_REFRESH
                    && outputs.iter().all(|(id, _)| sources.contains_key(id)) =>
            {
                (at, sources)
            }
            _ => {
                let listing = self.list_text("sources")?;
                (Instant::now(), parse_sources(&listing))
            }
        };
        let (_, sources) = self.sources.insert(snapshot);
        Ok(outputs
            .into_iter()
            .filter_map(|(id, stream)| {
                (sources.get(&id) == Some(&SourceKind::Input)).then_some(stream)
            })
            .collect())
    }

    fn source_outputs(&mut self) -> anyhow::Result<Vec<(u32, CaptureStream)>> {
        if self.json {
            let pactl = self.pactl.as_ref().context("pactl is not installed")?;
            let mut command = Command::new(pactl);
            command
                .args(["-f", "json", "list", "source-outputs"])
                .env("LC_ALL", "C");
            let output = output_with_timeout(command, PACTL_TIMEOUT)?;
            if output.status.success()
                && let Ok(streams) = parse_json(&output.stdout)
            {
                return Ok(streams);
            }
            log::info!("meeting detection: pactl JSON unavailable, using the text listing");
            self.json = false;
        }
        Ok(parse_text(&self.list_text("source-outputs")?))
    }

    fn list_text(&self, target: &str) -> anyhow::Result<String> {
        let pactl = self.pactl.as_ref().context("pactl is not installed")?;
        let mut command = Command::new(pactl);
        command.args(["list", target]).env("LC_ALL", "C");
        let output = output_with_timeout(command, PACTL_TIMEOUT)?;
        if !output.status.success() {
            bail!(
                "pactl failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

impl EvidenceSource for PulseEvidence {
    fn collect(&mut self) -> anyhow::Result<Evidence> {
        let capturing = self.streams()?;
        let windows = if capturing
            .iter()
            .any(|stream| browser_family(&stream.process_name).is_some())
        {
            self.windows
                .list()
                .into_iter()
                .map(|(app, title)| WindowTitle {
                    app,
                    title,
                    ..WindowTitle::default()
                })
                .collect()
        } else {
            Vec::new()
        };
        let documents = self.documents(&capturing);
        Ok(Evidence {
            capturing,
            windows,
            documents,
        })
    }

    fn limitation(&self) -> Option<String> {
        self.pactl.is_none().then(|| {
            "Meeting detection needs the “pactl” command. Install the pulseaudio-utils package (it works with PipeWire too).".to_string()
        })
    }
}

fn process_family(pid: u32) -> Option<&'static str> {
    let exe = std::fs::read_link(format!("/proc/{pid}/exe")).ok();
    exe.as_deref()
        .and_then(|path| path.file_name())
        .and_then(|name| browser_family(&name.to_string_lossy()))
        .or_else(|| {
            let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
            browser_family(comm.trim())
        })
}

fn stream_from(properties: impl Fn(&str) -> Option<String>, corked: bool) -> Option<CaptureStream> {
    if corked {
        return None;
    }
    let pid = properties("application.process.id")?.parse::<u32>().ok()?;
    let binary = properties("application.process.binary").unwrap_or_default();
    Some(CaptureStream {
        pid,
        process_name: binary,
        app_name: properties("application.name"),
        ancestors: Vec::new(),
        ancestor_pids: Vec::new(),
    })
}

fn parse_sources(text: &str) -> HashMap<u32, SourceKind> {
    text.split("Source #")
        .skip(1)
        .filter_map(|block| {
            let id = block.lines().next()?.trim().parse().ok()?;
            let field = |prefix: &str| {
                block
                    .lines()
                    .find_map(|line| line.trim().strip_prefix(prefix).map(str::trim))
            };
            let kind = if field("Monitor of Sink:")? != "n/a" {
                SourceKind::Monitor
            } else {
                SourceKind::Input
            };
            Some((id, kind))
        })
        .collect()
}

fn parse_json(bytes: &[u8]) -> anyhow::Result<Vec<(u32, CaptureStream)>> {
    let value: Value = serde_json::from_slice(bytes).context("unexpected pactl JSON")?;
    let Some(outputs) = value.as_array() else {
        bail!("unexpected pactl JSON");
    };
    Ok(outputs
        .iter()
        .filter_map(|output| {
            let source = match output.get("source")? {
                Value::Number(n) => u32::try_from(n.as_u64()?).ok()?,
                Value::String(s) => s.parse().ok()?,
                _ => return None,
            };
            let properties = output.get("properties")?;
            let corked = output
                .get("corked")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            stream_from(
                |key| {
                    properties.get(key).and_then(|v| match v {
                        Value::String(s) => Some(s.clone()),
                        Value::Number(n) => Some(n.to_string()),
                        _ => None,
                    })
                },
                corked,
            )
            .map(|stream| (source, stream))
        })
        .collect())
}

fn parse_text(text: &str) -> Vec<(u32, CaptureStream)> {
    let mut streams = Vec::new();
    for block in text.split("Source Output #").skip(1) {
        let mut source = None;
        let mut corked = false;
        let mut properties: Vec<(String, String)> = Vec::new();
        for line in block.lines() {
            let line = line.trim();
            if let Some(value) = line.strip_prefix("Source:") {
                source = value.trim().parse().ok();
            } else if let Some(value) = line.strip_prefix("Corked:") {
                corked = value.trim() == "yes";
            } else if let Some((key, value)) = line.split_once(" = ") {
                properties.push((
                    key.trim().to_string(),
                    value.trim().trim_matches('"').to_string(),
                ));
            }
        }
        let lookup = |key: &str| {
            properties
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.clone())
        };
        streams.extend(source.zip(stream_from(lookup, corked)));
    }
    streams
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::meeting::{Core, DetectorEvent};

    fn fake_pactl() -> (tempfile::TempDir, PulseEvidence) {
        let dir = tempfile::tempdir().unwrap();
        let pactl = dir.path().join("pactl");
        fs::write(
            &pactl,
            r#"#!/bin/sh
cd "${0%/*}" || exit 1
case "$*" in
    '-f json list source-outputs') cat outputs ;;
    'list source-outputs') cat text ;;
    'list sources') cat sources ;;
    *) exit 1 ;;
esac
"#,
        )
        .unwrap();
        fs::set_permissions(&pactl, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(
            dir.path().join("sources"),
            "Source #7
    Name: lbot_mic
    Monitor of Sink: n/a
Source #8
    Name: lbot_probe.monitor
    Monitor of Sink: lbot_probe
",
        )
        .unwrap();
        let mut pulse = PulseEvidence::new();
        pulse.pactl = Some(pactl);
        (dir, pulse)
    }

    #[test]
    fn playback_monitor_does_not_keep_teams_active() {
        let (dir, mut pulse) = fake_pactl();
        let mut core = Core::new(1);
        core.start_confirmation = Duration::ZERO;
        core.stop_debounce = Duration::from_secs(2);
        let now = Instant::now();
        let mic = r#"{"source":7,"properties":{"application.process.id":"41","application.process.binary":"teams-for-linux"}}"#;
        let monitor = r#"{"source":8,"properties":{"application.process.id":"42","application.process.binary":"teams-for-linux"}}"#;
        let outputs = dir.path().join("outputs");
        fs::write(&outputs, format!("[{mic},{monitor}]")).unwrap();
        let both = pulse.collect().unwrap();
        assert!(matches!(
            core.step(&both, now).as_slice(),
            [DetectorEvent::Started(_)]
        ));
        fs::write(&outputs, format!("[{monitor}]")).unwrap();
        let remaining = pulse.collect().unwrap();
        assert!(
            core.step(&remaining, now + Duration::from_secs(1))
                .is_empty()
        );
        assert!(matches!(
            core.step(&remaining, now + Duration::from_secs(3))
                .as_slice(),
            [DetectorEvent::Ended(_)]
        ));
        assert!(remaining.capturing.is_empty());
        assert_eq!(both.capturing.len(), 1);
        assert_eq!(both.capturing[0].pid, 41);
    }

    #[test]
    fn monitor_relationship_takes_precedence_over_the_source_name() {
        let sources = parse_sources(
            "Source #1\nName: conference.monitor\nMonitor of Sink: n/a\nSource #2\nName: playback\nMonitor of Sink: speakers\n",
        );
        assert!(matches!(sources.get(&1), Some(SourceKind::Input)));
        assert!(matches!(sources.get(&2), Some(SourceKind::Monitor)));
    }

    #[test]
    fn playback_monitor_is_ignored_in_text_fallback() {
        let (dir, mut pulse) = fake_pactl();
        fs::write(
            dir.path().join("text"),
            r#"Source Output #51
    Source: 8
    Properties:
        application.process.id = "42"
Source Output #52
    Source: 7
    Properties:
        application.process.id = "41"
"#,
        )
        .unwrap();
        let streams = pulse.streams().unwrap();
        assert_eq!(streams.len(), 1);
        assert_eq!(streams[0].pid, 41);
    }

    #[test]
    fn playback_monitor_lookup_failure_is_not_mic_evidence() {
        let (dir, mut pulse) = fake_pactl();
        fs::remove_file(dir.path().join("sources")).unwrap();
        fs::write(dir.path().join("outputs"), "[]").unwrap();
        assert!(pulse.streams().unwrap().is_empty());
        fs::write(
            dir.path().join("outputs"),
            r#"[{"source":8,"properties":{"application.process.id":"42"}}]"#,
        )
        .unwrap();
        assert!(pulse.streams().is_err());
    }

    #[test]
    fn source_cache_is_reused_until_a_listing_fails() {
        let (dir, mut pulse) = fake_pactl();
        let outputs = dir.path().join("outputs");
        let mic = r#"[{"source":7,"properties":{"application.process.id":"41"}}]"#;
        fs::write(&outputs, mic).unwrap();
        assert_eq!(pulse.streams().unwrap().len(), 1);
        fs::remove_file(dir.path().join("sources")).unwrap();
        assert_eq!(pulse.streams().unwrap().len(), 1);
        fs::write(
            &outputs,
            r#"[{"source":9,"properties":{"application.process.id":"41"}}]"#,
        )
        .unwrap();
        assert!(pulse.streams().is_err());
        fs::write(&outputs, mic).unwrap();
        assert!(pulse.streams().is_err());
    }

    #[test]
    fn pactl_json() {
        let json = br#"[
          {"index":51,"source":"7","driver":"PipeWire","corked":false,"properties":{"application.name":"ZOOM VoiceEngine","application.process.id":"4242","application.process.binary":"zoom","media.name":"RecordStream"}},
          {"index":52,"source":7,"corked":true,"properties":{"application.process.id":"77","application.process.binary":"chrome"}},
          {"index":53,"source":7,"corked":false,"properties":{"application.name":"no pid"}}
        ]"#;
        let streams = parse_json(json).unwrap();
        assert_eq!(
            streams,
            vec![(
                7,
                CaptureStream {
                    pid: 4242,
                    process_name: "zoom".into(),
                    app_name: Some("ZOOM VoiceEngine".into()),
                    ancestors: Vec::new(),
                    ancestor_pids: Vec::new(),
                }
            )]
        );
        assert!(parse_json(b"not json").is_err());
    }

    #[test]
    fn pactl_text() {
        let text = "Source Output #51\n\tDriver: PipeWire\n\tSource: 7\n\tCorked: no\n\tProperties:\n\t\tapplication.name = \"Slack\"\n\t\tapplication.process.id = \"901\"\n\t\tapplication.process.binary = \"slack\"\n\nSource Output #52\n\tSource: 7\n\tCorked: yes\n\tProperties:\n\t\tapplication.process.id = \"5\"\n\t\tapplication.process.binary = \"firefox\"\n";
        let streams = parse_text(text);
        assert_eq!(streams.len(), 1);
        let (source, stream) = &streams[0];
        assert_eq!(*source, 7);
        assert_eq!(stream.pid, 901);
        assert_eq!(stream.process_name, "slack");
        assert_eq!(stream.app_name.as_deref(), Some("Slack"));
    }
}
