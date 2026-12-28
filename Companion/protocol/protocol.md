# Companion sync protocol, version 1

This is the wire contract between the Mac (the host) and paired phones and
tablets (the clients). The Rust crate `lokalbot-sync`
(`LinuxWindows/crates/lokalbot-sync`) implements both ends; the Mac app,
the iPhone/iPad app and the Android app call it through UniFFI
([ffi.md](ffi.md)). Records are specified in [records.md](records.md).

Goals, in order:

1. Nothing leaves the person's own devices.
2. Only a device the person approved on the Mac can connect.
3. A phone that reconnects gets only what changed, newest first.

## Network

- One TCP listener on the Mac, port **17890** by default (configurable).
  It runs only while sharing is on.
- **Address filter.** Before any handshake or outbound dial, both the host and
  the client drop peers whose IP address is outside these ranges:
  - loopback (`127.0.0.0/8`, `::1`), used by tests;
  - private LAN: `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`;
  - link-local: `169.254.0.0/16`, `fe80::/10`;
  - IPv6 ULA: `fc00::/7`, which covers Tailscale's `fd7a:115c:a1e0::/48`;
  - Tailscale and CGNAT: `100.64.0.0/10`.
  IPv4-mapped IPv6 addresses are unwrapped before the check. Pairing payload
  parsing rejects any payload whose `addrs` list contains an IP outside these
  ranges or a hostname outside `localhost`, `.local`, `.ts.net`, and
  `.home.arpa`.
- **Bonjour.** On the LAN the Mac advertises `_lokalbot._tcp` with a neutral
  instance name `LokalBot-XXXX` (4 hex digits from the Mac's key hash) and a
  TXT record `k=<first 16 hex chars of SHA-256(mac static public key)>`.
  Bonjour is platform code (NetService on Apple, NSD on Android); the Rust
  crate only takes the resolved `host:port` strings.
- Clients try, in this order and with a 2-second connect timeout each:
  addresses passed in by the platform (Bonjour results), then the address
  the last sync (or the pairing, before any sync) reached, then the addresses
  stored at pairing (LAN, Tailscale IP, MagicDNS name). The first that
  completes the handshake wins.
- The host serves at most 64 connections at a time and closes any beyond
  that straight away, before a handshake.

## Framing

Everything on the socket is a sequence of **packets**: a 2-byte big-endian
length followed by that many bytes (max 65535).

1. The client's first packet is the **preface** (plaintext, 1 + n bytes):
   - `0x01` + 16-byte pairing id → a pairing handshake follows;
   - `0x02` → a session handshake follows.
2. Then the Noise handshake messages, one per packet.
3. Then Noise transport messages, one per packet. Each decrypts to a
   **frame**: 1 flag byte + payload. Flag bit 0 = "more frames follow for
   this message". A message is the concatenation of its frames' payloads:
   UTF-8 JSON, one object, with a `type` field. Senders split messages into
   frames of at most 60000 payload bytes. Flag bit 1 = "this message is
   compressed" (see Compression) and is set on every frame of it.

Idle connections send `{"type":"ping"}` every 20 s; either side closes after
60 s without a packet.

## Keys and Noise

- Every device has a long-term X25519 **static key**. The Mac keeps the private
  key in its Keychain through the app's existing secret store (never
  synchronized, like the Ask history key); iPhone and iPad keep it in the
  Keychain as `AfterFirstUnlockThisDeviceOnly`, not synchronizable; Android
  keeps it encrypted under a hardware-backed Keystore AES key. The platform
  passes the 32 private bytes to the Rust crate at construction.
- Prologue for every handshake: the ASCII bytes `lokalbot-companion/1`.
- **Pairing**: `Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s`, PSK = the 32-byte
  one-time secret from the QR code. The client initiates. After the handshake
  the client checks that the Mac's static key equals `macKey` from the QR
  code and aborts otherwise.
- **Sessions**: `Noise_IK_25519_ChaChaPoly_BLAKE2s`. The client knows the
  Mac's static key from pairing. The host reads handshake message 1, takes
  the initiator's static key, and closes the connection without replying
  unless that key belongs to a paired device.

## Pairing

1. The Mac creates an offer: a random 16-byte `pairingId`, a random 32-byte
   `secret`, an expiry 5 minutes ahead. Only one offer is open at a time; it
   is consumed by the first successful pairing handshake or cancelled.
2. The QR payload is the string
   `lokalbot://pair?d=<base64url-no-padding(JSON)>` with JSON:

   ```json
   {
     "v": 1,
     "macName": "Stevan's MacBook Pro",
     "macKey": "<base64url 32-byte X25519 public key>",
     "addrs": ["192.168.1.20", "100.101.102.103", "macbook.tail1234.ts.net"],
     "port": 17890,
     "pid": "<base64url 16-byte pairing id>",
     "psk": "<base64url 32-byte secret>",
     "exp": 1793440000
   }
   ```
