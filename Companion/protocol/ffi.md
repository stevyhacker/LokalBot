# `lokalbot-sync` API (UniFFI)

The crate exposes this surface through UniFFI proc-macros to Swift (module
`LokalBotSync`) and Kotlin (package `me.dotenv.lokalbot.sync`). All calls are
blocking and thread-safe; call them off the main thread. Record bodies cross
the boundary as JSON strings in the shapes of [records.md](records.md), so
both apps decode them with their own `Codable` / kotlinx.serialization models.

Errors are one enum, `SyncError`, with variants carrying a `message`:
`Io`, `Protocol`, `Crypto`, `Storage`, `NotPaired`, `Unreachable`,
`Interrupted`, `PairingRejected`, `PairingExpired`, `Revoked`, `InvalidInput`.

## Shared

```text
fn generate_static_key() -> StaticKey            // { private_key: bytes(32), public_key: bytes(32) }
fn public_key_for(private_key: bytes) -> bytes   // X25519 public key
fn key_fingerprint(public_key: bytes) -> string  // first 16 hex chars of SHA-256, used in Bonjour TXT
fn local_addresses() -> [string]                 // this machine's private LAN + Tailscale IPs (address-filter ranges, no loopback)
fn parse_pairing_payload(payload: string) -> PairingInfo   // { mac_name, mac_key_b64, addresses, port, expires_at }
fn protocol_version() -> u32                     // 1
```

## On-device speech

The `phone-asr` build feature adds local calls without changing the wire
protocol. `default_phone_language` maps a device locale to a supported choice.
`phone_speech_setup` takes a local directory, a preferred language code, an
optional recording path and a `CancelToken`. The result lists the available
languages, the status of the TinyLID detector and an optional speech pack.
Omit the path to select the preferred language directly. Supply a finished
AAC recording to detect its language on the device. If the detector needs
files, or speech is insufficient, uncertain or unsupported, the pack is
absent. Never start a download based on a detection result alone.

Each status gives a code, the languages in the pack, the rounded download
size and HTTPS sources still needed. An empty source list means the model
and shared Silero voice detector passed verification. Pass the status code
and temporary files in source order to `install_phone_pack`, then delete the
temporary files. If installation fails, request fresh status before retrying.
A verified file may already be installed. Download only the remaining
sources in the new list. Use `remove_phone_pack` with the same code to remove the
model. The reserved code `auto` identifies TinyLID for installation and
removal. Silero stays until all speech packs and TinyLID are gone.

Before scanning for language changes, check the detector status from
`phone_speech_setup`. If files are missing, ask the user before installing
them with the detector's status code. Once its source list is empty, call
`scan_phone_languages` with
the directory, recording path, preferred language and a `CancelToken`.
The returned `PhoneLanguageScan` stores the sections in memory. Show its
`languages()` in order of first appearance. If empty, offer manual selection.
Otherwise ask `next_pack(cancel)` for the next missing pack. After the user
chooses to install it, repeat that check on the same scan until it returns
no pack. Call `transcribe(cancel)` on the scan to save one transcript.
Release the scan on dismissal. A new recording requires a new scan.

`transcribe_on_device` takes a specific language code, checks the files
again, reads a finished AAC recording and returns the text. An empty result
means no speech was detected. `phone_transcript` reads a saved preview
while the recording exists. Installation and transcription also accept a
`CancelToken`. All paths are app-private.

### Live dictation

Create a `PhoneDictation(directory, language, vocabulary)` off the UI
thread after the selected pack is installed. One session holds the speech
lock until it finishes or cancels. Vocabulary is optional. Separate phrases
with commas or line breaks. The decoder takes up to 64 nonempty phrases
of at most 128 UTF-8 bytes each.

Feed mono little-endian buffers with `push_pcm16` at 16 kHz or
`push_float32` at the supplied sample rate. A false return means capture
must stop. The worker has a bounded queue and rejects a session that falls
behind. Replace the live text with each `preview()` because the decoder can
revise recent words. Stop the microphone before calling `finish()` off the
UI thread. It drains accepted buffers and returns the entire final text,
which can be empty for silence. Use `cancel()` to abandon an interrupted
session. No call in this flow accepts a recording path or creates a sidecar.

## Local meeting export

`render_meeting_share(meeting: MeetingShare, format: ShareFormat, include_attribution: bool) -> MeetingShareContent`
formats display fields supplied by the caller. It returns the final text, a
suggested filename for Markdown and HTML, and a Markdown preview for HTML.
The caller supplies notes or transcript turns only when selected. Empty
content has no filename and cannot be shared. This function operates entirely
on its arguments and adds no records or operations to the sync protocol.

## Host (Mac): `SyncServer`

