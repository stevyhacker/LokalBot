# 0017. Phone and tablet companion and sync

- Status: Accepted
- Date: 2026-11-20

## Context

The Android and iOS companion apps pair with the Mac app or the Windows and Linux app, keep a copy of what the person shares, ask questions about it and send recordings back to become meetings. On the computer, the Mac's `LokalBot/Services/Companion/` and the engine's `companion` module decide what is shared, while the Rust `lokalbot-sync` crate holds the listener, Noise sessions and pairing, and the sync core the phones run. These decisions were moved here from code comments when the code stopped carrying comments ([ADR 0001](0001-code-carries-no-comments.md)).

## Turning sharing on

### Nothing listens, is announced or is built while sharing is off

Everything for paired devices exists only while Settings → Phones & tablets is on. Turning it on starts a listener for paired devices on the local network and Tailscale; with it off nothing listens, nothing is announced and no record is built. `lokalbot-sync` holds the listener, Noise sessions and pairing, and the `companion` module decides what is shared (`builder`, `publisher`, `ask`, `ops`, `recordings`, with `host` running the lifecycle).

Where: `LinuxWindows/crates/lokalbot-app/src/pages/settings/devices.rs`, `LinuxWindows/crates/lokalbot-engine/src/companion/mod.rs`.

### Only the interactive app shares with devices

Only the app itself follows the sharing setting. Tools and examples that start the engine never listen.

Where: `LinuxWindows/crates/lokalbot-app/src/bridge.rs` (`bridge::start`), `LinuxWindows/crates/lokalbot-engine/src/companion/mod.rs` (`CompanionCommand::Enable`).

## Network and discovery

### The computer advertises a neutral name, never its owner

The listener is advertised as `_lokalbot._tcp` with the neutral instance name `LokalBot-XXXX` and the key fingerprint in its TXT record, so paired devices recognize the computer without learning who owns it. Phones browse with Bonjour and NSD and read the Windows and Linux advertisement as they read the Mac's. The Mac uses the DNS-SD API directly, because the listener itself lives in the sync host.

Where: `LinuxWindows/crates/lokalbot-engine/src/companion/advertise.rs`, `LokalBot/Services/Companion/CompanionPairing.swift` (`CompanionBonjourAdvertiser`).

### Only loopback, private, link-local and Tailscale addresses may connect

