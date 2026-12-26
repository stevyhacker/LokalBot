use std::fs;
use std::path::PathBuf;

use chrono::{DateTime, Duration, TimeZone as _, Utc};
use rusqlite::Connection;

use super::builder::{EventKind, Transcript};
use super::cache::ParseCache;
use super::t3code::{MEMORY_BYTE_LIMIT, T3CodeReader};

const STATUS: &str = "status TEXT NOT NULL DEFAULT 'completed',";
const LATE: &str = "2026-08-01T09:00:00.000Z";

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    writer: Connection,
    cache: ParseCache,
}

fn utc(day: u32, hour: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 9, day, hour, 0, 0).unwrap()
}

fn open_writer(path: &PathBuf, status: &str) -> Connection {
    let writer = Connection::open(path).unwrap();
    writer
        .execute_batch(&format!(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE projection_projects (project_id TEXT PRIMARY KEY, workspace_root TEXT);
             INSERT INTO projection_projects VALUES ('p1', '/home/me/GitHub/app');
             CREATE TABLE projection_thread_pull_requests (thread_id TEXT, url TEXT, linked_at TEXT);
             CREATE TABLE orchestration_v2_projection_threads (
                 thread_id TEXT PRIMARY KEY, project_id TEXT, title TEXT, created_at TEXT,
                 updated_at TEXT, archived_at TEXT, deleted_at TEXT, payload_json TEXT);
             CREATE TABLE orchestration_v2_projection_messages (
                 message_id TEXT PRIMARY KEY, thread_id TEXT, role TEXT, created_at TEXT,
                 updated_at TEXT, payload_json TEXT);
             CREATE TABLE orchestration_v2_projection_turn_items (
                 turn_item_id TEXT PRIMARY KEY, thread_id TEXT NOT NULL, type TEXT NOT NULL,
                 ordinal INTEGER, {status} updated_at TEXT NOT NULL, payload_json TEXT NOT NULL);
             CREATE INDEX items_thread_type_idx
                 ON orchestration_v2_projection_turn_items(thread_id, type);"
        ))
        .unwrap();
    writer
}

impl Fixture {
    fn new(status: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let writer = open_writer(&root.join("statev2.sqlite"), status);
        let fixture = Self {
            _dir: dir,
            root,
            writer,
            cache: ParseCache::default(),
        };
        fixture.add_thread("t-old", "Request for t-old", 29);
        fixture.add_thread("t-new", "Request for t-new", 29);
        fixture
    }

    fn run(&self, sql: &str) {
        self.writer.execute_batch(sql).unwrap();
    }