```text
constructor SyncServer.new(config: ServerConfig, delegate: ServerDelegate) -> SyncServer
  ServerConfig { db_path: string, mac_name: string, static_private_key: bytes, port: u16 }

start()                         // bind 0.0.0.0:port and [::]:port, apply the address filter, serve on background threads
stop()                          // close the listener and every session
is_running() -> bool
bound_port() -> u16
set_loopback_only(loopback_only: bool)   // 127.0.0.1 and ::1 only, for development hosts and tests; applies at the next start(), which fails if 127.0.0.1 is taken on that port

publish(kind: string, key: string, body_json: string) -> bool   // true if the record changed (new version + seq), pushed live to connected clients
remove(kind: string, key: string) -> bool                       // tombstone; true if it existed
set_manifest(body_json: string)                                 // publish(manifest, library, …)
record_keys(kind: string) -> [string]                           // live (non-deleted) keys, for reconciling deletions
current_seq() -> u64

begin_pairing(addresses: [string]) -> PairingOffer  // { qr_payload, pairing_id, expires_at }; replaces any open offer
cancel_pairing()
paired_devices() -> [PairedDevice]  // { device_id, name, platform, paired_at, last_seen_at?, last_address? }
remove_device(device_id: string)    // forget its key; a live session gets `revoked` and closes
connected_device_ids() -> [string]

callback interface ServerDelegate {
  approve_pairing(device_name: string, platform: string) -> bool   // may block up to 120 s waiting for the person
  apply_op(op_json: string) -> OpOutcome                          // { status: "applied"|"unmatched"|"rejected", message? }; the Mac republishes affected records before returning
  ask(request_json: string, sink: AskSink)                        // run the question; stream through sink; may return before finishing
  devices_changed()                                               // pairing, removal, connect, disconnect
  accepts_recordings() -> bool                                    // false: a device keeps its recordings and sends no audio
  receive_recording(recording_json: string, file_path: string) -> UploadOutcome   // { status: "accepted"|"deferred"|"rejected", meeting_id?, message? }; see below
}

object AskSink { delta(text: string); done(result_json: string); failed(message: string) }
```

The host's database (`db_path`, under `<library>/companion/companion.sqlite`)
holds the published records, the change counter, paired devices, the keys of
removed devices and the ids of recordings that arrived. The records are derived
data, but deleting the database costs more than re-pairing and a full re-sync.
The host also forgets which devices it removed, so a removed device that
connects again is dropped during the handshake like a stranger, instead of
being told `revoked` ([protocol.md](protocol.md)), and keeps the copy it has.

`receive_recording` runs on its own thread once a recording is whole and its
checksum matches, and may take as long as it needs. `file_path` is an ADTS AAC
file the crate owns: read it, don't move it. Return `accepted` only once the
meeting is safely stored, because the device then deletes its copy. Use the
`id` in `recording_json` as the meeting's id, and answer `accepted` if that
meeting already exists, so a retry after a crash makes no duplicate.
`recording_json` is protocol.md's `recording` plus `id`, `byteCount`,
`deviceId`, `deviceName` and `platform`; the last three come from the pairing.
Partial files live in `uploads/` beside the database. They go when a device is
removed, or after 14 days without progress. The crate looks for those at `start`
and hourly while running; with sharing off it isn't running, so the app removes
the folder when sharing is off. The devices still have their copies.

## Client (phone/tablet): `SyncClient`

```text
constructor SyncClient.new(config: ClientConfig) -> SyncClient
  ClientConfig { db_path, device_id, device_name, platform, static_private_key: bytes }

// pairing and connection
pair(payload: string) -> PairedMac     // blocks until the person answers on the Mac; PairedMac { mac_name, mac_key_b64, addresses, port, paired_at }
paired_mac() -> PairedMac?
sync(extra_addresses: [string]) -> SyncReport   // connect, send queued ops, catch up, close. SyncReport { received, deleted, ops_applied, cursor, address, finished_at }
sync_cancellable(extra_addresses: [string], cancel: CancelToken) -> SyncReport
unpair()                                // erase the store, recordings and pairing (local only); see Recordings
status() -> SyncStatus                  // { paired, last_sync_at?, last_address?, cursor, pending_ops, mac_name? }

// changes from the phone
set_action_status(meeting_id, action_id, status: string)   // queues an action.setStatus op and applies it to the local copy as pending
rename_meeting(meeting_id, title: string)

// recordings (see below)
begin_recording(title: string?) -> RecordingInfo      // the row and where the recorder writes; needs a paired Mac
begin_recording_at(title: string?, started_at: string?) -> RecordingInfo  // same, preserving an explicit ISO-8601 start time when migrating unpaired recordings
finish_recording(id, duration_seconds: f64) -> RecordingInfo  // ready to send; an empty file removes it and fails with InvalidInput
recover_recordings() -> u32                           // at launch, never while recording: keeps what a dead app wrote; returns how many
discard_recording(id)                                 // deletes the row and the file, whatever its state
set_recording_title(id, title)
retry_recording(id)                                   // failed -> waiting
recordings() -> [RecordingInfo]                       // newest first
upload_recordings(extra_addresses: [string], listener: UploadListener) -> UploadReport   // { uploaded, waiting, failed }
upload_recordings_cancellable(extra_addresses: [string], listener: UploadListener, cancel: CancelToken) -> UploadReport

// questions
ask(request_json: string, extra_addresses: [string], listener: AskListener) -> string   // blocks; returns the result JSON; saves it to ask history
ask_cancellable(request_json: string, extra_addresses: [string], listener: AskListener, cancel: CancelToken) -> string
queue_question(request_json: string)    // keep for the next time the Mac is reachable; the same requestId replaces it
queued_questions() -> [string]          // request JSON, oldest first
ask_history(limit: u32) -> [string]     // [{ request, result }] newest first
ask_exchanges(request_ids: [string]) -> [string]     // saved exchanges in request order, missing IDs omitted

object CancelToken { new() -> CancelToken; cancel(); is_cancelled() -> bool }
callback interface AskListener { on_delta(text: string) }
callback interface UploadListener { on_progress(recording_id: string, sent_bytes: u64, total_bytes: u64) }
```

