use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicUsize, Ordering};
use std::time::Duration;

use rusqlite::Connection;
use serde_json::{Value, json};
use tempfile::TempDir;

use super::{Host, Phone, fast_tuning};
use crate::messages::Message;
use crate::server::resume::{Position, Resume, Step};
use crate::server::store::{HostStore, KEPT_SNAPSHOTS};
use crate::wire::{PREFACE_SESSION, RawConn, session_handshake};
use crate::{ClientConfig, SyncClient};

const NEVER: usize = usize::MAX;

struct Rng(u64);

impl Rng {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }

    fn text(&mut self, bytes: usize) -> String {
        (0..bytes)
            .map(|_| char::from(b'a' + self.below(26) as u8))
            .collect()
    }
}

struct Link {
    port: u16,
    target: Arc<AtomicU16>,
    budget: Arc<AtomicUsize>,
    delivered: Arc<AtomicUsize>,
    connections: Arc<AtomicUsize>,
    closed: Arc<AtomicBool>,
}

impl Link {
    fn new(target: u16) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let link = Self {
            port: listener.local_addr().unwrap().port(),
            target: Arc::new(AtomicU16::new(target)),
            budget: Arc::new(AtomicUsize::new(NEVER)),
            delivered: Arc::default(),
            connections: Arc::default(),
            closed: Arc::default(),
        };
        let (target, budget) = (Arc::clone(&link.target), Arc::clone(&link.budget));
        let (delivered, closed) = (Arc::clone(&link.delivered), Arc::clone(&link.closed));
        let connections = Arc::clone(&link.connections);
        std::thread::spawn(move || {
            while let Ok((phone, _)) = listener.accept() {
                if closed.load(Ordering::SeqCst) {
                    return;
                }
                let Ok(host) = TcpStream::connect(("127.0.0.1", target.load(Ordering::SeqCst)))
                else {
                    continue;
                };
                delivered.store(0, Ordering::SeqCst);
                connections.fetch_add(1, Ordering::SeqCst);
                let (from_phone, to_host) = (phone.try_clone().unwrap(), host.try_clone().unwrap());
                std::thread::spawn(move || {
                    forward(from_phone, to_host, NEVER, &AtomicUsize::new(0));
                });
                let (budget, delivered) = (budget.load(Ordering::SeqCst), Arc::clone(&delivered));
                std::thread::spawn(move || forward(host, phone, budget, &delivered));
            }
        });
        link
    }

    fn cut_after(&self, bytes: usize) {
        self.budget.store(bytes, Ordering::SeqCst);
    }

    fn delivered(&self) -> usize {
        self.delivered.load(Ordering::SeqCst)
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
    }
}

fn forward(mut from: TcpStream, mut to: TcpStream, budget: usize, delivered: &AtomicUsize) {
    let mut buffer = [0u8; 4096];
    let mut left = budget;
    while left > 0 {
        let room = left.min(buffer.len());
        let Ok(count @ 1..) = from.read(&mut buffer[..room]) else {
            break;
        };
        if to.write_all(&buffer[..count]).is_err() {
            break;
        }
        left -= count;
        delivered.fetch_add(count, Ordering::SeqCst);
    }
    let _ = from.shutdown(Shutdown::Both);
    let _ = to.shutdown(Shutdown::Both);
}

struct Rig {
    dir: PathBuf,
    key: Vec<u8>,
    host: Option<Host>,
    link: Link,
    phone: Phone,
    phone_key: Vec<u8>,
    old_host: bool,
    old_phone: bool,
}

impl Rig {
    fn new(fill: impl FnOnce(&Host)) -> Self {
        let key = crate::generate_static_key().private_key;
        let host = Host::at(TempDir::new().unwrap(), key.clone(), 0).unwrap();
        small_batches(&host);
        fill(&host);
        let link = Link::new(host.server.bound_port());
        let phone_key = crate::generate_static_key().private_key;
        let phone = Phone::with_key(phone_key.clone());
        phone.client.pair(host.offer()).unwrap();
        let public_key = host.server.public_key();
        phone.client.pair_with_key(&public_key, link.port).unwrap();
        forget_last_address(&phone);
        Self {
            dir: host._dir.path().to_owned(),
            key,
            host: Some(host),
            link,
            phone,
            phone_key,
            old_host: false,
            old_phone: false,
        }
    }