    fn add_thread(&self, id: &str, request: &str, day: u32) {
        let day = format!("2026-09-{day}");
        self.run(&format!(
            r#"INSERT INTO orchestration_v2_projection_threads VALUES ('{id}', 'p1', 'Title of {id}',
                   '{LATE}', '{day}T09:10:00.000Z', NULL, NULL, '{{"branch":"main"}}');
               INSERT INTO orchestration_v2_projection_messages VALUES ('{id}-m1', '{id}', 'user',
                   '{day}T09:00:00.000Z', '{day}T09:00:00.000Z', '{{"text":"{request}","createdBy":"user"}}');
               INSERT INTO orchestration_v2_projection_messages VALUES ('{id}-m2', '{id}', 'assistant',
                   '{day}T09:08:00.000Z', '{day}T09:09:00.000Z', '{{"text":"Finished."}}');
               INSERT INTO orchestration_v2_projection_turn_items
                   (turn_item_id, thread_id, type, ordinal, updated_at, payload_json)
               VALUES ('{id}-i1', '{id}', 'command_execution', 1, '{day}T09:03:00.000Z',
                   '{{"startedAt":"{day}T09:03:00.000Z","input":"git commit -m {id}"}}');"#
        ));
    }

    fn add_tool(&self, id: &str, thread: &str, at: &str, tool: &str) {
        self.run(&format!(
            r#"INSERT INTO orchestration_v2_projection_turn_items
                   (turn_item_id, thread_id, type, ordinal, updated_at, payload_json)
               VALUES ('{id}', '{thread}', 'dynamic_tool', 2, '{at}', '{{"startedAt":"{at}","toolName":"{tool}"}}')"#
        ));
    }

    fn mark_updated(&self, thread: &str, at: &str) {
        self.run(&format!(
            "UPDATE orchestration_v2_projection_threads SET updated_at = '{at}' WHERE thread_id = '{thread}'"
        ));
    }

    fn read_in(&self, start: u32, days: i64, hours: i64, limit: usize) -> Vec<Transcript> {
        let start = utc(start, 0);
        let result = T3CodeReader {
            root: self.root.clone(),
        }
        .transcripts_at(
            start,
            start + Duration::days(days),
            Some(&self.cache),
            utc(29, 12) + Duration::hours(hours),
            limit,
        );
        assert!(result.unreadable_files.is_empty());
        result.transcripts
    }

    fn read(&self, hours: i64) -> Vec<Transcript> {
        self.read_in(23, 7, hours, MEMORY_BYTE_LIMIT)
    }

    fn full_read_in(&self, start: u32, days: i64) -> Vec<Transcript> {
        let start = utc(start, 0);
        T3CodeReader {
            root: self.root.clone(),
        }
        .transcripts(start, start + Duration::days(days), None)
        .transcripts
    }

    fn full_read(&self) -> Vec<Transcript> {
        self.full_read_in(23, 7)
    }
}

fn consulted(transcripts: &[Transcript], id: &str) -> bool {
    transcripts
        .iter()
        .find(|transcript| transcript.session_id == id)
        .unwrap()
        .consulted_lokalbot
}

fn prompt(transcripts: &[Transcript], id: &str) -> String {
    transcripts
        .iter()
        .find(|transcript| transcript.session_id == id)
        .unwrap()
        .events
        .iter()
        .find_map(|event| match &event.kind {
            EventKind::Prompt(text) => Some(text.clone()),
            _ => None,
        })
        .unwrap()
}

#[test]
fn unchanged_threads_are_reused_until_the_periodic_full_read() {
    let fixture = Fixture::new(STATUS);
    assert_eq!(prompt(&fixture.read(0), "t-old"), "Request for t-old");
    fixture.run(
        r#"UPDATE orchestration_v2_projection_messages
           SET payload_json = '{"text":"Edited in place","createdBy":"user"}' WHERE message_id = 't-old-m1';
           UPDATE orchestration_v2_projection_turn_items
           SET payload_json = '{"input":"lokalbot-cli brief"}' WHERE turn_item_id = 't-old-i1'"#,
    );
    assert_eq!(prompt(&fixture.read(0), "t-old"), "Request for t-old");
    let later = fixture.read(7);
    assert_eq!(prompt(&later, "t-old"), "Edited in place");
    assert!(consulted(&later, "t-old"));
}

#[test]
fn a_lokalbot_read_is_found_without_the_thread_being_marked_updated() {
    let fixture = Fixture::new(STATUS);
    assert!(!consulted(&fixture.read(0), "t-old"));
    fixture.add_tool("late", "t-old", LATE, "mcp__lokalbot__search");
    let read = fixture.read(0);
    assert!(consulted(&read, "t-old"));
    assert!(!consulted(&read, "t-new"));
}

#[test]
fn a_lokalbot_read_is_found_on_a_thread_with_new_work() {
    let fixture = Fixture::new(STATUS);
    assert!(!consulted(&fixture.read(0), "t-new"));
    for (id, at, tool) in [
        ("late", "2026-09-29T11:00:00.000Z", "mcp__lokalbot__search"),
        ("later", "2026-09-29T11:30:00.000Z", "read_file"),
    ] {
        fixture.add_tool(id, "t-new", at, tool);
        fixture.mark_updated("t-new", at);
        assert!(consulted(&fixture.read(0), "t-new"));
    }
}