3. The client connects, sends preface `0x01 + pairingId`, runs the pairing
   handshake, then sends
   `{"type":"pairRequest","deviceId":"<uuid>","deviceName":"Stevan's iPad","platform":"ipados"}`.
   `platform` is one of `ios`, `ipados`, `android`. A request with an empty
   `deviceId` or any other `platform` gets `error` with code `bad_request`,
   and the host closes.
4. The host asks the person (blocking, up to 120 s). It replies
   `{"type":"pairResult","approved":true,"macName":"…"}` and, when
   approved, stores the device (id, name, platform, static public key,
   paired-at). A denial, timeout, expired or unknown pairing id closes the
   connection.

## Session messages

Client → host:

| type | fields | meaning |
| --- | --- | --- |
| `hello` | `protocolVersion` (1), `schemaVersion` (1), `deviceId`, `cursor` (u64), `purpose` (`"sync"`, `"ask"` or `"upload"`), `resume`? (string, sync only), `deflate`? (bool, sync only) | First message of every session |
| `op` | `op` (see records.md, Ops) | A change made on the phone |
| `ask` | `request` (see records.md, Ask) | A question for the Mac |
| `uploadBegin` | `uploadId` (UUID), `byteCount`, `sha256` (hex), `recording` | A recording this device wants to send |
| `uploadChunk` | `uploadId`, `offset`, `data` (standard base64) | The next bytes of it |
| `uploadFinish` | `uploadId` | All the bytes have been acknowledged |
| `ping` | — | Keep-alive |
| `bye` | — | Clean close |

Host → client:

| type | fields | meaning |
| --- | --- | --- |
| `welcome` | `macName`, `serverTime` (ISO 8601), `manifest` (record body or null) | Reply to `hello` |
| `records` | `items` (array of record envelopes), `lastSeq` (u64), `done` (bool), `resume`? (string) | A batch of changes; `done:true` marks the end of the catch-up |
| `opResult` | `opId`, `status` (`applied`, `unmatched`, `rejected`), `message`? | Outcome of one op |
| `askDelta` | `requestId`, `text` | Next part of the answer |
| `askDone` | `requestId`, `result` (see records.md, Ask) | Final answer |
| `askFailed` | `requestId`, `message` | The Mac could not answer |
| `uploadReady` | `uploadId`, `offset` | Send from this byte |
| `uploadAck` | `uploadId`, `offset` | Bytes up to here are written |
| `uploadDone` | `uploadId`, `status` (`accepted`, `deferred`, `rejected`), `meetingId`?, `message`? | What became of the recording |
| `revoked` | — | This device was removed; erase local data |
| `error` | `code`, `message` | Protocol error; the host closes |
| `ping` | — | Keep-alive |