    fn restart_phone(&mut self) {
        self.phone.client = SyncClient::new(ClientConfig {
            db_path: self.phone_path().to_string_lossy().into_owned(),
            device_id: self.phone.device_id.clone(),
            device_name: "Test iPad".into(),
            platform: "ipados".into(),
            static_private_key: self.phone_key.clone(),
        })
        .unwrap();
        self.phone.client.set_tuning(fast_tuning());
    }

    fn phone_path(&self) -> PathBuf {
        self.phone.dir.path().join("companion.sqlite")
    }

    fn host(&self) -> &Host {
        self.host.as_ref().unwrap()
    }

    fn stop(&mut self) -> TempDir {
        let host = self.host.take().unwrap();
        host.server.stop();
        let Host { server, _dir, .. } = host;
        drop(server);
        _dir
    }

    fn start(&mut self, dir: TempDir) {
        assert_eq!(dir.path(), self.dir);
        let host = Host::at(dir, self.key.clone(), 0).unwrap();
        small_batches(&host);
        self.link
            .target
            .store(host.server.bound_port(), Ordering::SeqCst);
        self.host = Some(host);
    }

    fn cut_sync(&self, bytes: usize) -> bool {
        self.cut_sync_during(bytes, |_| {})
    }

    fn cut_sync_during(&self, bytes: usize, changes: impl FnOnce(&Host) + Send) -> bool {
        self.link.cut_after(bytes);
        let marker = self.marker().filter(|_| self.old_phone);
        let (host, phone) = (host_db(&self.dir), self.phone_path());
        if self.old_host {
            run(&host, "UPDATE sync_snapshots SET seq = -seq");
        }
        if self.old_phone {
            run(&phone, "DELETE FROM meta WHERE key = 'resume'");
        }
        let finished = std::thread::scope(|scope| {
            let host = self.host();
            scope.spawn(move || changes(host));
            self.phone.client.sync(vec![]).is_ok()
        });
        if self.old_host {
            run(&host, "DELETE FROM sync_snapshots WHERE seq > 0");
            run(&host, "UPDATE sync_snapshots SET seq = -seq");
        }
        if self.old_phone {
            run(&phone, "DELETE FROM meta WHERE key = 'resume'");
        }
        if let Some(marker) = marker {
            Connection::open(&phone)
                .unwrap()
                .execute("INSERT INTO meta VALUES ('resume', ?1)", [marker])
                .unwrap();
        }
        finished
    }

    fn full_sync(&self) -> usize {
        self.link.connections.store(0, Ordering::SeqCst);
        assert!(self.cut_sync(NEVER));
        self.link.delivered()
    }

    fn assert_not_replayed(&self, context: &str) {
        assert_eq!(self.link.connections.load(Ordering::SeqCst), 1, "{context}");
    }

    fn assert_same_library(&self, context: &str) {
        let uncut = Phone::paired(self.host());
        uncut.client.sync(vec![]).unwrap();
        let expected = rows(&uncut.dir.path().join("companion.sqlite"));
        assert_eq!(rows(&host_db(&self.dir)), expected, "{context}: the host");
        let phone = rows(&self.phone_path());
        assert_eq!(expected.len(), phone.len(), "{context}: record counts");
        for (expected, phone) in expected.iter().zip(&phone) {
            assert_eq!(expected, phone, "{context}");
        }
    }

    fn marker(&self) -> Option<String> {
        phone_db(&self.phone)
            .query_row("SELECT value FROM meta WHERE key = 'resume'", [], |row| {
                row.get(0)
            })
            .ok()
    }

    fn holds(&self, key: &str) -> bool {
        self.phone
            .client
            .meetings(None, None, 0)
            .unwrap()
            .iter()
            .any(|row| row.contains(key))
    }
}

fn small_batches(host: &Host) {
    let mut tuning = fast_tuning();
    tuning.batch_bytes = 16 * 1024;
    host.server.set_tuning(tuning);
}

fn run(path: &Path, sql: &str) {
    Connection::open(path).unwrap().execute(sql, []).unwrap();
}

fn phone_db(phone: &Phone) -> Connection {
    Connection::open(phone.dir.path().join("companion.sqlite")).unwrap()
}