`RecordingInfo { id, title, state, started_at, duration_seconds?, byte_count,
sent_bytes, message?, file_path }`. `state` is `recording`, `waiting`, `failed`
or `uploaded`.

The platform records: an ADTS AAC stream, written straight to `file_path` so
that a crash loses only the last moments. The crate owns the rest of the trip:
`upload_recordings` sends every `waiting` recording oldest first, resuming where
an earlier attempt stopped, and deletes each file once the Mac confirms it. It
holds no lock that `sync` or `ask` need, and it returns at once when nothing
waits or another pass is running. It fails with `Unreachable` when no address
answers and `Io` when the connection drops; either way the recordings stay
`waiting`. `message` says what's holding one up. An `uploaded` row stays listed
until its meeting arrives in a sync, or for 7 days if it never does. `id` is
the UUID of that meeting.

`unpair` erases recordings with everything else while paired. Being revoked
erases the library and the pairing but keeps recordings that haven't reached a
Mac, because they exist nowhere else, and `pair` keeps them too, so pairing again
sends them. With no pairing `unpair` leaves them as well, and the app offers to
discard them. A row deleted during an upload stops it, and the Mac makes no
meeting of what it got. Files live in `recordings/` beside the database.

Queued questions leave the queue only through `ask`: once the Mac answers
(`askDone`), `ask` saves the answer to the history and removes the queued
question with the same `requestId`, in one step. A failure (`askFailed`, a
timeout) or an unreachable Mac leaves it queued. `sync` never sends queued
questions; after a sync the app asks each one itself.

When the connection drops after the Mac has the question, `ask` queues the
question itself and fails with `Interrupted`. The Mac keeps answering (see
protocol.md, Flow for `purpose: "ask"`), so asking the same request again
picks the answer up: the text so far arrives as the first delta, so an app
showing a partial answer starts it over from that delta. An answer picked up
twice is saved once.

```text
// reads (JSON bodies from records.md; lists are newest first)
manifest() -> string?
meetings(from_day: string?, to_day: string?, limit: u32) -> [string]   // limit 0: all of them
meeting(id: string) -> string?
transcript(meeting_id: string) -> string?
days(limit: u32) -> [string]                 // day keys that have a record, newest first; limit 0: all of them
day(date: string) -> string?
actions(filter: ActionFilter) -> [string]    // ActionRow JSON, see below
people() -> [string]
person(id: string) -> string?
projects() -> [string]
project(id: string) -> string?
search(query: string, limit: u32) -> [SearchHit]   // { kind, key, meeting_id?, title, snippet, at?, date? }

// sample library ("Try it without a computer")
import_records(envelopes_json: string) -> u32      // array of envelopes, e.g. fixtures/sample-library.json; marks the store as sample data
is_sample() -> bool
```

`ActionFilter { mine_only: bool, status: string? ("open"|"done"|"deferred"),
owner_unclear_only: bool, due_before: string? (YYYY-MM-DD) }`.

`ActionRow` JSON:
`{ "meetingId", "meetingTitle", "meetingStartedAt", "action": Action, "pending": bool, "syncNote"? }`,
sorted overdue first, then by `dueDate` ascending (none last), then by meeting
start descending. `pending` is true while a local status change waits for the
Mac.

`syncNote` is there when the Mac answered that change with `unmatched` or
`rejected` (protocol.md, `opResult`):
`{ "status", "requestedStatus", "at", "message"? }`, with the Mac's reason in
`message`. The store has put the status back by then, so an app shows the note
or the change just disappears. The note goes when the status is changed on the
device again, or when a newer version of the meeting arrives.

`meeting` and `meetings` return the same two as keys of the store's own on each
action that has them: `"pending": true` and `"syncNote"`. Neither is part of the
record the Mac sent (records.md), and `actions` moves them from the action to
its row.

`rename_meeting` updates the local meeting and its search index immediately.
For paired devices it queues a `meeting.rename` op. The latest unsent edit
replaces earlier unsent edits for the same meeting. The local meeting has
`titlePending` while it waits for the computer and `titleSyncFailed` if the
computer declines the edit. These flags are local to the device. Renaming
a sample meeting stays on the device.

Search uses SQLite FTS5 (unicode61, with the same CJK substring fallback as the
Mac) over meeting titles, summaries, notes, actions, decisions, transcript
segments and digests. `at` is the segment start for transcript hits.