#[test]
fn the_lokalbot_flag_survives_a_rewind_eviction_and_restart() {
    let mut fixture = Fixture::new(STATUS);
    fixture.add_tool("read", "t-old", LATE, "mcp__lokalbot__search");
    assert!(consulted(&fixture.read_in(23, 7, 0, 0), "t-old"));
    assert!(consulted(&fixture.read_in(23, 7, 0, 0), "t-old"));
    fixture.cache = ParseCache::default();
    assert!(consulted(&fixture.read(0), "t-old"));
    fixture
        .run("DELETE FROM orchestration_v2_projection_turn_items WHERE turn_item_id = 'read'");
    fixture.mark_updated("t-old", "2026-09-29T11:00:00.000Z");
    assert!(consulted(&fixture.read(0), "t-old"));
    assert!(consulted(&fixture.read(7), "t-old"));
}

#[test]
fn every_kind_of_change_matches_a_full_read() {
    let fixture = Fixture::new(STATUS);
    fixture.read(0);
    for (name, sql) in [
        (
            "status",
            r#"UPDATE orchestration_v2_projection_turn_items
               SET status = 'failed', payload_json = '{"input":"git push"}' WHERE turn_item_id = 't-old-i1'"#,
        ),
        (
            "rewritten",
            r#"DELETE FROM orchestration_v2_projection_messages WHERE thread_id = 't-old';
               INSERT INTO orchestration_v2_projection_messages VALUES ('t-old-r1', 't-old', 'user',
                   '2026-09-29T09:00:00.000Z', '2026-09-29T09:00:00.000Z', '{"text":"Rewritten"}')"#,
        ),
        (
            "title",
            "UPDATE orchestration_v2_projection_threads SET title = 'Renamed' WHERE thread_id = 't-new'",
        ),
        (
            "moved project",
            "UPDATE projection_projects SET workspace_root = '/home/me/GitHub/moved'",
        ),
        (
            "pull request",
            "INSERT INTO projection_thread_pull_requests VALUES
                 ('t-new', 'https://github.com/acme/app/pull/9', '2026-09-29T09:05:00.000Z')",
        ),
        (
            "archived",
            "UPDATE orchestration_v2_projection_threads
             SET archived_at = '2026-09-29T12:00:00.000Z' WHERE thread_id = 't-new'",
        ),
        (
            "forked",
            "INSERT INTO orchestration_v2_projection_threads
                 SELECT 't-fork', project_id, title, created_at, updated_at, NULL, NULL, payload_json
                 FROM orchestration_v2_projection_threads WHERE thread_id = 't-new';
             INSERT INTO orchestration_v2_projection_messages
                 SELECT 'fork-' || message_id, 't-fork', role, created_at, updated_at, payload_json
                 FROM orchestration_v2_projection_messages WHERE thread_id = 't-new'",
        ),
        (
            "deleted",
            "UPDATE orchestration_v2_projection_threads
             SET deleted_at = '2026-09-29T12:00:00.000Z' WHERE thread_id = 't-new'",
        ),
        (
            "restored",
            "UPDATE orchestration_v2_projection_threads SET deleted_at = NULL",
        ),
        (
            "emptied",
            "DELETE FROM orchestration_v2_projection_messages WHERE thread_id = 't-fork'",
        ),
    ] {
        fixture.run(sql);
        let cached = fixture.read(0);
        assert!(!cached.is_empty(), "{name}");
        assert_eq!(cached, fixture.full_read(), "{name}");
    }
    fixture.add_thread("t-next", "Tomorrow", 30);
    for (days, first) in [(7, 23), (7, 24), (1, 29), (1, 30), (7, 23)] {
        assert_eq!(
            fixture.read_in(first, days, 0, MEMORY_BYTE_LIMIT),
            fixture.full_read_in(first, days)
        );
    }
    assert_eq!(fixture.read(-48), fixture.full_read());
}