fn forget_last_address(phone: &Phone) {
    phone_db(phone)
        .execute("DELETE FROM meta WHERE key = 'last_address'", [])
        .unwrap();
}

fn host_db(dir: &Path) -> PathBuf {
    dir.join("companion/companion.sqlite")
}

type Row = (String, String, i64, i64, bool, String, Value);

fn rows(path: &Path) -> Vec<Row> {
    let db = Connection::open(path).unwrap();
    let mut statement = db
        .prepare(
            "SELECT kind, key, version, seq, deleted, sort_key, body FROM records ORDER BY kind, key",
        )
        .unwrap();
    statement
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                serde_json::from_str(&row.get::<_, String>(6)?).unwrap(),
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn put_meeting(host: &Host, id: &str, day: usize, text: &str) {
    let body = json!({
        "id": id,
        "title": id,
        "startedAt": format!("2026-{:02}-{:02}T09:00:00.000Z", 1 + day / 28, 1 + day % 28),
        "summaryMarkdown": text,
        "actions": [],
    });
    host.server
        .publish("meeting".into(), id.into(), body.to_string())
        .unwrap();
}

fn put_other(host: &Host, kind: &str, key: &str, text: &str) {
    let body = json!({ "id": key, "meetingId": key, "text": text, "segments": [] });
    host.server
        .publish(kind.into(), key.into(), body.to_string())
        .unwrap();
}

fn meetings(host: &Host, count: usize, bytes: usize) {
    let mut rng = Rng(7);
    for i in 0..count {
        put_meeting(host, &format!("m{i:03}"), i, &rng.text(bytes));
    }
}

fn change_something(host: &Host, rng: &mut Rng) {
    let id = format!("m{:03}", rng.below(90));
    let bytes = 50 + rng.below(6000);
    match rng.below(8) {
        0..=2 => {
            let day = rng.below(330);
            put_meeting(host, &id, day, &rng.text(bytes));
        }
        3 => {
            host.server.remove("meeting".into(), id).unwrap();
        }
        4 => put_other(host, "transcript", &id, &rng.text(bytes)),
        5 => {
            host.server.remove("transcript".into(), id).unwrap();
        }
        6 => put_other(host, "person", &id, &rng.text(bytes)),
        _ => {
            host.server.remove("person".into(), id).unwrap();
        }
    }
}

#[test]
fn a_connection_that_keeps_dropping_still_finishes_the_first_sync() {
    let rig = Rig::new(|host| meetings(host, 100, 4000));
    let total = {
        let whole = Phone::paired(rig.host());
        whole.client.sync(vec![]).unwrap().received as usize * 4000
    };
    let mut attempts = 1;
    while !rig.cut_sync(total * 2 / 5) {
        attempts += 1;
        assert!(attempts <= 5, "the sync never finishes");
    }
    assert!(attempts > 2, "the link was cut");
    rig.assert_same_library("after the cuts");
    assert_eq!(rig.marker(), None);
    let status = rig.phone.client.status().unwrap();
    assert_eq!(status.cursor, rig.host().server.current_seq().unwrap());
}

#[test]
fn a_cut_during_the_last_batch_repeats_only_that_batch() {
    let rig = Rig::new(|host| meetings(host, 60, 4000));
    let whole = Rig::new(|host| meetings(host, 60, 4000)).full_sync();
    assert!(!rig.cut_sync(whole - 2000));
    assert!(rig.marker().is_some());
    let rest = rig.full_sync();
    assert!(rest < 40 * 1024, "{rest} of {whole} bytes were sent again");
    rig.assert_same_library("after a cut in the last batch");
}

#[test]
fn a_new_meeting_does_not_wait_for_the_rest_of_an_interrupted_sync() {
    let rig = Rig::new(|host| meetings(host, 100, 4000));
    assert!(!rig.cut_sync(120_000));
    put_meeting(rig.host(), "brand-new", 330, "just recorded");
    host_removes(&rig, "m099");
    assert!(!rig.cut_sync(40_000));
    assert!(rig.holds("brand-new"));
    assert!(!rig.holds("m099"));
    assert!(!rig.cut_sync(60_000));
    rig.full_sync();
    rig.assert_not_replayed("an intact position");
    rig.assert_same_library("after the backlog");
}

fn host_removes(rig: &Rig, id: &str) {
    let host = rig.host();
    assert!(host.server.remove("meeting".into(), id.into()).unwrap());
}

fn change_sharing(host: &Host, rng: &mut Rng) {
    let kind = ["meeting", "transcript", "person"][rng.below(3)];
    let shared = host.server.record_keys(kind.into()).unwrap();
    let keep = rng.below(3);
    for (i, key) in shared.into_iter().enumerate() {
        if keep == 0 || i % (keep + 1) != 0 {
            host.server.remove(kind.into(), key).unwrap();
        }
    }
}

#[test]
fn random_cuts_changes_and_restarts_match_an_uncut_sync() {
    for seed in 1..=12u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut rig = Rig::new(|host| {
            for i in 0..60 {
                let bytes = 50 + rng.below(6000);
                put_meeting(host, &format!("m{i:03}"), rng.below(330), &rng.text(bytes));
            }
        });
        let versions_change = seed > 4;
        rig.old_host = seed % 4 == 1 || seed % 4 == 3;
        rig.old_phone = seed % 4 == 2 || seed % 4 == 3;
        for _ in 0..12 {
            for _ in 0..rng.below(6) {
                change_something(rig.host(), &mut rng);
            }
            if rng.below(6) == 0 {
                change_sharing(rig.host(), &mut rng);
            }
            if rng.below(4) == 0 {
                let dir = rig.stop();
                rig.start(dir);
                rig.old_host ^= versions_change && rng.below(2) == 0;
            }
            if rng.below(4) == 0 {
                rig.restart_phone();
                rig.old_phone ^= versions_change && rng.below(2) == 0;
            }
            let budget = 2_000 + rng.below(150_000);
            let mut racing = Rng(rng.0 ^ 0xFF);
            rig.cut_sync_during(budget, move |host| {
                for _ in 0..racing.below(25) {
                    std::thread::sleep(Duration::from_micros(racing.below(1500) as u64));
                    change_something(host, &mut racing);
                }
            });
        }
        rig.full_sync();
        rig.assert_not_replayed(&format!("seed {seed}"));
        rig.assert_same_library(&format!("seed {seed}"));
    }
}