Both the host and the sync client enforce the address filter (`is_allowed_peer`), which accepts loopback, private LAN, link-local, IPv6 ULA (Tailscale's `fd7a:115c:a1e0::/48` included) and Tailscale/CGNAT `100.64.0.0/10`. IPv4-mapped IPv6 addresses are unwrapped before the check. The client filters every resolved socket before dialing and `net::connect` refuses any disallowed socket. Pairing payload parsing also rejects any payload containing a public IP, non-canonical IP literal or public hostname, allowing only permitted IP literals and local/Tailscale names (`localhost`, `.local`, `.ts.net`, `.home.arpa`).

Where: `LinuxWindows/crates/lokalbot-sync/src/net.rs` (`is_allowed_peer`, `is_allowed_pairing_address`, `resolve`, `connect`), `LinuxWindows/crates/lokalbot-sync/src/pairing.rs` (`Payload::parse`), `LinuxWindows/crates/lokalbot-sync/src/client/mod.rs` (`connections`), `Companion/ios/LokalBotCompanionKit/Sources/LokalBotCompanionKit/Models/PairingPayload.swift`, `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/pairing/PairingLink.kt`.

### Android does not expose `lokalbot://pair` to web browsers

Pairing happens through the in-app QR scanner or by pasting a link, matching iOS (which registers no `lokalbot://` URL scheme). Android keeps `ACTION_VIEW` with `CATEGORY_DEFAULT` so local `adb shell am start` end-to-end tests can launch pairing, but drops `CATEGORY_BROWSABLE` so web pages cannot trigger drive-by pairing flows on a shared local network.

Where: `Companion/android/app/src/main/AndroidManifest.xml`.

### A loopback host always serves 127.0.0.1

Every loopback host (the tests, the engine's development host, the example host) hands out 127.0.0.1, so IPv4 must be served: a host on `[::1]` alone would send phones to whatever else holds 127.0.0.1 on that port, and pairing would fail as if the code were wrong. `[::1]` is extra, for clients that resolve `localhost`, and may be missing. IPv4 and IPv6 ephemeral ports are handed out separately, so with port 0 another port is tried when the one `[::1]` got is taken on 127.0.0.1; a fixed port taken on 127.0.0.1 is an error.

Where: `LinuxWindows/crates/lokalbot-sync/src/server/mod.rs` (`bind_loopback`).

### Discovery hands the sync core addresses only, IPv4 first; the key proves the Mac

Android finds paired Macs with NSD (Bonjour) and passes the resolved "host:port" strings to the Rust core; the Mac's key, not its address, proves it is the right Mac. IPv4 is preferred because link-local IPv6 needs a scope the Rust core can't use.

Where: `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/sync/MacDiscovery.kt` (`MacDiscovery`, `MacDiscovery.toMac`).

### Android background sync skips metered networks unless they are Tailscale

WorkManager can't require "unmetered or VPN", so the background worker waits for any network and skips metered connections that aren't Tailscale (a VPN on Android).

Where: `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/sync/SyncWork.kt` (`SyncWorker`).

## Pairing, keys and removal

### The device checks the Mac's key before revealing its own

In pairing, the client verifies the Mac's key before it sends its own key in the last message.

Where: `LinuxWindows/crates/lokalbot-sync/src/client/mod.rs` (`SyncClient::pair_over`).

### A key the computer never paired learns nothing

A session from a key the computer never paired learns nothing, not even that it reached LokalBot.

Where: `LinuxWindows/crates/lokalbot-sync/src/server/session.rs` (`serve_session`).

### A pairing code still goes to the computer up to 120 s past its expiry

The sync core allows 120 s (`EXPIRY_GRACE_SECS`) past the expiry on the device's clock and leaves the rest to the computer, whose clock decides. The Android and iOS checks before it allow the same, so a phone that runs fast doesn't refuse a code the computer would take.

Where: `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/pairing/PairingLink.kt` (`EXPIRY_GRACE_SECONDS`), `Companion/ios/LokalBotCompanionKit/Tests/LokalBotCompanionKitTests/PairingAndMarkdownTests.swift` (`PairingPayloadTests.aCodeJustPastItsExpiryStillGoesToTheComputer`).

### A pairing code never reaches a log

An open pairing offer's code holds a one-time secret, so it is never logged.

Where: `LinuxWindows/crates/lokalbot-engine/src/companion/mod.rs` (`CompanionPairing`).

### Android wraps its device key with a Keystore key and keeps it out of backups

The long-term X25519 private key is encrypted with an AES-GCM key that never leaves the Android Keystore (StrongBox when the device has one, falling back to TEE/software Keystore on both `StrongBoxUnavailableException` and `ProviderException`). Reads, writes and erasure are synchronized and write through a unique temporary file before moving into place. A provider or general security failure gets one retry and leaves the pairing and database intact if it persists. Only the vault can identify a permanently invalidated key, failed authentication tag or malformed envelope. In these cases, while paired, `AppContainer` preserves any held unsent recordings, erases the unreadable vault and device id, and returns to unpaired mode so the user can pair again instead of staying stuck.

Where: `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/security/DeviceKeyVault.kt` (`DeviceKeyVault`), `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/AppContainer.kt` (`openPaired`, `recoverFromUnreadableKey`).

### Removing a device revokes its key; the device erases its key and id even when unsent recordings stay

Removing a device forgets it and remembers its key as revoked, so a later session from it (sync, upload, interactive Ask, or queued Ask) is told to erase its copy. Both iOS and Android immediately erase the static private key and device id on unpair and revocation even when unsent recordings remain on disk, so re-pairing always generates a fresh identity while keeping those recordings for upload. On iOS, `ClientSlot` clears the in-memory `SyncClient` atomically with `DeviceIdentity.reset()` so a failed Keychain recreation cannot retain a revoked key in memory.

Where: `LinuxWindows/crates/lokalbot-sync/src/server/store.rs` (`HostStore.remove_device`), `LinuxWindows/crates/lokalbot-sync/src/client/mod.rs` (`SyncClient::finish`), `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/AppContainer.kt` (`AppContainer.eraseAfterRevocation`), `Companion/ios/LokalBotCompanionKit/Sources/LokalBotCompanionKit/Platform/DeviceIdentity.swift` (`ClientSlot`), `Companion/ios/App/Platform/RustStore.swift`.

## What reaches a device

### Records carry only declared, display-ready fields

The record types are the allowlist: a field reaches a phone only if it is declared there, and the builder picks every field with pure reads from display-ready sources. No record carries attendee emails, speaker evidence, calendar identity links, screenshot paths, OCR or screen text, agenda or meeting links, Dream memory or Personal Context, and a test fails if any one leaks. Dream memory is not even read, so its projects and review notes stay on the Mac and only tracked projects and recurring topics remain. On the Mac the builder runs off the main actor, with `activity` a read-only connection owned by the calling thread.

Where: `LinuxWindows/crates/lokalbot-engine/src/companion/builder.rs`, `LinuxWindows/crates/lokalbot-engine/src/companion/records.rs`, `LokalBot/Services/Companion/CompanionRecordBuilder.swift` (`CompanionRecordBuilder`), `LokalBot/Services/Companion/CompanionLibrary.swift` (`CompanionLibrary.load`), `LokalBotTests/Services/Companion/CompanionRecordBuilderTests.swift` (`testNoRecordContainsExcludedData`).

### Record JSON follows one set of conventions

Records are schema version 1 (`Companion/protocol/records.md`, `CompanionRecords.swift`). Optional fields are omitted, never `null`; instants are ISO 8601 UTC strings with milliseconds; calendar days are `YYYY-MM-DD` in the computer's time zone; offsets inside a meeting are seconds from the start of its audio. `Companion/protocol/fixtures/schema-edge-cases.json` exercises omitted optional fields (including `DayDigest.generatedAt`), `syncNote` metadata, and unknown `AnswerLocation` values (which both clients treat as `remote`, never `mac`), and is decoded by the Mac, Rust, iOS and Android test suites to prevent schema drift. Unset `DataClasses` default to all off on both clients.

Where: `LinuxWindows/crates/lokalbot-engine/src/companion/records.rs`, `Companion/protocol/fixtures/schema-edge-cases.json`.

### Day Digests reach phones without the evidence log or screen citations

The raw evidence log, which quotes screen text and window titles, stays on the computer, and screen citations become the time of the moment they point at.

Where: `LinuxWindows/crates/lokalbot-engine/src/companion/builder.rs` (`shareable_digest`), `LokalBot/Services/Companion/CompanionRecordBuilder.swift` (`CompanionDigestText`).

### People and projects for a device come only from meetings it may see

What is shared with a paired device reaches no further than the meetings it may see, so its people and projects are built from only those.

Where: `LinuxWindows/crates/lokalbot-core/src/projects.rs` (`build_people_and_projects_from`).

## Ask from a device

### Device questions use only the classes the person shares

Questions from paired devices use the same Ask agent, Think engine and remote-inference approvals as Ask on the computer. Tools are limited to meetings, plus the Timeline's activity summary only when window titles are shared too, because it names windows. Screen search, Files, Dream memory and Personal Context are never used, whatever Ask on the Mac allows.

Where: `LinuxWindows/crates/lokalbot-engine/src/companion/ask.rs`, `LokalBot/Services/Companion/CompanionAskResponder.swift` (`CompanionAskResponder`), `LokalBotTests/Services/Companion/CompanionAskResponderTests.swift` (`CompanionAskResponder.scopes`).

### An empty shared set means no meetings, never no limit

To Ask an empty list means "all meetings", so when nothing is shared the tools get an id no meeting has. A new install's library holds only the sample meeting, so nothing is shared; the empty set once reached the tools as "no limit", and a phone's question was answered from the sample.

Where: `LinuxWindows/crates/lokalbot-engine/src/companion/ask.rs` (`AskResponder::answer`), `LokalBotTests/Services/Companion/CompanionAskResponderTests.swift` (`testALibraryWithNothingSharedAnswersFromNoMeeting`).

### Device questions read only the meetings and days the device was sent

The shared copy leaves out the sample meeting and a meeting still being recorded, so questions from a device don't read them either, even with all history shared. The Timeline tool takes any day the model names, so with a history window a day before it comes back empty-handed: that activity was never sent to the device.

Where: `LokalBotTests/Services/Companion/CompanionAskResponderTests.swift` (`testToolsReachOnlySharedMeetingsWithAllHistory`, `testActivityBeforeTheSharedWindowIsNotRead`).

### The day or meeting a question is about is where the answer starts, not a limit

Only the shared window limits a device question. When the day limited it, "Ask about today" on a tablet once answered "the library has only one meeting".

Where: `LinuxWindows/crates/lokalbot-engine/src/companion/ask.rs` (`AskResponder::answer`).

### An answer outlives the connection that asked for it

A device that disconnects doesn't stop its answer: the computer keeps it in memory for the device to collect (`lokalbot-sync`'s `answers`), and only turning sharing off, or quitting, cancels it. On the device, a drop after the Mac has the question queues the question and fails with `Interrupted`; asking the same request again picks up the answer, with the text so far as the first delta.

Where: `LinuxWindows/crates/lokalbot-engine/src/companion/ask.rs`, `LinuxWindows/crates/lokalbot-sync/src/client/mod.rs` (`SyncClient::ask`), `Companion/ios/LokalBotCompanionKit/Sources/LokalBotCompanionKit/Data/CompanionStore.swift` (`CompanionStoreError.interrupted`).

## Recordings from devices

### Phones record ADTS AAC, never MP4 or M4A

Every ADTS frame carries its own header, so a killed process, a crash or a dead battery leaves a readable file that loses only the last moments; an MP4 or M4A container would need finishing on stop. On iOS, `AVAudioRecorder` writes ADTS because of the `.aac` extension and keeps recording with the screen locked or the app in the background (the `audio` background mode). The file stays on the phone until the Mac confirms it has it.

Where: `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/recording/MediaRecorderCapture.kt` (`MediaRecorderCapture`), `Companion/ios/App/Platform/AudioRecorderCapture.swift` (`AudioRecorderCapture`), `LinuxWindows/crates/lokalbot-sync/src/client/recordings.rs`.

### ADTS is decoded to the end, not to the guessed length

ADTS doesn't say how long it is. Symphonia's length is a guess from a few hundred frames and reading stops there, which would cut phone uploads short, so the stream is read to its end.

Where: `LinuxWindows/crates/lokalbot-audio/src/decode.rs` (`Stream::open`).

### Android records from `VOICE_RECOGNITION`, falling back to `MIC`

The Android compatibility rules hold `VOICE_RECOGNITION` to a flat response with noise reduction and automatic gain off by default, so the file keeps what the room said for the computer's transcription. What `MIC` does varies by maker; it is the fallback because not every device offers `VOICE_RECOGNITION`.

Where: `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/recording/MediaRecorderCapture.kt` (`MediaRecorderCapture.start`).

### Android starts the microphone service only while the app is visible

Android lets a microphone service start only while the app is visible.

Where: `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/recording/RecordingService.kt` (`RecordingService.start`).

### Cut-short recordings are recovered only at startup

Android keeps what an app that died while recording wrote, and returns how many. Recovery is never run while recording.

Where: `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/data/CompanionRepository.kt` (`CompanionRepository.recoverRecordings`).

### Uploads resume from the partial file's length

A partial file's length is how far an upload got, so a dropped connection resumes where it stopped. Nothing else about an upload is kept until it is whole.

Where: `LinuxWindows/crates/lokalbot-sync/src/server/uploads.rs`.

### Device-supplied ids never name files as they are

Device ids come from the device, so a device's folder of partial files is named by a hash of its id. An upload's id names a file and becomes the meeting's id, so only a UUID is accepted.

Where: `LinuxWindows/crates/lokalbot-sync/src/server/uploads.rs` (`device_directory`, `begin`).

### `accepted` is sent only once the whole meeting is on disk

A device deletes its copy once it hears `accepted`, so that answer waits until the meeting is stored on disk, not just in the cache, and all of the recording is there (a recording that starts loud and goes quiet imports whole). `rejected` is for what no retry can fix, and everything else is `deferred`.

Where: `LinuxWindows/crates/lokalbot-engine/src/companion/recordings.rs`, `LokalBot/Services/Companion/CompanionRecordingReceiver.swift` (`CompanionRecordingReceiver`), `LokalBot/Services/Meetings/MeetingImportService.swift` (`MeetingImportService.Plan.isOnlyCopy`), `LokalBotTests/Services/Meetings/MeetingImportServiceTests.swift` (`testARecordingThatStartsLoudAndGoesQuietImportsWhole`).

### A device recording becomes the microphone track, with no screen context

A recording whose id already has a meeting returns that meeting untouched. The device's microphone is the person's own, so it becomes the microphone track: their speech counts as theirs (on the Mac under "My microphone is me"), and other voices in the room are treated as the computer's microphone treats them, not as call participants. Like any import it takes no screen context, because the person wasn't at the computer.

Where: `LinuxWindows/crates/lokalbot-engine/src/library_ops.rs` (`import_device_recording`), `LokalBot/Services/Meetings/MeetingImportService.swift` (`MeetingImportService.importDeviceRecording`).

### Recording titles stay out of logs

The message for a received recording names it, so the title is kept out of the log.

Where: `LinuxWindows/crates/lokalbot-engine/src/companion/recordings.rs` (`receive`).

## Changes and the connection

### Changed records reach the device before an op's result

When a device's op is applied, the records it changed are sent before the op's result.

Where: `LinuxWindows/crates/lokalbot-engine/src/companion/host.rs` (`Delegate::apply_op`).

### An interrupted catch-up continues from a mark the host still holds

A first sync used to keep its position only at the end, so on a connection that dropped every few seconds it sent the same newest records each time and never finished. The host now sends a `resume` value with each batch, and the phone stores it in the same transaction as the records. Sending too much is harmless and skipping a record is not, so everything about it fails towards sending again:

- A position is a place in the newest-first list, taken from the list and not from the record as sent. A record edited while the list is being sent may already have moved, and its new place would skip the ones in between.
- A position covers only records whose `seq` is at or below its snapshot. Edits, moves and deletions raise `seq`, so they are always sent. New meetings also come first after a cut, instead of waiting behind the backlog; that is why a position can hold several steps, at most 8.
- Each snapshot has a random mark in the host's `sync_snapshots` table (the newest 64 are kept). A database ID would survive restoring an older copy, whose counter can later pass the snapshot with different records. A mark written at the snapshot cannot, because any copy that holds it also holds everything up to that snapshot. The phone's older `cursor` has no such mark, so a recreated or rolled-back library whose counter passes it can still skip records there. Marking it would mean a host write on every sync and overriding the phone's record versions; pairing again fixes it.
- The table also stores the order of record kinds, so a version that changes `KINDS` ignores older positions. A change to the comparison itself (`Position::cmp`) must do the same.

Marks show which snapshot a position belongs to, not that the position is right or that the phone holds the records before it. A damaged `sortKey` that still parsed once skipped 55 of 100 records and still moved the cursor. A checksum would catch damage but not an intact position beside the wrong records. So when the host skips anything, its last batch carries a digest of every record the phone should now hold after its cursor, and the phone compares it with its own table in the transaction that would move the cursor. A mismatch drops the position and sends everything after the cursor again, once, in the same sync. The digest covers `kind`, `key` and `seq`, not the body, because the phone edits bodies for pending renames.

At the end the cursor becomes the host's `lastSeq`. It used to take the highest `seq` seen, which could pass an edit made during the sync to a record that had already been sent.

Where: `LinuxWindows/crates/lokalbot-sync/src/server/resume.rs`, `LinuxWindows/crates/lokalbot-sync/src/server/store.rs` (`HostStore::catch_up`, `HostStore::mark_snapshot`), `LinuxWindows/crates/lokalbot-sync/src/client/store.rs` (`ClientStore::apply`).

### A phone's action op is matched by its text snapshot, never guessed

The sync server checks that the meeting is still published and has not been merged. Before matching an action or renaming a meeting, the desktop checks the current sharing settings, history window and meeting eligibility. This covers offline edits queued before the user withdrew access.

Action ids are content hashes, so reprocessing a meeting can change them while the phone still holds the old one. The op's text snapshot then finds the action when exactly one matches; anything else is reported back as unmatched.

Where: `LinuxWindows/crates/lokalbot-engine/src/companion/ops.rs` (`match_action`), `LokalBot/Services/Companion/CompanionOpApplier.swift` (`CompanionOpMatcher`).

### The publisher polls file stamps for writes no hook sees

Writes from other pages (notes, a new title, people and project choices) reach no change hook, so one stat per file finds them.

Where: `LinuxWindows/crates/lokalbot-engine/src/companion/publisher.rs` (`Publisher.check_for_changes`).

### A packet read gives up at an overall deadline

A peer that keeps sending a few bytes inside every read timeout cannot hold the caller past the deadline: the read returns `None` once it passes without a whole packet.

Where: `LinuxWindows/crates/lokalbot-sync/src/wire.rs` (`PacketReader.read_until`).

### A message's frames are written under one lock

Every thread that writes to an encrypted connection shares its sending half, and a message's frames are written under one lock so messages from different threads never interleave.

Where: `LinuxWindows/crates/lokalbot-sync/src/wire.rs` (`Channel`).

### Only a device's first sync is compressed, and never a record that changed since

Records travelled as plain JSON inside the encrypted channel, about three times the bytes they need, and a first sync over a slow connection waited for them. A phone with cursor 0 offers `deflate` in its `sync` hello, and the host sends `records` messages of 16 KiB or more as separate zlib streams, compressed before encryption. An older host ignores the offer and an older phone never makes it, so either one gets plain records.

Compressing before encrypting makes the encrypted length depend on the content as well as its size. The known attack on this (CRIME) needs text the attacker chose compressed next to a secret, and many observations while that text changes. The first part is possible here: an invitation's title, a page title when window titles are shared, or words said in a call can share a batch with private records. Limiting compression to first syncs isn't enough to rule out the second part, because someone on the network can cut a first sync again and again and change the text in between.

So the host decides from its own state. It stores its seq at a pairing's first sync (`sync_pairings`) and compresses a batch only if every record in it has a seq no higher than that. Any change gives a record a higher seq, so text that reacts to an observed length is never compressed, however often the sync is cut or the phone claims cursor 0. The host records the limit before sending `welcome`. A failed write ends that attempt before acknowledgment. Existing pairings get 0 on upgrade, so all their records stay plain.

A pairing has a local sequence number independent of its device ID. Approving a replacement closes the old sessions. An earlier connection can neither register against the replacement nor set its limit. A database trigger removes the pairing row whenever a device is deleted, even by an older host after a rollback. The next upgrade treats pairings made on that older host like other existing pairings.

What remains: someone who watches the traffic during a first sync learns roughly how repetitive each batch of the library is, on top of the exact plain lengths they could already see, and text they planted before that sync can influence those sizes.

The cost is that a large catch-up after the first sync, such as after weeks away, travels plain, and so do records the computer publishes only after the first sync has begun. Batches are not padded, because the sizes left to observe come from fixed content.

The level is 2. In a measurement on synthetic records it used about a third of level 6's CPU time for about 6% more bytes, so compressing doesn't hold up a sync on home Wi-Fi.

A phone refuses, rather than shortens, a message that expands past the 64 MiB limit for plain messages, because a shortened batch could look complete. It also refuses a compressed message it didn't offer to read; the host never offers, so it never expands anything a device sends.

Where: `LinuxWindows/crates/lokalbot-sync/src/server/store.rs` (`HostStore::first_sync_snapshot`), `LinuxWindows/crates/lokalbot-sync/src/server/session.rs` (`Worker::send_records`, `Worker::send_batch`), `LinuxWindows/crates/lokalbot-sync/src/wire.rs` (`Channel::send_bulk_json`, `inflate`, `FrameAssembler`), `LinuxWindows/crates/lokalbot-sync/src/client/mod.rs` (`SyncClient::hello`).

### Opening the sync stores clears removed Review Desk state

v0.15.0 briefly shipped an experimental Review Desk that published `reviewDocument` and `reviewFollowUp` records and queued `review:*` ops with a `review_op_failures` table on the phone. Opening `HostStore` tombstones any still-live legacy `reviewDocument` or `reviewFollowUp` rows so paired older apps withdraw them on the next sync, and opening `ClientStore` drops `review_op_failures` and deletes any leftover `reviewDocument`/`reviewFollowUp` rows and `review:*` queued ops so upgraded devices never keep retrying ops the host no longer accepts.

Where: `LinuxWindows/crates/lokalbot-sync/src/server/store.rs` (`HostStore::open`), `LinuxWindows/crates/lokalbot-sync/src/client/store.rs` (`ClientStore::open`).

## Phone and tablet apps

### Slow sync work never holds up the screens, uploads or Ask

The Rust sync core's calls block, so on iOS reads and local changes run on one serial queue and pairing, sync and unpairing on another, and a slow Mac never holds up the screens. Uploads get their own queue, because sending a long recording mustn't hold up syncing or Ask, and so does Ask, which the core lets run beside a sync: an answer can take minutes, and a new question mustn't wait for a sync or for a queued question's answer. For the same reason Android sends queued changes outside the sync lock, so a change made during an answer goes without waiting for it.

Where: `Companion/ios/App/Platform/RustStore.swift` (`RustStore`), `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/data/RustRepository.kt` (`RustRepository.sync`).

### A sync that changed nothing does not reload the screens

Every screen reads its records again when the library's revision changes, which costs more the larger the library is. A sync that brought nothing leaves the revision alone. The last sync time, sync errors and recording progress are observed on their own, so they still update.

A sync reloads when in doubt. Both apps reload when records arrived or were removed, when a change was waiting or was made while the sync ran (a refused change counts nowhere in the report), when the day or time zone moved, and on the first success after a failed or cancelled sync. That last rule is about correctness: a sync that stops halfway may already have stored records or removals, and the next one reports them as nothing new. An iOS background sync that stops halfway counts as failed too. iOS also compares the pairing, manifest, recordings and sync cursor with what it last showed.

On iOS, foreground and background syncs use the same rule. They check the sync report, whether edits were pending at the start and whether the library revision changed during sync. Pull to refresh always reloads, even when the sync brings nothing or fails. A recording update can trigger an earlier reload before a failing sync stores a deletion.

An iOS screen shows nothing when a read of the local copy fails, so it can't keep removed records. Screens therefore read through `CompanionSession.read`, which makes the next successful sync reload after a failed read. Only a reload clears that request, so a read that fails after a sync cleared it asks again.

Each iOS window has its own Ask conversation and draft. Saving an answer or queuing a question changes shared history independently of sync. Ask observes both library and history changes through `askRevision`, so other windows pick up those writes immediately while unrelated screens stay put. A history read that spans a change yields to the newer read, and reloading keeps local turns still in progress.

On iOS a new answer in any window can push a turn from the open conversation past the newest 500 exchanges. The next question includes up to six exchanges. When the page is full, Ask checks up to six missing request IDs from the selected conversation against the local store. An index on `ask_history.request_id` keeps that lookup independent of the size of the conversation list. Only records returned by the store for that conversation reappear. A failed read leaves just the missing IDs for a retry, and changing conversations clears those IDs. Android already keeps the active turns separate from its recent list.

Where: `Companion/ios/LokalBotCompanionKit/Sources/LokalBotCompanionKit/Data/CompanionSession.swift` (`refresh(changed:)`, `read`, `pullToRefresh`, `askRevision`), `Companion/ios/App/Screens/Ask/AskScreen.swift`, `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/data/ReloadGate.kt`, `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/data/RustRepository.kt` (`RustRepository.sync`).

### Phones show five destinations and a More page; Record is a button, not a menu item

A phone's bottom bar holds Today, Meetings, Actions, Ask and More on both systems. More is a page that lists Timeline, People, Projects and Settings, with Back returning to it, because a dropdown hid half the app behind an unlabelled icon. Recording starts from a visible button on Today and Meetings. Larger Android windows show every destination in the rail or the sidebar and have no More.

Where: `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/ui/LokalBotApp.kt`, `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/ui/more/MoreScreen.kt`, `Companion/ios/App/Navigation/RootView.swift`.

### Changing an action's status offers Undo instead of asking first

Ticking an action moves it out of the list, so a mistaken tap looks like a lost action. Each change of status shows what happened with **Undo**, which queues the opposite change like any other; it never removes a change already sent to the computer. The iOS toast stays 5 seconds, or 15 with VoiceOver on.

Where: `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/ui/components/ActionUndo.kt`, `Companion/ios/App/Screens/Shared/ActionUndoToast.swift`, `Companion/ios/LokalBotCompanionKit/Sources/LokalBotCompanionKit/Data/CompanionSession.swift` (`undoActionChange`).

### Whether more meetings exist is counted in returned rows

A page asks the store for `limit + 1` rows. A meeting this build can't read is left out and must not look like the end of the list, so whether more exist is counted in rows returned, not in rows decoded.

Where: `Companion/ios/LokalBotCompanionKit/Sources/LokalBotCompanionKit/Models/StoreTypes.swift` (`MeetingsPage.init(rows:limit:)`).

### The list of recorded days doesn't open the days

Timeline asks for up to ten years of day names on every load, so the store answers from the record keys and never reads a day's body. Reading them all, even only to check that they are valid JSON, grows with the whole library. The phone only stores bodies it has already parsed, so an unreadable one means the file was damaged; that day is listed and opens like a day with no record.

Where: `LinuxWindows/crates/lokalbot-sync/src/client/queries.rs` (`ClientStore::days`).

### Name colours use the Mac's hue formula

Android's name hue is the Mac's `CaptureStyle.color` hue in degrees: djb2 over the UTF-8 bytes with 64-bit unsigned wrapping arithmetic (tokens.json `nameColor`).

Where: `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/ui/theme/BrandColors.kt` (`BrandColors.nameHue`).

### Blocking sync, upload and Ask calls accept a `CancelToken`

`SyncClient::sync_cancellable`, `upload_recordings_cancellable` and `ask_cancellable` take a shared `CancelToken` that tracks the active TCP stream and encrypted channel. Calling `cancel()` requests socket shutdown. Cancellable sessions also cap socket read waits at 200 ms because blocking reads on Windows can outlast shutdown. The receiver checks cancellation again after waking and before accepting a normal reply. A call still waiting for another sync’s lock gives up too. Cancellation surfaces as `SyncError::Io("Cancelled.")`, except that a revocation still wins. A sync that already finished is not failed by a late cancel. A cancelled sync keeps its unanswered ops queued and leaves the cursor where it was, so the next sync resends and catches up. A cancelled upload leaves the recording waiting. A cancelled Ask closes cleanly without queueing the question or saving an answer. The original `sync`, `upload_recordings` and `ask` stay as they were.

On iOS, `BackgroundRefresh` registers its `BGAppRefreshTask` handler on a background queue, skips scheduling and cancels pending requests while unpaired, retries a failed status lookup on the next scheduled refresh, runs status lookup, discovery and sync off the main actor with a 20 s time budget, and wires `task.expirationHandler` to cancel the task and wait for the Rust sync to unwind before calling `setTaskCompleted`, preventing `0xdead10cc` termination on suspended SQLite locks. `RustStore` cancels the token when the Swift task is cancelled and reports it as `CancellationError`, which `CompanionSession.syncNow()` does not show as a failed sync, so leaving the foreground cancels the foreground sync loop's call cleanly. On Android, `RustRepository` runs the blocking call in a child coroutine on the IO dispatcher and cancels the token when the calling coroutine is cancelled, then rethrows the cancellation. `UploadWorker` enqueues with `ExistingWorkPolicy.APPEND_OR_REPLACE` so a new recording never cancels an active upload, `SyncWorker` and `UploadWorker` honor stop, and `AskViewModel.stop()` cancels the active Rust Ask call.

Where: `LinuxWindows/crates/lokalbot-sync/src/cancel.rs`, `LinuxWindows/crates/lokalbot-sync/src/client/mod.rs`, `LinuxWindows/crates/lokalbot-sync/src/client/recordings.rs`, `Companion/ios/LokalBotCompanionKit/Sources/LokalBotCompanionKit/Platform/BackgroundRefreshCoordinator.swift`, `Companion/ios/App/Platform/BackgroundServices.swift`, `Companion/ios/App/Platform/RustStore.swift`, `Companion/ios/LokalBotCompanionKit/Sources/LokalBotCompanionKit/Data/CompanionSession.swift`, `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/sync/SyncWork.kt`, `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/data/RustRepository.kt`, `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/ui/ask/AskViewModel.kt`.

### Android detail ViewModels scope to the active entry and share flows while subscribed

`ListDetailLayout` provides a per-entry `ViewModelStore` through `DetailEntryScopes` so switching to another meeting, action, person or project, or navigating back to the list, clears the previous detail ViewModel instead of retaining one per id in the library store. `LibraryScopes` clears its store when the repository becomes `null`. ViewModel state flows use `SharingStarted.WhileSubscribed(5_000)` instead of `Eagerly`, and `TimelineViewModel` bounds loaded days to `3_650` to match iOS. Catch blocks inside suspend paths rethrow `CancellationException`.

Where: `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/ui/CompanionRoot.kt`, `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/ui/adaptive/ListDetail.kt`, `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/ui/common/LibraryViewModel.kt`, `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/ui/timeline/TimelineViewModel.kt`.

### Storage, metadata, recording store and camera I/O stay off the main thread

Android loads `UnpairedRecordingsStore` lazily on `Dispatchers.IO` instead of reading `index.json` in its constructor during `Application.onCreate`, loads package version and biometric availability in `MainActivity` on `Dispatchers.IO`, and computes storage size and license text on `Dispatchers.IO` when Settings opens. iOS computes `CompanionStorage.usedBytes()` in a detached utility task and serializes `AVCaptureSession` configuration, `startRunning()`, and `stopRunning()` on a dedicated serial queue.

Where: `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/data/UnpairedRecordingsStore.kt`, `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/MainActivity.kt`, `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/ui/CompanionRoot.kt`, `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/ui/settings/SettingsScreen.kt`, `Companion/ios/App/Screens/Settings/SettingsScreen.swift`, `Companion/ios/App/Screens/Settings/QRScannerView.swift`.

### Single-pane Timeline never splits vertically and keeps sessions inline

Material 3 Adaptive's `calculatePaneScaffoldDirective` sets `maxVerticalPartitions = 2` with a 24 dp spacer whenever a compact-width window reaches expanded height (900 dp or taller, which includes tall phones) or tabletop posture, and `SupportingPaneScaffoldDefaults.adaptStrategies()` defaults the supporting pane to `AdaptStrategy.Reflow`. Together those split Timeline into two stacked scrollable `LazyColumn` panes on tall phones. `rememberPaneDirective` forces `maxVerticalPartitions = 1` with `0.dp` vertical spacer across all layouts, and `TimelineScreen` sets `supportingPaneAdaptStrategy = AdaptStrategy.Hide`. When Timeline is in single-pane mode, `DayPane` renders sessions inline inside the same `LazyColumn` instead of behind a separate button, matching iOS while keeping the side-by-side `SessionRail` on medium and expanded widths.

Where: `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/ui/adaptive/WindowLayout.kt` (`rememberPaneDirective`), `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/ui/timeline/TimelineScreen.kt` (`TimelineScreen`, `DayPane`).

### Both apps draw their translations from one catalog

`Companion/localization/<code>.json` maps each English text to its translation, and `generate.py` writes Android's `values-*/strings.xml` and `locales_config.xml` and iOS's `Localizable.xcstrings` and `InfoPlist.xcstrings` from it. The apps show mostly the same texts, so one catalog keeps them from drifting apart. It started from the Mac's catalogs but is independent of them, so Mac wording can change without touching the phones. The English text is the key, because it is what Swift extracts. Three keys are symbolic (`status.open`, `status.done`, `recording.noun`), where one English word needs two translations. CI fails when the generated files are stale, when Android's `strings.xml` or the texts Swift extracted hold something the catalog lacks, and when neither app uses an entry any more.

Where: `Companion/localization/generate.py`, `.github/workflows/companion-android.yml`, `.github/workflows/companion-ios.yml`.

### The apps follow the phone's language, and the system offers the per-app choice

The languages are the desktop apps', except Egyptian Arabic. The desktop uses that only when someone picks it in the app, and reads the system's Arabic (Egypt) as Modern Standard Arabic; a phone app offering `ar-EG` would switch every Egyptian phone to the dialect. There is no language setting inside the apps, because iOS and Android 13 have one for each app. Google Play's language splits are off, so a language chosen there is already on the phone, as it is with the APK from GitHub. Texts the shared Rust core writes, exported documents, the sample library and everything the computer sends stay as they are.

Where: `Companion/android/app/build.gradle.kts` (`bundle`), `Companion/android/app/src/main/AndroidManifest.xml` (`localeConfig`).

### Serbian is Latin script for every Serbian and Montenegrin phone

As on the desktop, Serbian is the ekavian Latin catalog. Neither system falls back from Serbian in Cyrillic to Serbian in Latin script, so the Latin texts are also generated as plain `sr`, and dates are formatted in Latin script to match. Android's language list leaves plain `sr` out so Serbian appears once.

Where: `Companion/localization/generate.py` (`ANDROID_FOLDERS`, `IOS_COPIES`), `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/ui/LibraryEnvironment.kt` (`inAppScript`), `Companion/ios/LokalBotCompanionKit/Sources/LokalBotCompanionKit/Formatting/CompanionLocale.swift`.

### Text direction follows the text, alignment follows the language

A meeting title in English on an Arabic phone, or the reverse, needs its own reading direction or its full stop lands on the wrong side. iOS does this by itself; Android's typography asks for it and aligns to the layout's side. Arabic and Urdu texts that start with a Latin name get a right-to-left mark from the generator, or the whole line would be read left to right.

Where: `Companion/android/app/src/main/java/me/dotenv/lokalbot/companion/ui/theme/Type.kt`, `Companion/localization/generate.py` (`marked_right_to_left`).

### Day keys are Gregorian whatever calendar the phone uses

The computer names days `2026-10-30`. An iPhone set to the Hijri or Buddhist calendar shows dates in it, but turning a date into a day key, or back, always counts Gregorian days. Otherwise today's meetings and overdue actions go missing.

Where: `Companion/ios/LokalBotCompanionKit/Sources/LokalBotCompanionKit/Formatting/DayKey.swift`.

## Consequences

- What a device receives or can ask about is decided only on the computer, by the declared record types and the shared classes; a new field, tool or Ask scope reaches a device only if it is added there, and the exclusion and empty-set tests must keep failing on a leak.
- A device deletes a recording as soon as it hears `accepted`, and keeps unsent recordings even after it is removed; any change to the receive or import path must keep the meeting whole and on disk before that answer.
- Rules shared across platforms (the 120 s pairing grace, the ADTS format, op matching, the name hue, the advertised name) must change on the Mac, in the Rust crates and in the phone apps together.