`error` codes in a session: `unsupported_version` (see Versioning),
`unsupported_purpose` (a `purpose` the host doesn't know),
`unexpected_message` (the first message wasn't `hello`) and `bad_message` (a
message the host couldn't read). Pairing has one more, `bad_request` (see
Pairing).

Flow for `purpose: "sync"`:

1. `hello` → `welcome`.
2. The client sends any queued `op`s right after `welcome`.
3. The host sends every record with `seq > cursor`, newest first by
   `sortKey` (see records.md), in `records` batches of at most 512 KB of
   JSON, the last with `done: true`, then one `opResult` per op it applied.
   Records rebuilt by an op arrive before that op's `opResult`.
4. The connection stays open; the host pushes new `records` batches
   (`done: true`) as it publishes them, until either side sends `bye` or
   closes.

**Resuming a catch-up.** A client that can continue an interrupted catch-up
sends `resume` in a sync `hello`: the last value it stored, or `""`. The host
then adds a `resume` string to every `records` batch of the catch-up before the
last. The client stores it in the same database transaction as the batch's
records, and erases it in the transaction that stores the cursor at
`done: true`. Pairing, unpairing and `revoked` erase it with the rest of the
library. `cursor` is unchanged until `done: true`, and becomes that message's
`lastSeq`, never the `seq` of a record in it.

`resume` is opaque to clients. The host reads it as JSON: `steps`, each a
`snapshot` (the host's seq when that connection's list was made), a `mark` and
`upto` (the place in the list of the last record sent: `sortKey`, kind rank,
`seq`). On the next `hello` the host lists every record changed after `cursor`
again, newest first, and leaves out those that some step covers: the record's
`seq` is not above the step's `snapshot`, and its place is not after `upto`. A
record that changed, moved or was deleted since has a higher `seq`, so it is
always sent.

**Confirming a resumed catch-up.** If the host left anything out, the `resume`
of its `done: true` batch is a digest instead: SHA-256, in hex, of the JSON
array of `[kind, key, seq]` for everything the client should now hold with `seq`
above `cursor`, sorted, without the removed kinds `reviewDocument` and
`reviewFollowUp`. In the transaction that applies that batch, the client
computes the same from its own records. If they differ, it erases `resume`,
leaves `cursor` where it was, closes the connection and syncs again at once,
which sends everything after `cursor`. A `done: true` batch without `resume`
means nothing was left out.

`mark` is a random value the host stored beside that snapshot in its own
database. A step whose mark the host doesn't hold is ignored, so a recreated
library, one restored from before the snapshot, or a value the host can't read
means everything after `cursor` is sent, as without `resume`. A host or client
from before `resume` ignores the field, which has the same result.

### Compression

A client whose cursor is 0 and that can read compressed messages says
`"deflate": true` in its `sync` `hello`. A client with any other cursor doesn't
offer. The host stores, for each paired device, its seq at that device's first
sync `hello` with cursor 0, or 0 if the first one it sees has another cursor.
The host stores the limit before sending `welcome`. If it cannot store the
limit, the sync ends before `welcome` and the client can retry. Existing
pairings get a limit of 0 when upgrading, including those created during a
rollback. Approving a replacement closes the previous pairing's connections.
A nonzero cursor always gets plain records, even if the client offers compression.
Resuming with cursor 0 keeps that limit even as the position changes.
The value never changes until the device is removed or pairs again. The host may
compress a `records` message only if it is at least 16 KiB of JSON and every
record in it has a `seq` no higher than that value. A record that changed since
then travels plain, and so does everything else in its message, even when a cut
first sync starts over or a client claims cursor 0 again. Every other message,
in either direction and for every other purpose, stays plain.

A compressed message is one complete zlib stream (RFC 1950), made before the
message is split into frames and encrypted. Each message is compressed on its
own. Nothing carries over from one to the next.

The receiver closes the connection when a compressed message arrives that it
didn't offer to read, expands past 64 MiB (the limit for a plain message), is
damaged or cut short, or has bytes after the end of its stream.

An older host ignores the field and sends plain records. An older client never
offers, so it gets plain records.

Flow for `purpose: "ask"`: `hello` → `welcome` → `ask` → `askDelta`* →
`askDone` or `askFailed` → close. No records are sent.

An answer outlives the connection that asked. If the phone disconnects
(a lock screen, a Wi-Fi change), the host still finishes the answer and keeps
it for 24 hours, per device and `requestId`. An `ask` with a `requestId` the
host is answering or kept for this device asks the Mac nothing new: the host
sends the text so far as one `askDelta`, then the rest as it arrives, or
`askDone` at once. A failed answer is not kept, so asking again after
`askFailed` asks the Mac again.

Flow for `purpose: "upload"`: `hello` → `welcome`, then for each recording:

1. `uploadBegin` → `uploadReady` with the `offset` to send from. The Mac keeps
   a partial file per recording, and its length is that offset, so a dropped
   connection resumes where it stopped.
2. `uploadChunk` → `uploadAck`, one at a time, at most 1 MiB of audio each
   (the crate sends 256 KiB). A chunk for any other position gets `uploadReady`
   with the right one.
3. `uploadFinish` → `uploadDone`. The Mac checks the size and SHA-256 and
   makes a meeting of it, pinging meanwhile.

`uploadDone` can also answer any earlier step:

- `accepted`: the Mac stored the meeting, and the phone deletes its copy. It
  also answers an `uploadBegin` for a recording that already arrived, so a phone
  that lost the confirmation makes no second meeting, even if the person
  deleted the first.
- `deferred`: not now (recordings turned off, a full disk, damage on the way,
  or the same recording arriving on another connection). The phone keeps it and
  tries again later. A checked, whole file stays on the Mac, so that costs no
  second transfer.
- `rejected`: it can't be used (for example, no audio). The phone keeps it until
  the person retries or discards it.

`recording` is a JSON object:

```json
{ "format": "aac-adts", "startedAt": "2026-11-04T09:30:00.000Z",
  "title": "Site visit", "durationSeconds": 1834.2 }
```

`format` is the only container so far: ADTS AAC, whose frames each carry a
header, so a recorder that dies leaves a readable file. `title` is omitted when
the person didn't name it, and `durationSeconds` when the app stopped before
finishing; the Mac measures the audio either way. `uploadId` becomes the
meeting's id. Phones and tablets learn from the manifest's `recordingsEnabled`
whether the Mac takes recordings now. A Mac from before uploads existed answers
`hello` with `welcome`, then `error` code `unsupported_purpose`, and the phone
keeps its recordings. A device removed from the Mac keeps recordings that hadn't
arrived, because they exist nowhere else, and sends them if it pairs again. To
keep a device from exhausting the Mac, at most 8 recordings arrive at once and a
device holds at most 16 unfinished files there; past that, `uploadDone` is
`deferred`. A recording whose `byteCount` is over 4 GiB is `rejected`.

A removed device that completes a session handshake gets `revoked` and the
connection closes. (A device whose key the host never knew is dropped during
the handshake and learns nothing.)

## Versioning

`protocolVersion` and `schemaVersion` are both 1. A host that receives a
higher major version replies `error` with code `unsupported_version`.
Unknown JSON fields are ignored on both sides; unknown message types are
ignored.