#[test]
fn a_restored_host_library_does_not_skip_what_changed_since() {
    for backup_holds_the_mark in [false, true] {
        let mut rig = Rig::new(|host| meetings(host, 100, 4000));
        if backup_holds_the_mark {
            assert!(!rig.cut_sync(200_000));
        }
        let dir = rig.stop();
        let live = host_db(dir.path());
        let backup = dir.path().join("backup.sqlite");
        Connection::open(&live)
            .unwrap()
            .execute("VACUUM INTO ?1", [backup.to_str().unwrap()])
            .unwrap();
        rig.start(dir);
        for i in 0..5 {
            put_meeting(rig.host(), &format!("m{i:03}"), i, "edited before the cut");
        }
        if !backup_holds_the_mark {
            assert!(!rig.cut_sync(200_000));
        }
        assert!(rig.marker().is_some());

        let dir = rig.stop();
        for suffix in ["-wal", "-shm"] {
            let _ = std::fs::remove_file(live.with_file_name(format!("companion.sqlite{suffix}")));
        }
        std::fs::copy(&backup, &live).unwrap();
        rig.start(dir);
        for i in 80..100 {
            put_meeting(rig.host(), &format!("m{i:03}"), i, "edited after restoring");
        }
        rig.full_sync();
        rig.assert_same_library("after restoring the host");
    }
}

#[test]
fn a_recreated_host_library_is_sent_from_the_start() {
    let mut rig = Rig::new(|host| meetings(host, 100, 4000));
    assert!(!rig.cut_sync(200_000));
    let dir = rig.stop();
    let devices: Vec<(String, String, String, Vec<u8>, String)> = {
        let db = Connection::open(host_db(dir.path())).unwrap();
        db.prepare("SELECT device_id, name, platform, public_key, paired_at FROM devices")
            .unwrap()
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            })
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    std::fs::remove_dir_all(dir.path().join("companion")).unwrap();
    let mut fresh = HostStore::open(&host_db(dir.path())).unwrap();
    for (id, name, platform, key, at) in devices {
        fresh.add_device(&id, &name, &platform, &key, &at).unwrap();
    }
    drop(fresh);
    rig.start(dir);
    for i in 0..150 {
        put_meeting(rig.host(), &format!("n{i:03}"), 200, "from the new library");
    }
    rig.full_sync();
    for i in 0..150 {
        assert!(rig.holds(&format!("n{i:03}")), "n{i:03}");
    }
}