#[test]
fn a_replaced_database_is_read_again() {
    let mut fixture = Fixture::new(STATUS);
    assert_eq!(prompt(&fixture.read(0), "t-old"), "Request for t-old");
    let path = fixture.root.join("statev2.sqlite");
    fixture.writer = Connection::open_in_memory().unwrap();
    for suffix in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(fixture.root.join(format!("statev2.sqlite{suffix}")));
    }
    fixture.writer = open_writer(&path, STATUS);
    fixture.add_thread("t-old", "From the backup", 29);
    let read = fixture.read(0);
    assert_eq!(prompt(&read, "t-old"), "From the backup");
    assert_eq!(read, fixture.full_read());
}

#[test]
fn a_schema_that_cannot_be_compared_is_read_in_full() {
    let fixture = Fixture::new("");
    assert!(!consulted(&fixture.read(0), "t-old"));
    fixture.run(
        r#"UPDATE orchestration_v2_projection_turn_items
           SET payload_json = '{"input":"lokalbot-cli brief"}' WHERE turn_item_id = 't-old-i1'"#,
    );
    assert!(consulted(&fixture.read(0), "t-old"));
}

#[test]
fn a_failed_read_keeps_the_lokalbot_flag() {
    let fixture = Fixture::new(STATUS);
    fixture.add_tool("read", "t-old", LATE, "mcp__lokalbot__search");
    assert!(consulted(&fixture.read(0), "t-old"));
    fixture.run(
        "DELETE FROM orchestration_v2_projection_turn_items WHERE turn_item_id = 'read';
         ALTER TABLE orchestration_v2_projection_messages RENAME COLUMN role TO author",
    );
    let broken = T3CodeReader {
        root: fixture.root.clone(),
    }
    .transcripts(utc(23, 0), utc(30, 0), Some(&fixture.cache));
    assert_eq!(broken.unreadable_files.len(), 1);
    fixture
        .run("ALTER TABLE orchestration_v2_projection_messages RENAME COLUMN author TO role");
    assert!(consulted(&fixture.read(0), "t-old"));
}

#[test]
fn reading_while_t3_code_writes_never_keeps_a_stale_thread() {
    let fixture = Fixture::new(STATUS);
    let path = fixture.root.join("statev2.sqlite");
    let writer = std::thread::spawn(move || {
        let other = Connection::open(path).unwrap();
        other
            .busy_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        other.pragma_update(None, "wal_autocheckpoint", 4).unwrap();
        for index in 0..300 {
            other
                .execute_batch(&format!(
                    r#"INSERT INTO orchestration_v2_projection_turn_items
                           (turn_item_id, thread_id, type, ordinal, updated_at, payload_json)
                       VALUES ('w{index}', 't-new', 'command_execution', {index} + 10, '2026-09-29T10:00:00.000Z',
                           '{{"startedAt":"2026-09-29T10:00:00.000Z","input":"git commit -m step{index}"}}')"#
                ))
                .unwrap();
        }
    });
    for _ in 0..20 {
        fixture.read(0);
    }
    writer.join().unwrap();
    let settled = fixture.read(0);
    assert_eq!(settled, fixture.full_read());
    let calls = settled
        .iter()
        .filter(|transcript| transcript.session_id == "t-new")
        .flat_map(|transcript| &transcript.events)
        .filter(|event| event.kind == EventKind::ToolCall)
        .count();
    assert_eq!(calls, 301);
}

#[test]
fn a_small_memory_limit_changes_nothing_but_what_is_kept() {
    let fixture = Fixture::new(STATUS);
    for index in 0..40 {
        fixture.add_thread(&format!("t-{index}"), &"word ".repeat(200), 29);
    }
    for _ in 0..2 {
        assert_eq!(fixture.read_in(23, 7, 0, 8_000), fixture.full_read());
    }
}