fn set_marker(rig: &Rig, marker: &str) {
    let changed = phone_db(&rig.phone)
        .execute("UPDATE meta SET value = ?1 WHERE key = 'resume'", [marker])
        .unwrap();
    assert_eq!(changed, 1);
}

fn edited(marker: &str, path: &str, value: Value) -> String {
    let mut marker: Value = serde_json::from_str(marker).unwrap();
    *marker.pointer_mut(path).unwrap() = value;
    marker.to_string()
}

#[test]
fn a_damaged_position_that_still_parses_loses_nothing() {
    for (path, value) in [
        ("/steps/0/upto/sortKey", json!("2025-01-01T09:00:00.000Z")),
        ("/steps/0/upto/sortKey", json!("")),
        ("/steps/0/upto/seq", json!(0)),
        ("/steps/0/snapshot", json!(8)),
        ("/steps/0/snapshot", json!(5000)),
        ("/steps/0/mark", json!("other")),
    ] {
        let mut rig = Rig::new(|host| meetings(host, 100, 4000));
        assert!(!rig.cut_sync(200_000));
        assert_eq!(rig.phone.client.status().unwrap().cursor, 0);
        set_marker(&rig, &edited(&rig.marker().unwrap(), path, value));
        rig.restart_phone();
        for sync in ["first", "second"] {
            rig.full_sync();
            rig.assert_same_library(&format!("{path}, {sync} sync"));
        }
        assert_eq!(rig.marker(), None);
    }
}

#[test]
fn a_damaged_position_that_is_cut_again_loses_nothing() {
    let rig = Rig::new(|host| meetings(host, 100, 4000));
    assert!(!rig.cut_sync(200_000));
    let damaged = json!("2026-02-01T09:00:00.000Z");
    let marker = edited(&rig.marker().unwrap(), "/steps/0/upto/sortKey", damaged);
    set_marker(&rig, &marker);
    put_meeting(rig.host(), "newest", 330, &Rng(3).text(12_000));
    put_meeting(rig.host(), "second", 329, &Rng(4).text(12_000));
    assert!(!rig.cut_sync(20_000));
    assert_ne!(rig.marker().unwrap(), marker);
    rig.full_sync();
    rig.assert_same_library("after a second cut");
}

#[test]
fn a_position_that_does_not_match_the_phones_records_loses_nothing() {
    let rig = Rig::new(|host| meetings(host, 100, 4000));
    assert!(!rig.cut_sync(200_000));
    run(
        &rig.phone_path(),
        "DELETE FROM records WHERE key IN ('m099', 'm095')",
    );
    rig.full_sync();
    rig.assert_same_library("records missing from the phone");
    rig.full_sync();
    rig.assert_not_replayed("the second sync");
}

#[test]
fn a_restored_phone_library_continues_from_its_own_position() {
    let mut rig = Rig::new(|host| meetings(host, 100, 4000));
    assert!(!rig.cut_sync(100_000));
    let backup = rig.phone.dir.path().join("backup.sqlite");
    phone_db(&rig.phone)
        .execute("VACUUM INTO ?1", [backup.to_str().unwrap()])
        .unwrap();
    assert!(!rig.cut_sync(150_000));
    host_removes(&rig, "m099");
    put_meeting(rig.host(), "m098", 98, "edited after the backup");
    let newer = rig.marker().unwrap();
    for newer_marker in [false, true] {
        phone_db(&rig.phone)
            .execute_batch(&format!(
                "ATTACH '{}' AS backup;
                 DELETE FROM main.records; INSERT INTO main.records SELECT * FROM backup.records;
                 DELETE FROM main.meta; INSERT INTO main.meta SELECT * FROM backup.meta;",
                backup.display()
            ))
            .unwrap();
        if newer_marker {
            set_marker(&rig, &newer);
        }
        rig.restart_phone();
        for sync in ["first", "second"] {
            rig.full_sync();
            rig.assert_same_library(&format!("newer marker {newer_marker}, {sync} sync"));
        }
    }
}

#[test]
fn a_position_from_another_host_is_ignored() {
    let other = Rig::new(|host| meetings(host, 100, 4000));
    assert!(!other.cut_sync(200_000));
    let rig = Rig::new(|host| meetings(host, 100, 4000));
    assert!(!rig.cut_sync(60_000));
    set_marker(&rig, &other.marker().unwrap());
    rig.full_sync();
    rig.assert_not_replayed("another host's position");
    rig.assert_same_library("another host's position");
}

#[test]
fn records_a_restarted_phone_erases_do_not_count_as_missing() {
    let mut rig = Rig::new(|host| {
        host.server
            .store()
            .publish("reviewDocument", "r", &json!({}), "2027-01-01")
            .unwrap();
        meetings(host, 100, 4000);
    });
    assert!(!rig.cut_sync(200_000));
    rig.restart_phone();
    rig.full_sync();
    rig.assert_not_replayed("a removed kind");
}

#[test]
fn unpairing_pairing_again_and_removal_forget_the_position() {
    let rig = Rig::new(|host| meetings(host, 100, 4000));
    assert!(!rig.cut_sync(200_000));
    assert!(rig.marker().is_some());
    rig.phone.client.pair(rig.host().offer()).unwrap();
    assert_eq!(rig.marker(), None);
    assert_eq!(rig.phone.client.meetings(None, None, 0).unwrap().len(), 0);

    let public_key = rig.host().server.public_key();
    let again = || {
        let phone = &rig.phone;
        phone
            .client
            .pair_with_key(&public_key, rig.link.port)
            .unwrap();
        forget_last_address(phone);
        assert!(!rig.cut_sync(200_000));
        assert!(rig.marker().is_some());
    };
    again();
    rig.phone.client.unpair().unwrap();
    assert_eq!(rig.marker(), None);

    again();
    let device_id = rig.phone.device_id.clone();
    rig.host().server.remove_device(device_id).unwrap();
    rig.link.cut_after(NEVER);
    assert!(rig.phone.client.sync(vec![]).is_err());
    assert_eq!(rig.marker(), None);
    assert_eq!(rig.phone.client.meetings(None, None, 0).unwrap().len(), 0);
}

#[test]
fn a_phone_that_does_not_ask_gets_no_position() {
    let rig = Rig::new(|host| meetings(host, 40, 4000));
    for (resume, expected) in [(None, false), (Some(String::new()), true)] {
        let (channel, mut inbox) = rig.phone.client.connect_raw().unwrap();
        channel
            .send(&Message::Hello {
                protocol_version: 1,
                schema_version: 1,
                device_id: rig.phone.device_id.clone(),
                cursor: 0,
                purpose: "sync".into(),
                resume,
                deflate: false,
            })
            .unwrap();
        let mut received = 0;
        loop {
            if let Message::Records {
                items,
                done,
                resume,
                ..
            } = inbox.recv(&channel, &fast_tuning(), None).unwrap()
            {
                received += items.len();
                assert_eq!(resume.is_some(), expected && !done);
                if done {
                    break;
                }
            }
        }
        assert_eq!(received, 40);
        channel.close();
    }
}

#[test]
fn a_record_newer_than_the_snapshot_does_not_move_the_cursor_past_it() {
    let key = crate::generate_static_key();
    let private_key = crate::keys::key_array(&key.private_key, "test key").unwrap();
    let public_key = crate::keys::key_array(&key.public_key, "test key").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let host = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let tuning = fast_tuning();
        let mut conn = RawConn::new(stream, &tuning).unwrap();
        assert_eq!(conn.recv_packet().unwrap(), vec![PREFACE_SESSION]);
        let mut handshake = session_handshake(&private_key, None).unwrap();
        conn.read_handshake(&mut handshake).unwrap();
        conn.write_handshake(&mut handshake).unwrap();
        let (channel, mut inbox) = conn
            .into_channel(handshake.into_transport_mode().unwrap())
            .unwrap();
        inbox.recv(&channel, &tuning, None).unwrap();
        for json in [
            r#"{"type":"welcome","macName":"Mac","serverTime":"","manifest":null}"#,
            r#"{"type":"records","items":[{"kind":"person","key":"p","version":2,"seq":9}],"lastSeq":7,"done":true}"#,
        ] {
            channel.send_json(json.as_bytes()).unwrap();
        }
        while inbox.recv(&channel, &tuning, None).is_ok() {}
    });
    let phone = Phone::new();
    phone.client.pair_with_key(&public_key, port).unwrap();
    assert_eq!(phone.client.sync(vec![]).unwrap().cursor, 7);
    host.join().unwrap();
}

fn position(sort_key: &str, seq: u64) -> Position {
    Position {
        sort_key: sort_key.into(),
        rank: 1,
        seq,
    }
}

#[test]
fn a_position_covers_only_unchanged_records_up_to_it() {
    let step = |snapshot, upto| Step {
        snapshot,
        mark: "m".into(),
        upto,
    };
    let first = Resume::default().advanced(step(100, position("2026-05", 50)));
    assert!(first.covers(&position("2026-05", 50)));
    assert!(first.covers(&position("2026-06", 1)));
    assert!(!first.covers(&position("2026-06", 101)));
    assert!(!first.covers(&position("2026-05", 49)));
    assert!(!first.covers(&position("2026-04", 60)));

    let second = first.advanced(step(110, position("2026-08", 105)));
    assert!(second.covers(&position("2026-06", 1)));
    assert!(second.covers(&position("2026-09", 103)));
    assert!(!second.covers(&position("2026-06", 103)));

    let third = second.advanced(step(120, position("2026-01", 3)));
    assert_eq!(third.steps.len(), 1);

    let mut many = first;
    for i in 0..40u64 {
        many = many.advanced(step(200 + i, position("2027", 900 - i)));
        assert!(many.steps.len() <= 8);
        assert!(many.covers(&position("2026-06", 1)));
    }
}

#[test]
fn a_record_that_moves_while_it_is_sent_keeps_its_place_in_the_list() {
    let host = Host::empty();
    meetings(&host, 10, 100);
    let listed = host.server_store().catch_up(0, None).unwrap();
    assert_eq!(listed.keys[2].key, "m007");
    put_meeting(&host, "m007", 0, "moved to the oldest day");
    let mut store = host.server_store();
    let sent = store.envelopes(&listed.keys[..3]).unwrap();
    let (upto, moved) = sent.last().unwrap();
    assert_eq!(moved.seq, 11);
    let step = Step {
        snapshot: listed.snapshot,
        mark: store.mark_snapshot(listed.snapshot).unwrap(),
        upto: (*upto).clone(),
    };
    store.remove("meeting", "m000").unwrap();
    let token = listed.resume.advanced(step).token();
    let rest = store.catch_up(0, token.as_deref()).unwrap().keys;
    let mut rest: Vec<&str> = rest.iter().map(|changed| changed.key.as_str()).collect();
    rest.sort_unstable();
    let expected: Vec<String> = (0..8).map(|i| format!("m{i:03}")).collect();
    assert_eq!(rest, expected);
}

#[test]
fn only_marks_this_host_library_still_keeps_are_accepted() {
    let host = Host::new();
    let store = host.server_store();
    let seq = store.current_seq().unwrap();
    let mark = store.mark_snapshot(seq).unwrap();
    assert_eq!(store.mark_snapshot(seq).unwrap(), mark);
    let token = |mark: &str| {
        let upto = store.changed_keys(0, seq).unwrap()[9].position.clone();
        let step = Step {
            snapshot: seq,
            mark: mark.into(),
            upto,
        };
        Resume { steps: vec![step] }.token().unwrap()
    };
    let sent = |token: &str| store.catch_up(0, Some(token)).unwrap().keys.len();
    assert_eq!(sent(&token(&mark)), 9);
    for bad in [&token("other"), "", "{}", "[1]", "{\"steps\":[]}"] {
        assert_eq!(sent(bad), 19, "{bad}");
    }
    for later in 1..=KEPT_SNAPSHOTS as u64 {
        store.mark_snapshot(seq + later).unwrap();
    }
    assert_eq!(sent(&token(&mark)), 19);
}
