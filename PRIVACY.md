# LokalBot Privacy Policy

Effective: November 9, 2026

LokalBot is a local-first application for macOS, with Windows and Linux in
alpha. It has no LokalBot account, analytics service, advertising SDK, or
telemetry backend. The project does not receive your recordings, transcripts,
summaries, screenshots, prompts, files, email, calendar events, or usage history.

The sections below describe the Mac app. [LokalBot for Linux and
Windows](#lokalbot-for-linux-and-windows) lists where the Windows and Linux app
differs.

## Data stored on your Mac

LokalBot can store the following under its Application Support directory:

- meeting microphone and system-audio tracks, and an AAC copy of the audio
  in recordings you import;
- Live Radar findings (`radar.json`) for recordings where you started it,
  and, with screen answers on, the crop of the screen capture behind each
  answer (`radar-answers/`, unencrypted JPEG files kept with the meeting);
- transcripts, summaries, notes, search indexes, and meeting metadata,
  including attendee names and emails for calendar-matched meetings and,
  only when you turn on **Use invitation agendas**, the invitation's agenda
  with joining details, links, phone numbers, and addresses removed;
- the names LokalBot added to a meeting's transcription vocabulary;
- the projects you track in Projects, suggestions you mark **Not a project**,
  and the "Where it stands" notes written for tracked projects;
- downloaded transcription, embedding, speech, and language models;
- permission-gated app/window activity history;
- permission-gated visible screen text and encrypted screenshots;
- a folder for each window you hand off (`handoffs/`): the window's text
  and, when one is taken, an unencrypted screenshot, private to your user
  and deleted after 7 days;
- encrypted meeting-speaker evidence and voice profiles of the people you
  name;
- saved screen moments, optional unencrypted daily-memory and meeting note
  exports, and optional routine drafts at folders you choose;
- records of local coding-agent sessions (Claude Code, Codex, Antigravity, and
  T3 Code), a setup choice that is on by default;
- a searchable copy of the notes Claude Code and Codex saved for themselves,
  only while **Read coding agent notes** is on (off by default);
- opt-in Agent Mode sessions and the agent runtime;
- facts, preferences, goals, and principles you ask Ask to remember about
  you, encrypted;
- an index of the folders you choose to search under Files: file paths,
  their text, and vectors of what they say or show (see [Files you
  choose](#files-you-choose));
- conversations downloaded from email accounts you connect, encrypted (see
  **Email** under [Network access](#network-access));
- while you share with phones and tablets, the records your paired devices
  receive, those devices' public keys, and recordings on their way from them
  (unpaired phones and tablets can also record meetings strictly into their own
  private local storage with zero network transmission until you pair; see
  [Phones and tablets](#phones-and-tablets));
- when you turn on the experimental **Review Desk** under Settings → General,
  Review Desk documents, immutable hashed revisions, ink strokes, notes,
  handwriting transcriptions, detected follow-ups, and a local log of external
  agent submissions under `review-desk/` in the library; and
- preferences, diagnostic logs, and encryption keys.

Fresh installs select activity-only day tracking. Visible text and encrypted
screenshots are opt-in and require the applicable macOS Accessibility and
Screen Recording permissions. You can switch to accessible text without pixels,
visual context, or fully off. Pixels are deleted after 14 days by default, and
captured text, screenshot titles, URLs, and document names follow the same
retention unless you explicitly choose to keep screen text and metadata forever.
With visual context and search by meaning on, each retained screenshot also gets
a vector of what it shows, made on this Mac from the pixels decrypted in memory
(never written to disk) once you first search screens by meaning; that search
downloads EmbeddingGemma 2's image and audio projector (555 MB). A screenshot's
vector is deleted whenever its pixels are, even when its text is kept forever.
Activity titles expire on the configured schedule even with that exception;
app names and duration totals remain. Saved moments remain until you unsave or delete them. Dictation scratch
audio is deleted after transcription by default. Dictated text is kept only as
the last 10 results for 7 days, encrypted, so you can copy one again (see
**Recent dictations** below), and briefly for learning while **Learn from my
dictation** is on (see About you below). You can delete an individual
meeting in the app or remove the entire LokalBot Application Support directory.

**Imported recordings.** When you drop an audio or video file onto Meetings or
choose **Import Recording…**, LokalBot reads the file without changing or
moving it and saves an AAC copy of its audio as the meeting's system track.
The meeting is dated from the file and processed like a recorded meeting with
your current Transcribe and Think choices. Its voices are treated like a call's
other participants: naming one remembers that voice, and remembered voices can
name its speakers. Screen memory from the file's time span is not attached to it,
because the recording was not made on this Mac.

**Meetings imported from other apps.** **Recording → Import Meetings From**
reads another app's notes, transcripts, action items, and recordings — Granola,
Otter, Fireflies, Fathom, Screenpipe, Zoom, Voice Memos, MacWhisper, or Wispr
Flow — from the export files or folder you choose, or from the app's own data
folder on this Mac when it keeps one LokalBot can read. LokalBot only reads
them: it never changes, moves, or deletes them, opens another app's database
read-only, and contacts no account or server, so nothing is downloaded and no
sign-in is used. Each meeting is saved in your library like a recorded one, with
its source's name and its id there, so importing the same export again adds
nothing twice; the source's notes are kept unchanged in `imported-notes.md`
beside LokalBot's `summary.md`. A recording without a transcript is transcribed
with your current Transcribe choice; Voice Memos recordings count as your own
microphone, like a paired phone's. A recording or archive that has to be
unpacked to be read is put in a private temporary folder and deleted when the
import ends. From Wispr Flow it reads only the meetings table and each meeting's
transcript file, not your dictation history, audio, screenshots or notes. When
the database has a non-empty write-ahead log, the import first copies the
database file and that log to a private, owner-only temporary folder, reads the
copy, and deletes it when the import ends. Screen
memory is not attached to imported meetings. The log records only how many
meetings were imported, never their titles or contents. Deleting your account or
data at the other app is up to you.

**Words imported from Wispr Flow.** **Settings → Models → Transcribe → Advanced
→ Language & vocabulary → Import from Wispr Flow** reads the dictionary in the
Wispr Flow database you choose (`flow.sqlite`) and, after you confirm, adds its
words to **Names and vocabulary**. LokalBot opens that database read-only, never
changes it, reads only its dictionary table (not your dictation history, audio,
screenshots, notes, or meetings), and contacts no account or server. Snippets,
which can hold addresses or signatures, and deleted entries are never read into
the list. If the database has changes Wispr Flow hasn't written into it yet, it
is copied to a private temporary folder, read there, and deleted. Nothing else
from Wispr Flow is kept, and the log records only counts. The added words are
ordinary vocabulary: you can edit or delete them in the field, and, as for any
vocabulary, a transcription server you have chosen receives them with the audio.

**Sample meeting.** LokalBot includes a short made-up recording with synthetic
voices. **Try a sample meeting** imports that bundled file the same way, so it
needs no network access beyond the models you choose to download first. The
meeting is marked as a sample. Ask, search, and external agents can read it,
but day memory, digests, people, projects, action lists, Personal Context, transcription
vocabulary, and note exports leave it out. **Remove sample** deletes it in one
step, and nothing records that you tried it.

**Read coding agent sessions** is on by default. On a new install, setup shows
this choice with the other capture choices, and LokalBot reads no session until
you finish setup. When LokalBot already has microphone access, as after a
reinstall, setup is skipped and the saved or default choice applies. You can turn it off in
Settings → Screen & activity. While it is on, LokalBot reads Claude Code session files
under `~/.claude/projects`, Codex session files under `~/.codex/sessions` and
`~/.codex/archived_sessions` (plus `session_index.jsonl` for session titles),
Antigravity session transcripts (`transcript.jsonl` and `annotations/*.pbtxt`
for titles) under `~/.gemini/antigravity`, `~/.gemini/antigravity-cli`, and
`~/.gemini/antigravity-ide`, and T3 Code's local session database
(`~/.t3/userdata/statev2.sqlite`, or `state.sqlite` on older installs), opened
read-only for orchestration projection tables only. When T3 Code is enabled,
native Claude Code and Codex sessions that T3 Code owns are deduplicated so
each session counts once. It never opens the agents' credentials, auth tables,
secrets, settings, or `transcript_full.jsonl`, and never changes their files.
From each session it keeps your requests, the agent's final report, the project
folder name and branch, changed file names, and actions parsed from commands
and pull-request tools the agent ran: commit messages, pull request titles and
links, merges, releases, pushes, and test runs. Tool output, command output,
file contents, diffs, reasoning, and instructions the agents inject are not
kept, and detected credentials are redacted. Subagent and delegated sessions
and sessions in folders you exclude are skipped. Sessions that read LokalBot's
library through its CLI or MCP keep no reply text. Work is saved after ten
quiet minutes, joins the day digest, and follows the screen-text retention
above. The Timeline also uses saved records, on this Mac and without a model,
to name work sessions by project and task, split tracked time by project, and
list each session's requests, pull requests, and commits. Turning the setting
off stops reading and keeps saved records; **Delete saved agent sessions**
removes them and withdraws unedited journals that used them.

**Read coding agent notes** is off until you turn it on in Settings → Screen &
Activity, after a notice. Coding agents keep notes for their own later
sessions: how a project is built, what was decided, what you told them you
prefer. While the setting is on, LokalBot reads Claude Code's notes (the
Markdown files in `~/.claude/projects/*/memory`, and the opening of one
session file per project to learn the project's folder) and Codex's memories
(`MEMORY.md`, `memory_summary.md`, and the session summaries in
`rollout_summaries` under `~/.codex/memories`). It reads nothing else there:
not the agents' credentials, settings, skills, or instruction files such as
`CLAUDE.md` and `AGENTS.md`, and it never changes their files. The **Claude
Code** and **Codex** switches choose whose notes are read, and notes about a
folder under **Never read sessions in these folders** are left out. For each
note LokalBot keeps the title, the agent's one-line description, the project
folder, the file's path and date, and the text, with detected credentials
redacted, in `agent-notes.sqlite` in the library (mode 0600, not encrypted
beyond your disk's own encryption, because the agents' files already hold the
same text unencrypted). It checks for changes every ten minutes. A note the
agent deletes leaves LokalBot at the next check, and turning the setting off
deletes the whole copy at once.

The notes are used for search only: Ask, Search, and Quick Recall find them by
their words while the **Agent notes** source is selected, and the Ask assistant
can call `search_agent_notes` to read the ones that matched. They never enter
the day digest, the overnight review, or Personal Context. A note is what an
agent wrote down at the time, so Ask is told to present it as an agent's note
rather than a fact. If your Think model is a remote server, the notes
`search_agent_notes` returns go to that server, as meeting and screen text do,
and only to an origin you approved (see **Optional remote inference** under
[Network access](#network-access)). External agents can search the notes only
while you tick **Agent notes** for them (see
[External-agent access](#external-agent-access)).

Library health reports stay in the library's `diagnostics/health` folder on
this Mac. Development builds check the previous day each morning; released
builds check only when you choose **Run Health Check Now**. **Export
Diagnostics…** writes a zip to a location you choose and sends nothing. It
contains recent diagnostic logs (which can name apps and calendar meetings),
health reports, scrubbed capture-test traces, library row counts, and your
settings with keys, tokens, passwords, and URL credentials removed (settings
can include exclusion lists and custom prompts). It never includes meeting
audio, transcripts, notes, screenshots, or screen text. Review the file before
you share it.

Development and UI-test builds use separate default libraries and Keychain
namespaces from the release app. Their retention settings do not apply to the
release library. An explicit storage-root override still selects that folder.

Dream reports and durable work memory record their source dependencies.
Deleting or correcting those sources retracts dependent facts, including pinned
entries. Scheduled retention is not a deletion for this purpose: when screen
text, activity titles, or coding-agent records expire, the Dream reports and
work memory derived from them remain, so they can outlast the screen-retention
window. **Clear work memory** under Settings → Overnight review deletes every
report and all work memory, including pinned entries. After a review, and only
while agents may read all retained screen history, LokalBot also condenses up
to three finished weeks or months of reports into one line each, at most once
a night, kept in the library's
`dreams/rollups` folder for the agent briefing. It uses the same Think model and
approved-server rule as the review. A line records which reports it came from:
deleting or rebuilding one of those reports deletes the line, and Clear work
memory deletes them all. Older memory without
source attribution is conservatively retracted when its sources are deleted or
corrected. If cleanup fails, a durable revocation record blocks that memory
from further use until cleanup succeeds. Exported copies remain where you saved
them.

Unchanged, app-generated daily journals are withdrawn when you delete their
sources: a meeting, a meeting's trimmed boundaries, a captured screen or
capture range, saved agent sessions, or older captures when you apply a shorter
retention. Reprocessing a meeting, transcript and action-item edits, saved
moments, and re-read agent sessions keep the journal, marked out of date, until
it is regenerated. Scheduled retention is not a deletion for this purpose
either: like Dream reports, a day's journal outlasts the screen text, titles,
and agent sessions it was written from, so it can hold text that has since
expired. Delete a day's journal from the library's `journal` folder to remove
it. Edited and legacy unsigned journals are user-owned files and remain there
until you remove them.

**Personal Context** (Settings → About you) holds what you tell Ask to remember
about yourself: messages that start with "Remember …" in Ask or Quick Recall,
and items you add there. With **Learn about me from my meetings and work**
(on by default, part of the overnight review) it also learns about you.
After each review, LokalBot sends your own words from that day to your Think
model. That means your transcript lines from meetings, the requests you
typed to Claude Code or Codex (only while **Read coding agent sessions** is
on), the questions you asked in Ask, and, only with **Learn from my
dictation** on, what you dictated into other apps. Only lines with first-person words
such as "I" or "my" are sent, at most 40 lines (15 of them typed) and 6,000
characters, plus what Personal Context already holds. Other speakers' lines
are never sent. Microphone speech counts as yours while **My microphone is
me** is on, or when you confirmed the voice; echo and overlapping speech never
count. When your microphone picked up several voices, only a clearly dominant
one is used, and none if no voice dominates. This follows the same
approved-server rule as the overnight review. Up to three items a night come
from this. Each day is read once: when the overnight review is rebuilt for a
day, LokalBot reads it again only if your lines from that day changed. Facts and goals from meetings are saved and
used without review. Preferences, and anything learned from what you typed
or dictated, wait for you to keep or dismiss them. A goal or project the overnight
review's work memory has kept for two weeks, and seen in the last week, is
also suggested for review; that step makes no model call. Principles and
values are never learned. Each learned item must come from one of your lines, shows
that line, and is labelled as learned wherever it is used. When the model
words an item in another language than your line (for example an English
item from a Serbian line), LokalBot compares their meaning with its local
embedding model, which needs semantic search. Nothing is downloaded for
this, and nothing leaves your Mac. An item it isn't sure of waits for your
review even if it is a fact or goal. An item is removed when what it came
from no longer has the line it quotes: the meeting is deleted, or the line is
corrected or attributed to someone else; the day's saved agent sessions are
deleted; the work-memory item is gone; or the Ask conversation is deleted.
Other changes to the same meeting or day keep it. The exception is an item
you chose to keep with **Keep Even If the … Is Deleted**. Forgetting a learned item, or dismissing a
suggestion, keeps a one-way hash for 180 days so the same text isn't
learned again. Unreviewed suggestions are dropped after 14 days.

The items are AES-GCM encrypted with the same per-install key as
saved Ask conversations, in the library's `memory` folder. Each Ask question
includes the relevant items in its prompt to your Think model, which may be
an approved remote server. A question limited to some sources or days, or to
particular meetings or screen moments, gets only items you stated, not learned
ones. A full question you type in Ask reads everything in the sources and
dates chosen in its two menus, whether or not matches are listed under the
field. A single word or a phrase of up to three words that you search for and then ask about is
answered from the matches listed for it, and the sources menu then names that
limit until you widen it.
The answer lists the items it was given. External agents can read only items
you mark **Share with agents**, and only while **What I shared about myself**
is ticked for them, as described under External-agent access. Agent Mode, Autocomplete,
notes, exports, and diagnostics never get them.
Turning off **Remember what I tell Ask** stops saving and using them and
keeps what is saved; **Forget**, **Forget everything…**, or Undo on the Ask
reply deletes them. Deleting the conversation a "Remember …" message came
from keeps the item. Like conversations, they have an independent lifetime.

**Learn from my dictation** is off by default and needs the learning setting
above. While it is on, LokalBot keeps the words you dictate into other apps
until that night's learning pass reads them, and never more than two days.
It keeps only what you spoke, never a Compose draft, and only when the text
was pasted into a field it could identify. Excluded apps and websites,
private and incognito windows, password fields, LokalBot itself, and browser
pages whose address it can't read are skipped. To check that, it reads the
window title and page address once, right after the paste, and keeps neither.
Card numbers and IBANs are redacted first. At most 200 dictations are kept,
in `memory/dictation-for-learning.json.enc`, encrypted with the same key as
Personal Context. The learning pass deletes them once it has read their day; a
dictation that is also a request you sent to a coding agent is read only
once. Items found there always wait for your review and stay until you
forget them, since the dictated words are already gone. Turning the setting
off, or Forget everything, deletes what is kept.

Saved Ask conversations and Agent history also
have independent lifetimes: delete conversations in Ask or use **Clear saved
Agent history**. Source expiry does not erase text already copied into those
conversations. Daily-memory exports, meeting note exports, and routine outputs
remain in your chosen folders until removed; deleting a meeting does not delete
its exported note. Disabling these features stops future runs; it does not
delete those existing copies.

Browser meeting detection checks the supported document URL and call controls through Accessibility. When the controls cannot be read, it checks whether the call's window and tab are still open by their titles. These transient lifecycle checks do not retain page text, participant names, or pixels, and the call tab's title is kept in memory only. Calendar entries and browser audio alone cannot authorize automatic recording. Enabling **Detect other browser calls**, which is off by default, also lets sustained microphone activity identify calls in ordinary browser windows. Additional call app identifiers explicitly designate native processes whose microphone activity can start call detection. Both are available on macOS and Windows, not on Linux. Reviewed meeting boundaries limit derived transcripts and summaries while preserving original audio.

An authorized recording bound to a browser room continues when call observation is unavailable,
including a temporarily missing browser host. It stops when you press Stop, when
LokalBot positively verifies the call ended or its bound tab closed, or when no
one has spoken for 15 minutes. That last rule applies to every recording: its
transcript and summary end where the talking stopped, and the original audio is
kept. The recording UI keeps the uncertainty visible. Capture is scoped to an
application process, not reliably to one tab, so continuing browser capture may include
other tabs playing audio in that process. A replacement browser host must verify
the same call before recovery attaches; uncertainty does not authorize another
app, a global audio tap, or a new automatic recording. Microphone-only recording
never acquires system audio through recovery.

The optional microphone mode ends after the matching process releases its microphone
and the stop delay passes. Automatic starts require readable browser windows (on macOS, every window)
and none of their titles to indicate a private window, including localized markers such
as "Incognito", "InPrivate", "Инкогнито" and "Частный доступ". On macOS private-window detection relies on titles,
so a browser that does not mark private windows in its title cannot be told apart; Chrome
and Yandex Browser do, and Safari is not covered by this mode. On
Windows, where Chrome does not mark an Incognito window's title, LokalBot also reads the
names of the browser's own buttons and menus through UI Automation, never the page, its
address or its tab titles, and only while **Detect other browser calls** is on; when that check cannot confirm a window is not private,
LokalBot asks before recording instead of starting on its own. Any private window of the
same browser blocks an automatic start, even if the call runs in another window. A
window that becomes private during the call ends the recording; one that only becomes
unreadable does not. The system-audio track then records the browser's whole process,
including its other tabs. On Windows it stays on that process through silence, and
falls back to the whole output, with every other sound playing, only when process
loopback is unavailable (before Windows 10 build 20348) or fails to start.

Recordings also keep local PCM recovery checkpoints, manifests, and capture-health
reports beside the original tracks. These follow the meeting's deletion rules
and never bypass exclusions or permission revocation. Complete duplicate audio
is removed only after the primary file is verified; incomplete recovery keeps
its surviving sources. Reopening the app can repair existing media but does not
restart recording from recovery metadata. Reviewed and legacy boundaries stay
in place until you explicitly rebuild a different range.

LokalBot does not read Google Meet participant names or speaking activity.
Earlier versions offered an off-by-default **Meeting speaker identification**
setting that did; it has been removed. Files it left behind are deleted
automatically, while names you already applied to transcripts remain.

Compact speaker evidence, such as voice samples from the microphone and the
call audio and unaccepted name suggestions, is AES-GCM encrypted with a per-install Keychain key. It expires
under the screen retention period, even when capture is disabled. Applied
names, user corrections, suppression choices, and the audio-turn anchors needed
to remember those choices remain with the meeting. Deleting meeting speaker
evidence keeps those choices.

LokalBot remembers the speakers you name by default, and you can turn
**Remember speaker voices** off in Settings → Recording. When it is on and you
name a speaker, whether they spoke into this Mac's microphone or on a call,
enough clear speech enrolls an encrypted local voice profile for that person,
and saving the same name again adds to the same profile when the voice agrees. Remembering includes
the other participants of your calls, who are not asked. A call voice is
recognized from its average over many speaking turns; when it closely matches
one remembered person and no other, LokalBot names the speaker automatically,
and you can undo or correct the name in the transcript. Microphone voices are
only suggested. Names you gave before this, including names saved in
transcripts, are learned once in the background by analyzing those meetings'
call audio on this Mac. Meetings from the last two weeks then show the voices
they recognize, and **Apply Names** names them as if you had; a saved
transcript is never renamed in the background, and a name you gave is never
replaced. The sample meeting's synthetic voices
are never remembered or matched.

The profile stores bounded speaker vectors with their source recording and
confirmation, not audio clips; a call voice keeps one average vector per
meeting. Automatic names never train profiles. Profiles remain until forgotten
or their source contributions are removed. Correcting a name revokes the
previous contribution, and deleting a meeting revokes its contributions.
Settings offers Rename, Forget, and Clear all controls. Cleanup failures are
reported instead of claiming deletion.

Speaker evidence, suggestions, vectors, and profile identity links do not enter
search indexes, normal exports, CLI/MCP results, or inference prompts. An applied
display name is part of the transcript and follows its existing export and
approved remote-inference settings. Correcting a name does not automatically
send a new request to a remote model; existing summaries have a refresh action.

## Network access

Core recording and local inference do not require a LokalBot-operated server.
The app may make these outbound connections:

- **Models:** model metadata and model files from Hugging Face or a model
  publisher's download host. Selected first-use models can download
  automatically; other downloads start when you request them.
  If you choose HF-Mirror (hf-mirror.com) or ModelScope (modelscope.cn) under
  Settings → Models, Hugging Face model files download from that source
  instead, falling back to Hugging Face; with ModelScope, LokalBot also reads
  ModelScope's file listings to find files identical to the pinned ones. Files
  from every source are checked against the size and SHA-256 that LokalBot pins
  before they are used. Browse Hugging Face still searches huggingface.co.
  Nemotron speaker diarization, the default on fresh installs, downloads its
  pinned CoreML model on first use. With Qwen3-ASR, or a transcription server
  that does not return word times, speaker separation also downloads a pinned
  CoreML Qwen3 forced aligner (about 1.1 GB) that times each word; alignment and speaker
  processing remain on this Mac. Remembering voices also uses the local
  Pyannote models, which download on first use like the speaker models.
  Turning on Files downloads EmbeddingGemma 2's image and audio projector
  (555 MB), pinned and checked like the other models.
  On macOS 26+, preparing **Apple Speech** or changing its language in Settings
  may install a missing language asset from Apple via `AssetInventory`.
  `SpeechAnalyzer` transcribes and times words on this Mac. LokalBot sends no
  audio or vocabulary to Apple and uses the timestamps provided by macOS.
- **Updates:** the public GitHub Releases appcast and a signed update. Automatic
  checks are enabled for new installs and can be disabled in Settings; you can
  also run a manual check.
- **Email (optional):** nothing is read until you connect an account under
  Settings → Email, after a notice that says what is read. LokalBot
  signs in to Google with its own OAuth client, which has no secret: Google's
  consent page opens in macOS's sign-in sheet and returns only to LokalBot. If
  you import your own Google Cloud client instead, its id and secret are kept
  in the Keychain and the sign-in opens in your browser, returning to a
  listener on `127.0.0.1` that accepts only that redirect. Either way LokalBot
  asks only for Google's read-only Gmail permission (`gmail.readonly`), never
  sees your password, and keeps the session tokens in the Keychain. While the
  app runs it checks `gmail.googleapis.com` for new mail at launch, every
  three hours, after 06:00 each day, and 30 minutes before a meeting with
  attendees. To find conversations with people on your calendar, it searches
  your mailbox for their addresses; those searches go only to Google. What it
  downloads, how it is stored, and how it is deleted is under
  [Email from Gmail](#email-from-gmail).
- **Optional remote inference:** an Ollama or OpenAI-compatible URL that you
  configure. Loopback URLs stay on your Mac. Before a non-loopback server can
  receive meeting, workday, Personal Context, or agent context, LokalBot requires
  approval for that exact origin. Native inference requests may redirect only within that
  origin; Agent inference rejects redirects entirely. Configure the final
  endpoint URL when a server redirects. The operator of that server controls
  its privacy terms.
  When the URL is Anthropic's API (`api.anthropic.com`), Think uses its
  Messages API and marks the system prompt and supplied context for prompt
  caching, so Anthropic keeps those prompt prefixes for about five minutes to
  answer a repeated request at its cache rate. For Claude models that support
  it, LokalBot also opts into Anthropic's server-side fallback: a request the
  selected model declines under Anthropic's safety policies may be answered by
  another Claude model that Anthropic chooses. Agent Mode reaches the same
  origin through Anthropic's OpenAI-compatible endpoint.
  Before writing meeting notes with an approved OpenRouter origin, LokalBot
  also reads the selected model's published endpoint list from that origin to
  learn its context window. That request carries only the model id, with no
  API key or content, and the answer is kept in local preferences. With any
  other OpenAI-compatible server allowed for inference, LokalBot reads that
  server's model list for the same purpose, at most once a day (from
  Anthropic's API, only the selected model's entry); for a server
  on this Mac it may also read llama-server's settings or LM Studio's details
  for the selected model. These requests carry the API key you configured,
  which the server already receives with every inference request, and no
  content. The answer is kept in local preferences. To offer
  the reasoning levels a model accepts, LokalBot reads OpenRouter's public
  model list from that approved origin at most once a day, or asks an allowed
  Ollama server for the selected model's capabilities. These requests carry
  no API key or content; the Ollama one names only the model.
  Meeting notes sent to an approved server can include the calendar title,
  invited participants' names, titles of documents on screen during the call,
  and, when enabled, the invitation agenda; each has its own setting.
  Follow-up drafts and pre-meeting briefs are written only by an on-device
  Think model; Follow-through, below, is a separate feature you start yourself
  and follows the Think model you chose. A tracked project's "Where it stands" note uses the Think model
  you chose: **Write note** or **Update** sends the project's names, the lines
  of its ten most recent meetings that name it, the decisions and open actions
  that name it, and its overnight review notes.
  The same origin approval covers scheduled daily summaries and overnight Dream
  runs, which may send activity titles, captured screen text, meeting evidence,
  saved coding-agent session records, and retained Dream memory without a
  prompt each time. It also lets opening a tracked project write its note when
  the note is missing or older than its evidence. Missed runs catch up
  for at most the last seven days. Changing or revoking the server approval
  cancels pending scheduled work.
- **Optional Live Radar (with screen answers and live answers):** off until you
  turn on "Offer Live Radar during meetings" in Settings → Meetings → Live
  Radar. It reads with your Think model, under that model's own setting: with
  a Think model on this Mac, nothing below leaves it; with a Think server or
  plan, it goes only to the origin you approved for Think, and revoking that
  approval stops it. If you had approved Meta Muse before Live Radar had its
  own switch, it stays on, and it now reads with your Think model instead of
  Meta's. Even then, nothing is read until you start it:
  - **Live Radar** runs only after you press Start Radar during a recording,
    for that recording, and turns on the live transcript preview if it is
    off. About every 20 seconds (or after each turn, with turn-by-turn live
    text or fast live text) it
    gives the Think model the preview lines that arrived
    since the previous request, up to 24
    earlier lines of the same meeting, the meeting title, invited names from
    the calendar, what it already found, and up to six passages from your
    earlier meetings that local search found for the new lines. Speaker
    separation and the search itself stay on this Mac, audio does too unless
    fast live text is on, and calendar
    email addresses are never sent. What it finds is saved to `radar.json` in
    the meeting folder and deleted with the meeting. It stops when the
    recording ends, after one last request for lines it had not sent.
  - **The floating Live Radar panel** shows the radar's items over other
    apps while a recording runs. It sends nothing itself. It is left out of
    screen sharing and screen recordings unless you turn that off in the
    same section, so others in the call don't see it when you share your
    screen.
  - **Screen memory in live answers** is another separate switch, off by
    default. While it is on and Live Radar catches a question:
    - If **Live answers** is also on, `search_screen` runs inside the same
      live-answer lookup and returns only matching screen text (never
      screenshots). When a grounded answer cites a screen capture, Vision on
      this Mac crops that capture to the lines around the quote and saves the
      crop in the meeting folder (`radar-answers/`) for the thumbnail; the
      pixels stay on this Mac and are deleted with the meeting.
    - If **Live answers** is off, LokalBot searches your screen memory on this
      Mac for earlier captures whose text matches the question (leaving out
      LokalBot's own windows), Vision crops up to three matches to the relevant
      rows, and only the text of those crops goes to the Think model with their
      app name, window title, and capture time. An answer is kept only when its
      quote is in the crop's own text, and its crop is saved in
      `radar-answers/` and deleted with the meeting.
    What screen memory never captured (excluded apps and sites, private
    windows) can't be read in either mode.
  - **Live answers** is another separate switch, off by default. While it is
    on and Live Radar catches a question, or a problem that needs facts,
    the Think model looks for the answer in your work.
    It is given the question, the meeting title and date, the last ten
    preview lines, and what LokalBot remembers that bears on it: the "Where
    it stands" notes of up to two tracked projects that share words with the
    question, your open actions from the last 30 days, what you told LokalBot
    about yourself (only while Ask may use it), and work memory. It may then
    make read-only lookups, within six requests and a minute per question,
    and is given what they return: meeting
    search results, meeting summaries or transcript windows, action items,
    and screen-memory text (only while **Include screen memory in live
    answers** is also on, never screenshots); and from the folders you add
    in the same section, the names and dates of matching files, the parts of
    documents and sheets that match its query, matching code lines and the
    file lines it asks for, recent commit messages with their authors, and
    pull requests and issues, read with the GitHub CLI and your own sign-in.
    In those folders it never reads hidden files or folders,
    `node_modules`, or secret-looking files such as `.env` files and keys,
    and in a git repository the code tools read only files git tracks. An
    answer is shown only when every source it cites contains the words it
    quotes, and it is saved with its sources in `radar.json`.
- **Follow-through** runs only when you choose Follow Through on one action.
  It works with your Think model, under that model's own setting: with a
  Think model on this Mac, nothing below leaves it; with a Think server or
  plan, it goes only to the origin you approved for Think, and revoking that
  approval stops it at its next step. The model is given the action, its
  quoted source lines, the meeting title, date, invited names, the meeting
  summary, that meeting's Live Radar items, and the name from Settings →
  Autocomplete, then whatever its read tools return: meeting search results,
  meeting summaries or transcript windows, and action items. It cannot read
  screen memory. Every step it proposes (an email draft, a calendar
  invitation, a task for Claude Code or Codex, marking the action done)
  waits for your approval, can be edited first, and opens as a draft in
  your mail app, Calendar, or coding agent; LokalBot never sends mail or
  invitations itself. Email addresses are filled in from the meeting's
  calendar invitation on this Mac and are never given to the model. An
  approved email is also saved as the meeting's follow-up draft.
- **Optional Meta Muse (fast live text):** off until you add a
  Meta Model API key and turn on "Allow sending meeting audio to
  https://api.meta.ai" under Settings → Meetings → Live Radar → Cloud fast
  live text (Meta Muse). That switch adds
  the origin to the same approved-server list Think uses, so revoking it in
  either place stops both. Even then, nothing is sent until you start it:
  - **Fast live text** is a separate switch in the same section, off by
    default. While it is on and the live transcript preview runs, the
    microphone and call audio stream to Muse Voice Transcribe
    (`wss://api.meta.ai/v1/asr/realtime`), which returns each turn's text,
    and the preview shows that text instead of transcribing on this Mac.
    Streaming starts at most three seconds before you start the preview and
    stops when you pause or stop it or the recording ends. Your name from
    Settings → Autocomplete is sent as a spelling hint. Who said what still comes
    from which track the audio is on, not from Muse. The full transcript is
    still made on this Mac after the meeting, and the recording is never
    uploaded as a file.
  Audio goes only to `api.meta.ai`, with the key kept in the Keychain.
  Meta's terms for your Model API account apply. Content sent while you use
  free credits may be used to improve Meta's products.
- **Optional autocomplete server:** Autocomplete runs on this Mac unless you
  choose Think's server or another OpenAI-compatible server under Settings →
  Models → Autocomplete. A server on a loopback address keeps your typing on
  this Mac. Any other server receives typing only after you approve its exact
  origin for autocomplete there; an approval for Think does not cover
  autocomplete, and one for autocomplete does not cover Think. Choosing and
  approving a server is your consent to send it what autocomplete uses, so
  your Settings → Autocomplete choices apply as set. While you type where
  autocomplete can suggest, each request sends the text before the caret,
  your writing profile (name, style, languages, and notes), the API key you
  configured, and whichever of these you have turned on: the app and window
  title, the clipboard, visible text above the field, focused-window text,
  meeting and work memory, screen-derived memory, and learned examples.
  Settings → Autocomplete → Context names the server they go to. Secure fields and
  excluded apps and sites are never read. A server on the internet must
  use HTTPS. A server on your own network (a private, link-local, or Tailscale
  address, or a `.local`, `.home.arpa`, or `.ts.net` name) may
  use plain HTTP once approved, and Settings warns that LokalBot does not
  encrypt that traffic. macOS asks for Local Network access the first time
  LokalBot reaches such a server. Requests use raw text completion, or the
  server's chat endpoint for hosted chat APIs and for a server that answers
  that it has no raw route; a request that fails or times out is not
  repeated, except that a chat reply the model spent entirely on reasoning
  is asked once more of the same server, with room for that reasoning.
  With OpenRouter, the provider data policy chosen for Think applies. The
  operator of that server controls its privacy terms.
- **Optional transcription server:** Transcribe can use a speech-to-text
  server you choose in Settings → Models → Transcribe, such as OpenAI, Groq,
  OpenRouter, or whisper.cpp on another computer, instead of a model on this
  Mac. It is off unless you select it. LokalBot then sends that server audio:
  each meeting track, imported recordings included, as WAV clips of at most
  30 seconds cut at pauses,
  dictation recordings, the live preview while recording when you turn it on,
  and the Transcribe model check's built-in spoken sample. Each clip carries
  the model id, the language hint, and the transcription vocabulary, including
  names added from your calendar, related meetings, and projects. The server
  returns text. For a meeting track with several voices, MAI-Transcribe-2,
  Gemini 3.5 Transcribe, and Whisper large-v3 turbo on OpenRouter are also
  asked when each word was spoken in the clip, and LokalBot matches those words
  to voices without the word aligner; other servers are asked for text only,
  and the aligner times their words on this Mac. Speaker
  separation, speech detection, echo cancellation, and voice profiles still run
  on this Mac. A loopback server stays on your Mac.
  Any other origin needs its own approval to receive audio, separate from the
  Think server approval: approving one never approves the other. Internet
  servers require HTTPS. A server on your own network (private and link-local
  addresses, including USB networking, `.local` names, and Tailscale
  `100.64.0.0/10` addresses or `.ts.net` names) may use plain HTTP, and
  Settings warns that audio then crosses that network unencrypted. Requests
  may redirect only within the approved origin. An API key you enter is kept
  in the Keychain and sent only to that server; if you enter none and the
  server's origin matches the Think OpenAI-compatible server, Think's key is
  used. Once approved, recordings are transcribed automatically after each
  meeting without a prompt each time. Revoking the approval in Settings →
  Models or Settings → Privacy & permissions, or choosing an on-device model,
  stops audio uploads; meetings then
  wait for transcription. The operator of that server controls its privacy
  terms and what it keeps.
- **Optional subscription plans:** Think can run on your own ChatGPT, Claude,
  Antigravity, or Gemini plan instead of an API key. Each plan is set up and
  approved where you choose the Think model (Settings → Models → Think),
  separately from any API-server approval for the same company; signing in
  alone sends no content, and an approval takes effect only when you choose
  Use model. Once approved, the plan receives the same Think context described
  above, including scheduled daily summaries and Dream runs, and the provider's
  terms for your account apply to it. Requests count toward that plan's usage
  limits; when a limit is reached, requests stop with a message and are never
  moved to another provider. Agent Mode can use the ChatGPT plan but not the
  CLI-backed plans (Claude, Antigravity, or Gemini); follow-up drafts and
  pre-meeting briefs don't use a plan.
  - **ChatGPT plan** uses OpenAI's Sign in with ChatGPT for open-source apps.
    Sign-in opens `auth.openai.com` in your browser and returns to a listener
    on `127.0.0.1` that accepts only that redirect. LokalBot receives your
    name, email, and an OpenAI account id, never your password or ChatGPT
    conversations, and stores the session tokens, its app registration, and a
    random per-Mac id in the Keychain. Think requests go to OpenAI's Responses
    API at `api.openai.com` with storage turned off; listing your plan's models
    sends only the token. Agent Mode tasks reach the same API through a relay
    LokalBot runs on `127.0.0.1` for each task: the agent runtime sends its
    requests there with a random key for that task, and LokalBot adds the plan
    token, so the runtime and the commands it runs never hold your ChatGPT
    tokens. Those requests carry the task's conversation, attached context, and
    tool results, as with any Agent Mode model. Signing out asks OpenAI to
    revoke the session and clears its tokens; you can also disconnect LokalBot
    in ChatGPT settings.
  - **Claude plan** runs the Claude Code you installed and signed in to
    yourself (`claude -p`), unmodified. LokalBot never reads, stores, or
    forwards your Claude credentials and never offers a Claude login of its
    own. Each request runs in an empty temporary folder with Claude Code's
    tools, MCP servers, settings files, and customizations turned off, and
    without saving a session, so the prompt is not written to
    `~/.claude/projects`. Content goes to Claude Code over stdin and a
    private temporary file, never in its command line; the folder is deleted
    afterwards. Claude Code then sends the request to Anthropic. To show
    whether it is signed in, LokalBot runs `claude auth status`, which reports
    the account email and plan without credentials. Claude Code's own
    telemetry and data settings apply to the requests it sends.
  - **Antigravity plan** runs the Antigravity CLI you installed and signed in
    to yourself (`agy`), unmodified. LokalBot never reads, stores, or forwards
    your Google or Antigravity credentials and never offers an Antigravity
    login of its own. Each request runs in a fresh private temporary folder
    with three tool-isolation layers: a text-only custom agent restricting
    tools to `finish`, session settings denying commands, files, URLs, and MCP
    with slash commands off, and a `PreToolUse` hook denying every tool except
    `finish` (used by `--json-schema`). Content travels over stdin
    (`--input-format stream-json`), and structured schemas travel in a private
    temporary file (`--json-schema`), never in command-line arguments; the
    temporary folder is deleted afterwards. To check sign-in and list available
    models without touching credentials, LokalBot runs `agy models`. `agy`
    currently has no flag to disable local CLI conversation storage, so `agy`
    itself may retain its own session records under `~/.gemini/antigravity-cli/`,
    and Google's terms and Antigravity's own data settings apply to requests
    it sends.
  - **Gemini plan** runs the Gemini CLI you installed and signed in to
    yourself (`gemini -p ""`), unmodified. LokalBot never reads, stores, or
    forwards your Google credentials or `~/.gemini/` files and never offers a
    Gemini login of its own. Each request runs in a fresh private temporary
    folder with `--skip-trust`, `--admin-policy` denying every tool call,
    `--extensions none`, and `GEMINI_CLI_SYSTEM_SETTINGS_PATH` turning off
    built-in tools, MCP servers, hooks, skills, and CLI usage statistics while
    keeping your existing Gemini CLI sign-in. The system prompt travels in a
    private temporary file via `GEMINI_SYSTEM_MD` and request content travels
    over stdin, never in command-line arguments; the temporary folder is
    deleted afterwards. To populate the model picker, LokalBot runs
    `gemini models -o json`. Gemini CLI manages its own session files under
    `~/.gemini/`, and Google's terms for your account apply to requests it
    sends.
- **Optional Agent Mode:** enabling Agent Mode downloads its pinned runtime:
  Bun from GitHub, checked against a pinned SHA-256, and the pi agent
  packages from the npm registry, installed from the lockfile LokalBot ships.
  Commands you approve can read files or access the network with your macOS
  user permissions; their destinations and data handling are outside
  LokalBot's control. On the Mac, reads of ordinary files inside the task's
  working folder run without an approval request at every access level; reads
  of sensitive credential or secret files (such as `.env`, `.pem`, `.key`, SSH
  keys, and `credentials.json`) still ask first. When the
  model runs on this Mac, read-only lookups of your own LokalBot library also
  run without a request at every level, including the default (**Ask
  first**). A lookup is one `lokalbot-cli brief`, `list`, `get` or `search`
  command made only of plain or quoted words and those commands' own options,
  optionally followed by `2>&1` and by `| head` or `| tail` with a line count.
  These four commands only read and print: your meetings through the task's
  own library access, and anything else only under the permission that covers
  it. What they print is given to the model, so it stays on this Mac. When the
  task's model is a remote server or a subscription plan, or LokalBot cannot
  tell where it runs, each lookup asks first at every level below **Full
  access**, because its output would be sent to that destination; the one
  exception is the hand-off described below, in the read levels only. Anything else asks first under **Ask
  first**: every other command (including other `lokalbot-cli` commands, and a
  lookup combined with another pipe, a redirect, `;`, `&&`, a subshell,
  variable expansion or an option those commands do not have), every file
  change, reads outside the working folder, and direct reads of LokalBot's own
  files. Files and meetings you explicitly attach are read locally
  and included when you send; saved screen moments additionally require the
  current screen-memory grant and include retained text and notes, never pixels.
  Attached context goes to the task's displayed inference destination and is
  retained in its local conversation history. Drafts, queued messages, and
  attachment references are also saved locally. Archiving preserves this data;
  **Clear saved Agent history** deletes conversations and task metadata.
  New tasks default to a working folder outside the private library. File-tool
  reads and changes targeting protected library or runtime files always ask
  first at every approval level, even when a broader parent folder is selected.
  Under **Read and edit**, automatic file edits stay scoped to the task's
  working folder; edits outside it still ask. Elevated approval modes apply to
  the current app run and reset to **Ask first** on the next launch. The
  per-task CLI capability token expires after one hour and is passed only to
  plain `lokalbot-cli` commands rather than left in the shell environment for
  arbitrary commands. Existing tasks rooted inside the private
  library remain readable but cannot run. Shell commands whose complete text
  cannot be reviewed are rejected.
  **Hand off my actions to Agent Mode after each summary** is off by default.
  When it is on, each new summary of a meeting from the last day opens one
  Agent Mode task per open action that is yours, up to eight, with a prompt in
  the composer, the meeting attached, and a `handoffs/` folder in the task's
  working folder. A meeting's **Hand off my actions to Agent Mode** menu item
  does the same on request. The attached meeting's summary is read and sent
  only when the task is sent. **Start handoffs automatically**, also off by
  default, sends those tasks without a click, up to four at a time, under the
  selected approval mode; otherwise each waits for you to press Send. A
  handed-off task's read-only library lookups run without a request in the
  read levels (**Read any file** and above) wherever its model runs, as
  before, so with a remote model their output goes to that model; at **Ask
  first** they follow the rule above.

Those services receive normal connection metadata such as your IP address and
request headers. LokalBot does not add an advertising identifier and does not
use those requests to track you.

LokalBot's own automated tests send only synthetic fixtures, text or
computer-voiced speech, to remote model providers: from the project's CI, or
from a developer's own computer when that developer turns a live test on
with its environment variable. They never use a user's library.

LokalBot accepts no incoming network connections apart from the listeners on
`127.0.0.1` described above and the private control socket under
[External-agent access](#external-agent-access). The one exception is opt-in:
while you turn on **Phones & tablets**, the Mac listens for the phones and
tablets you paired, as described next.

## Phones and tablets

The LokalBot companion app for iPhone, iPad, and Android can record meetings
strictly onto the phone or tablet before you pair it, and Phones & tablets in
Settings lets you read your Work Memory on your own devices and sync recordings
to your Mac, Windows, or Linux computer to process. Sharing is off by default
and separate from
**Allow external agents to read your LokalBot data** and the other grants:
turning one on never turns on another. While it is off, nothing listens and
no shared copy is built.

- **What is shared.** Only the data classes you leave on, each of which you can
  turn off: meetings (title, time, app, duration, people's display names,
  tracked projects, the summary, your notes, action items with your
  corrections, decisions, and open questions), transcripts (text, times, and
  speaker display names), Day Digests (with screen citations reduced to their
  time and without the raw activity log, which quotes screen text), the
  Timeline (work sessions, apps, time per project, coding-agent sessions, and
  saved moments; window titles are off by default until you turn them on),
  people (display names, open work, decisions, and meetings together), tracked
  projects (where they stand, actions, decisions, time, and meetings), and,
  only while both the experimental Review Desk feature and **Share Review
  Desk** are on, Review Desk documents (laid-out immutable revisions, ink
  strokes, PencilKit data, notes, and transcriptions) and follow-ups. The
  shared copy defaults to the last 90 days; you can change it to 30 or 365 days
  or everything, and older records are removed from your devices.
- **What is never shared.** Calendar attendee email addresses, speaker
  evidence and voice profiles, screenshots and their file paths, captured
  screen text, the files you chose under Files, coding-agent notes, email,
  Personal Context,
  overnight (Dream) memory, Ask conversations held on the Mac, settings, and
  API keys. The bundled sample meeting is not shared.
- **Where it travels.** Directly between your Mac and your devices, over your
  local network or your Tailscale network. LokalBot operates no server or
  relay and receives nothing. The Mac listens on one TCP port (17890 unless
  you change it) and refuses, before any handshake, every connection that does
  not come from a private network address (RFC 1918, link-local, or IPv6
  unique local) or a Tailscale address (`100.64.0.0/10`), enforces per-IP
  connection and handshake rate limits, and enables SQLite `secure_delete` on
  its sync database. On the local
  network it announces itself with Bonjour (`_lokalbot._tcp`) under a neutral
  name, `LokalBot-` and four characters of its key's fingerprint, unless you
  turn advertising off.
- **Encryption and pairing.** Every connection is end-to-end encrypted and
  mutually authenticated with the Noise Protocol Framework (X25519,
  ChaChaPoly, BLAKE2s). Your Mac's long-term key is kept in the Keychain and
  never synchronized. Unpairing a phone or tablet erases its local device key
  so any later pairing generates a fresh key. Companion apps obscure their
  app-switcher and Recents thumbnails by default, require device
  authentication to turn App Lock on or off, lock on background (immediately on
  iOS and after five seconds on Android) when App Lock is on, and hide question
  text from lock-screen answer notifications when App Lock is on. A device pairs
  only by scanning the code
  shown under **Add a device**, which expires after five minutes and works
  once, and only after you allow it in a prompt on the Mac. Afterwards the Mac
  accepts a connection only from the keys of devices you paired.
- **Questions from your devices.** With **Answer questions from my devices**
  on, the Mac answers with your Think model and its existing approvals, from
  the meetings and Timeline you share; screen memory, your files, and
  coding-agent notes are never searched for a device. With an approved remote Think server, the question
  and the context it needs go to that server as they do for Ask on the Mac,
  and the device shows that a remote engine answered. If the device
  disconnects before the answer is finished, the Mac finishes it and holds it
  in memory, never on disk, for up to 24 hours or until LokalBot quits, so the
  device can collect it when it reconnects.
- **Changes from your devices.** A device can mark an action open, done, or
  deferred. The Mac applies the change as if you made it in Actions. While
  Review Desk sharing is on, a paired iPad or iPhone can also send Review Desk
  annotations (strictly bound to an existing revision hash), document status
  changes, follow-up notes or dismissals, and queued agent handoffs (which wait
  on the device until the next sync with your Mac).
- **Recordings from your devices.** An iPhone, iPad, or Android device running
  the LokalBot companion app can record a meeting right after install, before
  you pair it with a computer, while browsing the sample library, or after
  pairing. It records only after you tap Record, keeps recording with the
  screen locked or the app in the background, and shows the system's recording
  indicator meanwhile. It's up to you to let people know they're being
  recorded, and to follow the law where you are.
  - **Before pairing:** recordings stay strictly in the app's private local
    storage on the phone or tablet, excluded from device backups, with zero
    network transmission. You can review, rename, or delete them on the device
    at any time, and closing the sample library leaves them intact.
  - **After pairing:** once you explicitly pair a Mac, Windows, or Linux
    computer under Phones & tablets in Settings, any held recordings (and any
    new recordings you make) queue automatically and transfer directly to that
    computer over the end-to-end encrypted local network or Tailscale
    connection, with no LokalBot server or relay in between. The phone or
    tablet deletes its audio copy once your computer confirms it has stored the
    meeting.
  - Your computer accepts recordings only from devices you paired, and only
    while **Accept recordings from my devices** is on; with that off, the
    device keeps its recordings and sends no audio. On your computer, the
    recording becomes a meeting with that audio as its microphone track, so
    your speech counts as yours while **My microphone is me** is on and other
    voices are treated as that computer's microphone would treat them. It takes
    no screen context, because you weren't at the computer. From then on it is
    processed, stored, and deleted like any other meeting, with your
    transcription and Think models, including any remote server you approved.
    Your computer keeps a partial upload in `companion/uploads/` in the library
    until it arrives, for at most 14 days without progress, and deletes them
    when you turn sharing off. The phone's microphone is never used for
    anything else, and no audio ever goes from the computer to a device.
- **Storage.** Your computer keeps the shared records, the paired devices'
  public keys, and the ids of recordings that arrived in
  `companion/companion.sqlite` in the library; deleting it means pairing again.
  Each phone or tablet keeps its synced copy and any unsent local recordings in
  its app's private storage, excluded from device backups, for offline reading
  and recording.
- **Removing a device.** Remove it under Phones & tablets in Settings. It is
  refused from its next connection, and if it is connected it is told to
  erase its copy. Recordings that haven't reached your computer are not a copy
  of anything, so they stay on the device until you pair it again, which sends
  them, or delete them there. Your computer deletes any partial upload from it.
  **Remove this device** in the device's settings erases its paired copy and
  any unsent recordings, and says first how many would be lost. Closing the
  sample library while unpaired leaves local recordings on the device.

## Email from Gmail

This section is LokalBot's disclosure for data it receives from Google APIs.
LokalBot's use and transfer to any other app of information received from
Google APIs will adhere to the [Google API Services User Data
Policy](https://developers.google.com/terms/api-services-user-data-policy) and
the [Google Workspace API User Data and Developer
Policy](https://developers.google.com/workspace/workspace-api-user-data-developer-policy),
including the Limited Use requirements. The use of raw or derived user data
received from Google Workspace APIs will adhere to the Google User Data Policy,
including the Limited Use requirements. That includes the AI models LokalBot
runs on your Mac.

- **What LokalBot reads.** With the read-only Gmail permission, LokalBot reads
  your Gmail address and its verified "Send mail as" addresses, Gmail's
  record of what changed since the last check, the headers and labels of
  threads that match its searches, and the text of conversations that
  qualify: ones you wrote in (Gmail's Sent label), and ones where someone on
  your calendar in the last 90 or next 14 days takes part and the mail isn't
  bulk mail (Gmail's Promotions, Social, Updates, and Forums tabs, mailing
  lists, and automated senders). It never reads Spam, Trash, or Drafts or the
  contents of attachments, whose names, types, and sizes it keeps. HTML mail is
  turned into text without loading images, tracking pixels, or links. Google
  refuses any change to your mail under this permission, so LokalBot can't
  send, delete, label, or mark mail as read.
- **How it is used.** Only for features you see in LokalBot on your Mac:
  - the account list and its status in Settings;
  - **meeting briefs on Today.** Before a meeting, LokalBot picks up to five
    conversations that include the meeting's attendees, matched by email
    address, never by name. It shows each one's latest new text, with quoted
    history and signatures removed and likely passwords, card numbers, and
    account numbers redacted, and opens it in Gmail when you click it. The
    brief's Think model receives the same excerpts, at most about 3,000
    characters, marked as quoted mail it must not take instructions from.
    Briefs are generated only by a model on your Mac, never a remote one. A
    generated brief stays in the app's memory and is never saved to disk.

  Conversations you wrote in stay on your Mac so a brief is ready when someone
  in them joins a later meeting.

  Nothing else reads the downloaded mail: not search, Ask, Dream reviews,
  Personal Context learning, exports, or the CLI and MCP. Before another
  feature uses your mail, this policy will describe it and LokalBot will ask
  you.
- **Where it is kept and how it is protected.** Only on your Mac: each
  conversation is sealed with AES-GCM, using a key kept in your macOS Keychain,
  in `email/` in the library, and the sign-in tokens are kept in the Keychain.
  Mail and tokens travel between Google and your Mac only over HTTPS. LokalBot
  has no server, so nothing is uploaded anywhere.
- **Who receives it.** No one. LokalBot doesn't transfer or sell Gmail data to
  the LokalBot project, advertisers, data brokers, AI providers, or anyone
  else; doesn't use it for advertising or to decide credit-worthiness; and
  doesn't let any person read it. It is never used to develop, improve, or
  train AI or machine-learning models. Text from your mail is not sent to
  remote AI models; if that ever becomes an option, it will be off until you
  turn it on for that feature.
- **Aggregated or anonymized data.** The only aggregate figures LokalBot makes
  from Gmail are conversation and message counts, which Settings shows and its
  log on your Mac records. It makes no anonymized data from your mail, and sends
  nothing aggregated or anonymized anywhere.
- **How long it is kept, and deleting it.** Messages older than 90 days are
  deleted automatically, and mail you trash, delete, or that stops
  qualifying is removed at the next check. **Disconnect** deletes that
  account's mail and tokens on your Mac at once, then asks Google to revoke
  LokalBot's access; you can also remove it at
  [myaccount.google.com/permissions](https://myaccount.google.com/permissions).
  Deleting LokalBot's library folder removes all downloaded mail.

## Files you choose

Files (Settings → Files) searches folders on your Mac by
what is in them. It is off until you turn it on after a notice, and it reads
nothing until you choose a folder. It never picks folders by itself: Settings
offers Documents, Desktop and Downloads as one-click choices, and macOS asks
you for access only when you pick one. Its engine is
[DigUp](https://github.com/ARahim3/DigUp)'s, which runs inside LokalBot.

- **What LokalBot reads.** Only the folders you list. In them it reads
  pictures and screenshots, PDFs page by page (scanned pages as pictures),
  and documents such as txt, md, rtf, doc, docx, odt, and html. It skips
  hidden files and folders, app bundles, caches, the insides of code projects
  except their screenshots, folders that look like datasets, and iCloud files
  that are not downloaded; it never downloads them. Unless you turn off
  **Include recordings and video**, it also reads recordings 30 seconds of
  sound at a time and videos a frame per shot plus their sound. A folder you
  remove from the list is dropped from the index at the next pass. LokalBot
  never changes, moves, or uploads your files.
- **How it is used.** An on-device model (EmbeddingGemma 2, with its image
  and audio projector) turns each picture, page, and passage into a vector;
  Apple's Vision reads the text in screenshots. Ask and Quick Recall search
  those vectors and the extracted text when the Files source is selected, and
  the Ask assistant can call `search_files` to read the passages that matched.
  For a matched moment in a recording or video, the assistant hears what was
  said: LokalBot transcribes just those 30 seconds with the transcription
  model you chose, only if that model is already on this Mac and no meeting is
  recording, and keeps the words in memory for that answer only. A remote
  transcription server receives the clip only if you approved its origin.
  Opening a moment plays it in a LokalBot window.
  Reading happens in passes when something in the folders changes, and pauses
  while a meeting records, in Low Power Mode, and while the Mac is warm. The
  model runs only while new or changed files are read. A folder's first read
  goes slower while you use the Mac: LokalBot checks how long ago the last key
  press or mouse move was (never which key or where), as macOS reports it. On
  battery, that first read waits for a charger unless you turn on **Read big
  folders on battery**.
  Before you add a folder, LokalBot counts what it holds to show how long the
  first read will take. The count uses file metadata only (types, sizes, and
  page counts and durations from Spotlight) and is not kept; the only thing
  saved is how fast this Mac indexes, as timings without file names.
- **Where it is kept.** In `files-index.noindex` in the library: each indexed
  file's path, size, and dates, the text LokalBot extracted from it, short
  excerpts, a photo's EXIF capture date, and the vectors. Transcribed moments
  are not stored. It is not
  encrypted beyond your disk's own encryption, because it holds text that
  the files themselves already hold unencrypted in the folders you chose.
- **Who receives it.** No one, by default: searching and indexing run on your
  Mac. If you ask Ask a question with Files selected and your Think model is
  a remote server, the passages `search_files` returns go to that server, as
  meeting and screen text do, and only to an origin you approved (see
  **Optional remote inference** under [Network access](#network-access)).
  External agents using the CLI or MCP can search the index only while you
  tick **Files** for them, and only in the folders you chose; what they read
  then goes wherever that agent sends it (see
  [External-agent access](#external-agent-access)).
- **How long it is kept, and deleting it.** The index follows the folders:
  a file you delete or move out of them leaves the index at the next pass.
  Turning Files off deletes the whole index at once. Deleting LokalBot's
  library folder removes it too.

## Permissions

LokalBot asks only for permissions needed by enabled features. macOS does not
grant optional permissions until you approve them:

- Microphone and system audio for recording meetings.
- Calendar access for meeting detection, titles, local speaker-name
  suggestions, and names used as transcription vocabulary and meeting-notes
  context. The separate, off-by-default **Use invitation agendas** setting
  also reads the invitation's notes, keeps only the agenda text, and saves it
  with calendar-matched recordings; agendas already saved stay with their
  meeting until it is deleted. Attendee emails remain in meeting metadata, are
  deleted with the meeting, and are never added to transcripts, exports, CLI
  or MCP results, or model prompts. On this Mac they help recognize the same
  person across meetings in People, where they are never shown, and, once you
  connect email, choose which mail conversations LokalBot downloads. When an
  attendee has no display name, People uses the name suggested from a company
  address ("dragan@…" becomes "Dragan"); the address itself is not shown.
- Accessibility for browser-meeting detection, Autocomplete (the Cotyping
  engine), dictation insertion, selection actions, visible-text context, and
  approved agent interaction.
- Screen Recording when visual screen context is selected. Meeting-speaker
  observation uses Accessibility only and does not require Screen Recording.
  When it is already granted, Autocomplete also uses it to place suggestions
  in fields that report no caret position and to read the focused window's
  text (see below); it never asks for it.
- Files and Folders access (Desktop, Documents, Downloads, external and
  network drives), only when a folder you choose under Files lives there;
  macOS asks the first time LokalBot reads it.
- Local Network when you approve an inference server on your network or turn
  on **Phones & tablets**. With the macOS firewall on, macOS may also ask
  whether LokalBot may accept incoming connections for paired devices.

On a fresh install, LokalBot asks through a notification before it records a
detected meeting. You can switch to automatic recording or turn auto-record
off. You are responsible for informing participants and obtaining any consent required
before recording other people.

## External-agent access

The bundled `lokalbot-cli` and MCP interface are read-only by default. They refuse library
access until you turn on **Allow external agents to read your LokalBot data**
under Settings → AI agents. It is off by default. Under it is a
box for each kind of data: **Meetings**, **Screen memory**, **What I shared
about myself**, **Files**, **Agent notes**, and (when the experimental Review
Desk is enabled) **Review Desk**. Agents can read only the kinds you tick, and
ticking one never grants another. The first time you turn the switch on, only
Meetings is ticked. The last ticked box can't be unticked; turn the switch off
instead. Turning the switch off removes every read grant, and LokalBot
remembers which boxes were ticked, and the screen history range, in the
library's `control/agent-read-choices.json` for the next time. Grants made
with the separate toggles of earlier versions, or through agent setup, stay as
they were: the switch shows on while any kind is granted, nothing is added on
upgrade, and Files, Agent notes, and Review Desk start unticked.

Each kind's grant is its own marker file in the library's private `control/`
folder, which the CLI and MCP server check even while LokalBot is closed. An
enabled external tool runs as your macOS user, so only connect tools you trust.
A connected MCP client may transmit tool inputs and results under that
client's own privacy terms.

**Meetings** covers the meeting library, including action items with your
saved corrections and a People view of names, open actions, decisions, and
shared meetings; it never includes attendee email addresses.

**Screen memory** also needs a history range, **Granted history**, shown under
its box: today, the rolling last seven days, or all retained history. Its MCP
tools expose captured text, window/app activity, timestamps, and capture
metadata, but never decrypted screenshot pixels or screenshot file paths.
Queries are clamped to the granted period and out-of-scope ids appear missing.

**What I shared about myself** covers only the Personal Context items you mark
**Share with agents**; **Choose items…** under its box opens them. Agent
Mode's own session access doesn't grant it. While it is ticked, LokalBot keeps a
plaintext copy of exactly those items, with their kind, text, and dates, in the
library's `control/personal-context.json` (mode 0600) so the CLI can read them
without the encryption key. The copy is rewritten whenever you edit, unshare,
or forget an item. It is deleted when you untick the box or turn the switch
off, and when LokalBot can't read Personal Context. `get_personal_context` and
`lokalbot-cli personal-context` return at most 12 items, the most relevant to
the agent's stated task.

**Files** lets agents search the folders you chose under
[Files](#files-you-choose) by their words, with `search_files` or
`lokalbot-cli search-files`. The search covers the text LokalBot extracted from
documents, PDF pages, screenshots, and pictures, plus file names; recordings
and video match only by name. Search by meaning stays in LokalBot's Ask. Each
result has the file's path, name, kind, page or position in seconds, modified
date, the photo's capture date if it has one, size, a short excerpt, and the
passage that matched, up to 1,500 characters. Only files that still exist in
the folders you chose are returned. Searching never changes, moves, or uploads
your files. The paths point at your own files, so an agent that can run
commands as you can open them with its own access, which LokalBot can't limit.
While Files is ticked, and Files is on with at least one folder, LokalBot keeps
the list of chosen folders in the library's `control/files-access.json` (mode
0600), so the CLI can search without reading LokalBot's settings. It is
rewritten when you change the folders and deleted when you untick the box,
turn the switch off, or turn Files off.

**Agent notes** lets agents search the coding-agent notes LokalBot saved (see
**Read coding agent notes** under [Data stored on your Mac](#data-stored-on-your-mac))
by their words, with `search_agent_notes` or `lokalbot-cli search-notes`. Each
result has the note's title, which agent wrote it, its project folder, the
path and date of the agent's file, a short excerpt, and the note's text, up to
4,000 characters. This lets one agent find what another wrote down, so a note
Claude Code saved in one project can reach Codex or an MCP client working in
another. Results say that a note is an agent's own record, not a verified
fact. Nothing is returned while **Read coding agent notes** is off, because
turning it off deletes the saved copy. Searching never changes the agents'
files.

**Review Desk (Experimental)** is off by default under Settings → General.
While it is off, LokalBot hides Review Desk from navigation, runs no follow-up
scans, and exposes no Review Desk records to phones, tablets, or external
agents.

- **Local storage:** Review Desk documents, immutable hashed revisions, ink
  strokes, typed notes, Vision handwriting transcriptions, detected follow-ups,
  and the local log of external-agent submissions live in `review-desk/` inside
  your LokalBot library on your Mac.
- **Handwriting transcription and follow-up detection:** Handwriting-to-text
  runs strictly on-device with Apple Vision on Mac and iPad, keeping your
  original ink intact. Follow-up detection uses a local rule pass plus an
  optional local Think pass (skipped on lightweight presets and whenever
  recording, transcribing, dictating, or cotyping is active); it never sends
  your Review Desk documents or coding-agent sessions to any cloud model unless
  you explicitly configured and approved a remote Think origin.
- **PDF export and import:** Exporting a PDF writes only to the location or
  optional export folder you choose. Importing an annotated PDF is strictly
  manual (LokalBot runs no automatic folder watcher) and attaches imported ink
  only when the PDF carries a matching revision hash.
- **External-agent reading:** Reading Review Desk documents, annotations
  (including rendered page images with ink), and follow-ups via `lokalbot-cli`
  or MCP requires ticking **Review Desk** under **Allow external agents to read
  your LokalBot data**. It is off by default and grants no other source.
- **External-agent submissions:** Submitting a plan or result into Review Desk
  (`submit_review_doc` / `lokalbot-cli review submit`) is controlled by a
  separate off-by-default toggle and per-agent allowlist stored in
  `control/review-desk-submit.json` under Settings → AI agents. It is separate
  from both read access and **Allow external agents to change LokalBot
  settings**. Every accepted or rejected submission is logged locally with
  timestamp, agent identifier, document id, and revision hash. External agents
  cannot dismiss follow-ups or alter existing ink.

`get_briefing` and `lokalbot-cli brief` give an agent one short overview to
start a session with. With every grant off they still answer, but say only
which grants are off and how to turn them on, not how much the library holds.
Each other part needs the grant that covers its source. Shared Personal Context
items need the personal-context grant. For Files, the overview says only
whether it is on and how many folders it covers, and for Agent notes only
whether it is on and how many notes are saved. The meeting count, the newest meeting's title, and
your own open action items need meeting access. Current projects and goals from
the overnight review need meeting access for meeting sources and screen access,
within its history profile, for screen, activity, and digest sources; entries
without source records are left out. Recent Claude Code and Codex session
titles, projects, and pull-request counts need screen access and cover at most
the last seven days. The review timeline, a sentence or two per recent day and
one line per earlier week and month, needs both meeting and screen access and
stays within the screen history profile. While a deletion is still being
cleaned up, work memory and the timeline are left out.

Another separate toggle, **Allow external agents to change LokalBot settings**,
lets `lokalbot-cli config`, `status`, and `open` read and change your LokalBot
settings in the running app, and open Settings at a setting. They talk to the app
over a local socket in the library's private `control/` folder that exists only
while the toggle is on and accepts only your macOS user. Settings can include
your writing profile, digest instructions, and folder paths; server URLs are
shown without user names, passwords, or query strings, and API keys are never
returned. An agent can change preferences and narrow what LokalBot captures or
sends, for example turn capture off or add an exclusion. A change that would
widen it, such as turning on capture, a data source, autocomplete, or dictation,
approving a server, removing an exclusion, or changing retention, waits for you:
LokalBot posts a notification (or opens its approval window when notifications
are off) and shows a card naming the program that asked and every change in the
request, with lists showing each entry added or removed. Nothing changes unless
you click Approve, which applies only the changes the card shows. If your settings
change while it waits so that approving would allow more, the card shows the new
changes and asks again. Requests expire after five minutes. A shorter retention policy shows the same cleanup review as Settings,
and approving deletes only what it lists. `lokalbot-cli import` can ask LokalBot to import
another app's meetings from files it names; LokalBot reads the files itself, and
the card shows the paths and how many new meetings they hold before you approve.
`lokalbot-cli reprocess` can ask LokalBot to summarize a meeting again, or to
transcribe it again first, without a card: it does what Reprocess in the meeting's
menu does, with the notes model and language you chose in Settings, and keeps the
previous notes.
`lokalbot-cli secret set` can save an
API key, also only after you approve it; the card shows the key's last four
characters, and keys are never read back. Each change is recorded, with the
program that made it, in the library's `diagnostics/settings-changes.jsonl` and
listed under the toggle with Undo. Turning the toggle off declines every request
still waiting. When LokalBot is not running, these commands start it in the
background, which also starts the capture and schedules you have turned on.

An agent setting LokalBot up for you can ask for this access with
`lokalbot-cli setup start`. The CLI leaves a short-lived request in the
library's `control/` folder, and LokalBot shows it in a window that names the
program that asked. Only clicking Allow turns access on. If the agent also
asks to read meetings, screen memory, or Files (`--meeting-library`,
`--screen-memory`, `--files`), each appears as a separate box (**Let agents
read your meetings**, **Let agents read screen memory**, **Let agents search
your files**), off unless you tick it, and shows as ticked under External
agents afterwards. Don't Allow leaves everything off. With access, the agent can
also choose a model preset (which downloads models), show you macOS permission
prompts, set launch at login, and restart LokalBot when macOS needs it. The
permissions themselves are always yours to grant.
This toggle grants no meeting-library, screen-memory, personal-context, or
file access, and none of those grants it.

**Open in Claude** and **Open in Codex**, in a meeting's More menu, start a new
conversation in that installed app with the meeting's title, summary, and as much
of its transcript as fits already typed into the composer. LokalBot hands the
text only to that app on this Mac; it is sent only if you press Send there, under
that app's privacy terms. This does not enable Agent Access.

**Open in Claude Code** and **Open in Codex**, in an action item's menu on the
meeting page, in Actions, and on Today, start a new Claude Code session or Codex
chat with a prompt already typed in. The prompt holds the action's text, owner,
due date, and status; the meeting's title, start time, and LokalBot meeting ID;
and the paths on this Mac of the meeting's summary, your notes, and its
transcript. An action that came up in several meetings lists up to five of them.
LokalBot hands the prompt only to that agent on this Mac: to the Claude app's
Code tab, or to Claude Code in a terminal through its `claude-cli://` link when
the Claude app isn't installed, or to the Codex app through its `codex://` link. Nothing is sent until you press Enter or Send
there. Once you do, the prompt goes to Anthropic or OpenAI, and the agent can
open the listed files with its own file access and permission prompts and send
what it reads too, under that agent's terms. LokalBot can't limit what the agent
reads. This does not enable Agent Access. Claude Code and Codex record these
sessions like any other, so LokalBot reads them back as coding-agent evidence
while **Read coding agent sessions** is on.

**Hand off** is off until you turn on **Enable the Hand off shortcut** in
Settings → Ask. Pressing the shortcut, or **Hand off this window** in the
menu bar, reads the focused window once: all of its Accessibility text,
including text scrolled out of view, any selected text, and a screenshot when
Screen Recording is allowed. When the window shares little text, the
screenshot's text is read on this Mac. Excluded apps and sites, and windows
with a password field, are not read. Credentials, card numbers, and IBANs are
redacted, and a screenshot is dropped when anything was redacted. Nothing is
added to screen memory, and Hand off works with screen memory off. Your Think
model writes a brief from the text, under its own local or remote setting; you
can edit it, write it again, or skip it. Nothing else happens until you press
**Hand Off**. Then LokalBot saves a folder under `handoffs/` in the library,
private to your user, with the brief, a manifest, the window's text, and the
screenshot, and deletes it after 7 days. **Claude Code** and **Codex** open
with a prompt of up to 5,000 characters that points at that folder; nothing is
sent until you press Send there, and the agent then reads the folder with its
own permissions. **Agent Mode** gets a new task with a copy of the folder in
its working folder and the window's text attached; it waits for Send unless
**Start handoffs automatically** is on. **Copy** puts the brief and the
folder's location on the clipboard.

**Shadow Mode** is off until you turn on **Enable Shadow Mode shortcut** in
Settings → Ask. Pressing or holding its shortcut captures your cursor position,
the UI control under the pointer, the Accessibility controls and text of the
window under the cursor, and (when Screen Recording is allowed) a display image
and a 512x512 crop around the cursor. Shadow Mode never runs an always-on
microphone or wake-word listener; the microphone opens only while you hold or
toggle the shortcut, and its temporary WAV file is deleted as soon as
transcription finishes. Excluded apps, password managers, excluded domains,
private browser windows, and windows with a password field are skipped. When a
full display image is captured, visible windows belonging to excluded apps or
private browser windows are painted solid black before encoding. Credentials,
card numbers, and IBANs are redacted, and pixels are dropped whenever any text
is redacted. Captured images stay in memory only and are never saved to disk or
screen memory unless you explicitly click **Send to Agent Mode**, which writes
an ordinary 7-day `handoffs/` package. Your spoken question and captured
context go to your configured Think model under its own local or approved-server
setting (with images attached only when the model supports vision, and otherwise
Accessibility text and on-device OCR); revoking a remote approval stops an
active turn immediately. When **Allow read-only memory lookups** is on, the
model starts with zero library history in its prompt and may make up to three
narrow read-only calls to the sources you enabled (meetings, screen memory text,
Files, coding-agent notes, and Personal Context). Spoken answers are synthesized
locally on this Mac with Kokoro 82M and their temporary audio file is deleted
when playback stops. Shadow Mode never clicks, types, modifies files, or runs
commands on its own.

Screen pixels and captured text follow the configured retention window by
default. A screen moment you explicitly save retains its encrypted pixels,
captured text, and semantic search vectors (of its text and, with visual
context, of its picture) until you unsave or delete that moment. Two other
copies of screen pixels sit outside that window: the screenshot in a Hand off
folder, deleted after 7 days, and the crop saved with a Live Radar screen
answer, which stays in the meeting folder until the meeting is deleted.
Excluded apps and domains, private or incognito browser windows whose title
marks them as private, and focused secure fields are skipped. Detected credentials,
payment card numbers, and IBANs are redacted and
cause the associated pixel payload to be dropped; no detector is perfect, so
exclude any source whose content should never be retained. A window with little
accessible text is checked through text recognition; when recognition gives no
answer in time, that window's pixels are not kept. Daily-memory exports,
meeting note exports, and routine outputs are ordinary unencrypted Markdown files
written only to folders you choose and remain there until you remove them. A
meeting note holds the meeting's summary, action items, the names of the people
and tracked projects involved, and, unless you turn it off, the transcript;
detected credentials are redacted before it is written. Turning meeting note
export on writes notes for meetings already recorded too. LokalBot refreshes a
note only while it is unchanged since LokalBot wrote it, and does not write a
meeting again after you edit, move, or delete its note. Routines have fixed
local read scopes and cannot run scripts, contact services, send messages, or
modify source meetings.

Visual capture includes only the focused window checked through Accessibility;
background and child windows are excluded. If the focused window cannot be
established, text and pixels are skipped. Some apps, such as Chrome, do not
report which element has keyboard focus; their windows are captured only while
no password input field is visible among the inspected window elements, and a change
in that state during capture discards the pixels. Activity tracking
records excluded apps and excluded sites as anonymous “Private” duration blocks.
Every other window keeps its app name, and its title unless a password field is
focused or a site exclusion cannot be ruled out.

Browsers and web-based apps are tracked and captured like native apps, except
that private or incognito windows whose title marks them as private are treated
as anonymous "Private" blocks and skipped for text, pixels, selection actions,
and autocomplete. A browser that does not mark private windows in its title
cannot be told apart automatically, so add the browser or site to exclusions if
you want it kept out.
App/domain exclusions and secure-field checks always apply. A site exclusion
also covers pages framed inside another page, so a window that frames an
excluded site is skipped, and while site exclusions are configured a browser
window is skipped when its address, or a framed page's, cannot be read. Web
addresses are kept without credentials, query, or fragment.
Accessibility text is limited to visible-character
ranges and fully visible static labels within the window/scroll viewport; whole
document values, selected text, help, and descriptions are not collected. If an
app does not expose a usable visible range, text capture may be incomplete.
Pausing, changing exclusions, or disabling capture invalidates pending work
before any pixel file or text record is committed.

People and Projects are derived on this Mac from meeting metadata, summaries,
transcripts, outcomes, applied speaker names, Dream projects, and activity
titles each time they are shown. Projects stores only what you choose in it:
the names of projects you track and suggestions you mark **Not a project**
(`projects/tracked.json`), and the "Where it stands" notes
(`projects/summaries.json`). Deleting a meeting withdraws every note that used
it; **Stop tracking** deletes the project's note. People stores only the
corrections you make there — names you choose, people you merge, and entries
you mark **Not a person** — in `people/curation.json`, keyed by opaque person
ids, never by attendee addresses; undoing every correction deletes the file.
While **Use calendar to improve detection** is on and Calendar access is
granted, People also reads the next seven days of calendar meetings to show
who is coming up and a person's next meeting. It matches attendees to people
on this Mac, keeps the result in memory only, and never shows an address.
Tracked project names are
also added to meeting transcription vocabulary when **Add names LokalBot
already knows** is on. Your Mac account name is read
only to leave you out of People. **Suggest actions that look done**
reads retained screen text locally to offer Mark Done on an open action; it
never changes an action by itself and sends nothing. Captures you dismiss are
remembered in local preferences so they are not offered again. A meeting's
page lists the titles, documents, and URLs captured on screen during the call
from the same retained screen memory.

Autocomplete learning stores encrypted accepted examples for at most 30 days
and reuses them only in the same positively identified document. Mail, chat,
and unknown document contexts do not learn or reuse examples. Settings →
Autocomplete → **Forget learned text** removes the stored examples and cancels
pending learning writes.

Autocomplete keeps local counters, shown under Settings → Autocomplete → **Usage and
timing**: suggestions generated and accepted, generation time, and, for each
kind of app (native apps, browsers, chat, email), the wait from your last
keystroke to a visible suggestion, whether accepted text then appeared in the
field, and whether you deleted or undid it at once. To check an insertion,
LokalBot compares the end of the text before the caret with what it inserted.
That comparison is held in memory for about a second and a half and then
discarded; only the outcome is counted. No typed text, app name, or window title
is stored. **Reset** clears the counters, and **Copy measurements** puts the
counts on the clipboard only when you click it.

Settings → Autocomplete → **Statistics** shows how much autocomplete wrote for you.
For each local day and month it counts the suggestions shown and used, the
words and characters accepted, and accepts deleted or undone at once, each also
by kind of app and by autocomplete model, plus accepted typo corrections. To
work out the share of your text and the time saved, it also counts the
characters you type yourself while the focused field, as last read, is one
where autocomplete could suggest, and the total and number of pauses of up to a
second between them. Password fields, excluded apps and sites, terminals,
LokalBot itself, and typing while autocomplete is off or a meeting records are
left out; because the focused field is read periodically, the first few keys
after moving into such a field can still be counted, as numbers only. No typed
text, app name, site, or window title is stored. Daily counts are kept for 92
days and monthly counts until you clear them; **Clear statistics** deletes
both, and **Reset** under Usage and timing leaves them alone.

Autocomplete also has a separate **Use visible text above the field** setting.
It is on for new installs and only takes effect while Autocomplete itself is on;
settings saved by earlier versions keep their choice, which was off unless you
turned it on. Onboarding says so where Autocomplete is prepared, and Settings →
Autocomplete turns it off. It reads Accessibility labels and messages in the focused
field's column, up to 600 points above it, within the same visible window/pane.
It selects at most three excerpts within 420 characters. Hidden/offscreen text,
other inputs, sidebars, toolbars, secure fields, credential-bearing snippets,
and excluded apps/sites do not enter the prompt, and private or incognito
browser windows are never read. Unknown browser origins abstain. Shared capture exclusions and autocomplete exclusions both apply.
This setting does not enable screen recording, screenshots, OCR, saved screen
memory, or external access. Context is processed locally and held only in memory,
and leaves this Mac only inside requests to an autocomplete server you chose;
context-grounded acceptances are excluded from saved learning. The setup preview
never reads the screen: with this setting on, the rehearsal in Settings uses its
own synthetic sample conversation as the nearby text. The nearby text is read
when the field gets focus and refreshed in the background at most every three
seconds while you type, so a suggestion may use text that changed in the last
few seconds. It is held for the focused field only and forgotten when focus
leaves it or moves to another field. Turning the setting off or excluding
the app or site forgets it at once and discards any suggestion that used it.
Tab performs no screen traversal.
Apps that do not expose visible static text through Accessibility get ordinary
autocomplete without this additional context.

Autocomplete also has a **Use the focused window as context** setting. It is on
for new installs while settings saved by earlier versions keep it off unless
you turned it on, and it only takes effect while Autocomplete itself is on and
Screen Recording is already granted; Autocomplete never asks for Screen
Recording. **Use clipboard as context** and **Enhanced Chromium accessibility**
are off by default. Settings → Autocomplete turns each on or off.
While you type in a field, Autocomplete captures only the focused window,
recognizes its text on this Mac with Apple's Vision framework, and drops the
image. Text inside the field you are typing in is left out, since it is already
your draft. Up to 2,000 characters enter the local completion prompt: lines in
the field's column above it first, nearest the field first, then the rest of
the window. Lines that look like credentials, payment card numbers or prompt
instructions are omitted. Excluded apps and sites, private or incognito browser
windows, and browser pages whose address is unknown are never captured; shared
capture exclusions and autocomplete exclusions both apply. The window is read in
the background, never on a keystroke or on Tab: when a field gets focus and at
most every four seconds while you type in it, so a suggestion may use text that
changed in the last few seconds, and lines that scrolled out of view can stay in
use for up to a minute. The text is held in memory for the focused field only
and forgotten when focus leaves it or moves to another field or window, or when
this setting or an exclusion changes; a suggestion that used it is then
discarded. It is never saved, added to screen memory or used for local
learning, and it leaves this Mac only inside requests to an autocomplete server
you chose. Once the window has been
read, its text replaces the nearby Accessibility text above.

Some fields, such as text areas in Chrome, do not report where the caret is.
For those, when Screen Recording is already granted, Autocomplete captures the
focused field's own frame, finds the line that ends at the caret with on-device
text recognition, and keeps only the caret's position. The image and the
recognized text are held in memory while this runs and then discarded; nothing
is saved, sent, or added to screen memory. It never runs for secure fields,
apps excluded from screen capture or autocomplete, or, while any site is
excluded from screen capture, a browser page whose address is unknown or
excluded. Without Screen Recording the suggestion is shown just outside the
field instead.

Autocomplete has separate, off-by-default **Use meeting and work memory** and
**Use screen-derived work memory** settings. When enabled, it can include up to
two short, relevant facts from the last 90 days in its completion prompt.
Meeting sources include current notes, summaries, and outcomes with saved
corrections. With both relevant settings enabled, selected visible excerpts can
also supply project names for this local lookup; of window text, only the 600
characters nearest the field are searched. Visible-context permission
alone does not authorize saved-memory retrieval. Work memory includes attributed
projects and goals; screen-derived memory can include distilled screen/activity
and daily-journal facts. These two settings are the whole permission to read
saved work memory. They read what is already saved whether or not **Review the
day overnight** is on, and they never start or schedule a review. Turning
Overnight review off stops new reviews without withdrawing either grant;
**Clear work memory** deletes the saved facts. Facts combining meeting and screen
sources require both autocomplete grants. Unattributed legacy memories are
excluded. This does not enable new capture, read raw screenshot pixels or OCR,
or grant external-agent access, and the facts reach a remote model only inside
requests to an autocomplete server you chose.

A saved fact is used only when the writing is about it. Either the writing names
the fact's source — at least half of the distinctive words of the meeting title
or project name appear in your draft, the window title, or the selected visible
text — or the fact shares several distinctive words with your own draft or
window title, one of them written as a name. Everyday wording, weekdays and
months, and app names never count, and a notes line that only restates its
source's title, such as a heading, is left out. Writing that names nothing
distinctive is answered without opening the library.

Autocomplete reads current source files and checks for source changes before
presenting or accepting a completion. Editing/deleting sources or revoking
access cancels affected pending and cached suggestions. No additional memory
store is created, and memory-grounded accepted suggestions are not copied into
autocomplete's learned examples. Text already accepted into another app remains
there until you remove it. The setup sample never reads saved memory; a personal
preview uses the enabled settings. Settings shows each setting's effective state
(available, unavailable and why, or nothing saved yet), the titles of the sources
the last suggestion used, and when a lookup found nothing relevant.

Dictation Compose has three independent, off-by-default grants: **Use visible
text above the field**, **Use meeting and work memory**, and **Use screen-derived
work memory**. Autocomplete's grants do not enable these. Nearby text uses the
same bounded Accessibility selection described above, with shared app/domain/
private-window exclusions. No screenshots are needed for this setting. Saved
facts use the current-source limits above; title matches in the spoken request
or authorized screen context establish relevance. Mixed provenance requires both
dictation memory grants. As with autocomplete, these grants read saved work
memory whether or not Overnight review is scheduled. No new saved-memory store
is created.

These sources assist explicit Compose writing requests such as “reply” or “draft.”
Directly dictated sentences do not invoke the nearby-text or saved-memory
providers and get no added context. The existing **Use the focused window as
context** option remains separate: when enabled, focused-window OCR may begin
during recording before the spoken request is known. After ASR, directly dictated
sentences cancel unused OCR and do not include it in the composition prompt.
Transcribe never invokes any of these context providers or a rewrite model.

Context requires the verified focused window and field to remain unchanged and
credentials are redacted before prompts are created. Source edits/deletion,
revoked grants and changed inference destinations invalidate pending composition;
source and permission checks also guard delivery. The transcript remains available
when a composition is rejected. Context is held in memory and this path does not
save pixels or OCR. The configured local Compose model keeps this context on the
Mac; if an approved remote Think endpoint is selected, it receives the spoken
request and any enabled screen context or saved facts included in the prompt.
Dictation displays that disclosure. Text already inserted into another app is
not removed by later source deletion.

Just before pasting, dictation reads up to the bounded text before the caret in
the same focused field once, to decide whether the text needs a leading space or
a lower-case first word. After pasting, it reads that text again once or a few
times within about a second, to confirm the text arrived. It reads only the
exact field the text was pasted into, identified when
dictation started, and never a secure field; when that field could not be
identified, nothing is read back. The read is compared in memory and discarded; nothing from it is saved,
logged or sent anywhere. With **Learn from my dictation** on, it also reads
that window's title and page address once, under the same rules, to apply
the exclusions described under Personal Context. Apps on the shared exclusion list are not read, and a
field that cannot be read is left unchecked. When the text is missing, the
dictation overlay offers to copy it. The chosen dictation microphone is stored as
a device identifier in Settings.

**Recent dictations** keeps the last 10 dictation results (the delivered text,
or the spoken words when Compose fails), with the time and the app each was
dictated into, so one can be copied again after the clipboard changes or the
Mac restarts: from the menu bar, **Recent dictations** on the Dictation page,
or the **Copy last dictation** command. They are saved in the library folder as
`recent-dictations.json.enc`, AES-GCM encrypted with the same per-install key
as saved Ask conversations, readable only by your account (0600), and flushed
to the drive after each dictation so a crash or power cut doesn't lose them.
A result older than 7 days is dropped when LokalBot starts or saves the next
dictation, and any beyond the newest 10 right away; **Clear** deletes the file. They are never logged or sent anywhere. Text meant
for a password field is never kept.

Selection actions are off by default (Settings → Ask). When
enabled, pressing their shortcut reads the text selected in the frontmost app
once, through Accessibility. Apps on the shared exclusion list and secure
fields are not read. When an app does not expose its selection that way,
LokalBot sends that app ⌘C, reads the copied text, and restores the previous
clipboard (marked as generated, so clipboard managers skip the restored copy).
The app's own copy may still be recorded by a clipboard manager, as any copy
you make would be, and a password manager's concealed copy is never read. The
selection, the instruction, and the result are held in memory while the panel
is open and are never saved or logged. Built-in rewrites send only the
selection and the instruction to the Think model. Actions marked “with my
memory”, and typed instructions unless you turn that off in the panel, also
search your meetings the way Ask does and add the matching excerpts and
Overnight review's work memory to the prompt; the panel lists the meetings
used. The configured local Think model keeps all of this on the Mac; an
approved remote Think endpoint receives the prompt. Replacing the selection
or inserting at the cursor first checks that the same field still has focus
with the same selection, never pastes into a secure field, and otherwise
copies the result to the clipboard instead.

Optional media pause uses macOS
Automation for audible supported players and browsers. It pauses finite
prerecorded media, excludes live MediaStream/infinite streams and supported
conference domains, and resumes only marked elements. macOS controls whether
Automation is permitted.

Manual OCR benchmark exports are separate from the app: they require an explicit
decryption flag and produce owner-only ordinary image/text files. Private model
runs require a pinned cached revision, safe tensor weights, disabled remote model
code, and a network-denied macOS sandbox. Delete exported fixtures and results
after review; application retention does not manage benchmark copies.

## LokalBot for Linux and Windows

The Linux and Windows app (`LinuxWindows/`) follows this policy with these
platform differences:

- **Storage.** The library is in `~/.local/share/LokalBot` on Linux and
  `%LOCALAPPDATA%\LokalBot` on Windows, with logs in its `logs` folder. API
  keys, the ChatGPT plan sign-in, and the screen-image key are kept in the
  system credential store (Secret Service on Linux, Windows Credential
  Manager). Ask conversations, Personal Context and the dictation learning log
  are AES-GCM encrypted under a per-install key there too. Without a reachable
  store, new conversations stay in memory and existing plaintext ones stay as
  they are until they can be encrypted. A file from another computer can't be
  opened and is kept as is.
- **Imported recordings** are read without being changed or moved, as on
  macOS, but their audio is kept as a 16 kHz WAV copy rather than AAC. Merged
  meetings also keep WAV tracks. A Mac reads these tracks too. The bundled
  sample meeting is imported and kept out of personal memory as on macOS.
- **Screen context** is off until you turn it on.
  - Visible text is read through accessibility first (AT-SPI on Linux, UI
    Automation on Windows). Otherwise on-device OCR is used: the recognizer
    built into Windows on Windows, and the Tesseract program on Linux if it's
    installed, in your app and system languages. ocrs is the fallback for Latin
    letters. Its models and Tesseract's language data download only when you ask
    for them in Settings or choose screen context during setup.
  - On Linux, Tesseract gets a window's pixels over a pipe from memory, and they
    are never written to a file for it. Only the text it returns is used; nothing
    else it prints is kept or logged.
  - Secrets are redacted before anything is stored, and an image is dropped
    when anything was redacted.
  - Excluded apps and sites, private and incognito windows, focused password
    fields, the lock screen and LokalBot's own windows are not captured.
  - Images are kept only in the text-and-images mode, encrypted with AES-GCM
    under a key in the credential store; without one, only text is kept.
    Retention works as described above.
- **Autocomplete** is off until you turn it on.
  - It reads the focused field's text around the caret, and nearby visible
    text, through accessibility.
  - It never reads password fields, terminals, excluded apps or LokalBot's own
    windows.
  - On Wayland it works as the desktop's input method instead: on Sway and
    Hyprland when you turn it on, on GNOME when you also choose LokalBot as an
    input source, and on KDE Plasma when you also choose LokalBot under System
    Settings → Keyboard → Virtual Keyboard. While a text field has focus, the
    desktop gives LokalBot the field's kind and up to 4,000 bytes of the text
    around the caret, without LokalBot asking the app. In a password field, a
    terminal, an excluded app, LokalBot's own windows or an app it cannot name,
    that text is dropped unused as soon as the field is identified, and nothing
    is suggested. Nearby visible text still comes through accessibility.
  - On KDE Plasma, Plasma starts a small LokalBot process for the session
    (`lokalbot --kwin-input-method`), because it talks to an input method only
    over a connection it opens itself. That process passes the field to the
    LokalBot app through a socket in LokalBot's private runtime folder that only
    your user can open, and sends the text around the caret only while
    autocomplete is on and the app is running. It keeps no text and writes no
    file but that socket. With the app closed it reads no keys and shows
    nothing, and typing is as it is without an input method. The window in front
    is named by a short KWin script, as for day memory, so excluded apps are
    refused before their text is used.
  - Keys on Wayland: on Sway, Hyprland and KDE Plasma, LokalBot sees your keys
    only while a suggestion shows, and passes on every one but the accept keys
    and Esc. On GNOME, while LokalBot is the chosen input source, the desktop
    asks it about every key press in a text field except in password fields,
    where GNOME takes it out of the way. It compares the key to the accept keys
    when a suggestion shows, and answers. Neither keys nor the text around the
    caret are kept or logged, and choosing another input source or virtual
    keyboard, or turning autocomplete off, ends all of this.
  - It stores only encrypted examples accepted in identified documents, for 30
    days, and estimated counts in `cotyping-stats.json` and `cotyping-usage.json`.
    Suggestions come from the local Autocomplete model or a server you approve,
    and accepted text is typed into the field without the clipboard.
  - Window text needs on-device OCR, and uses what screen context uses. It
    never starts a download.
- **Agent Mode** is off until you set it up.
  - Setup downloads Bun from GitHub and the pi agent packages from npm, both
    pinned and checksum-verified.
  - File changes and commands need your approval. As on the Mac, read-only
    lookups of your own library (`lokalbot-cli brief`, `list`, `get`,
    `search`, under the same rule as above) run without asking at every
    level when the task's model runs on this computer, a loopback server
    included; with a remote server, a subscription plan or a model whose
    place is unknown they ask as before. The rule reads Bash commands, so on
    Windows without Git Bash, where commands run in PowerShell, every lookup
    asks. The app has no Agent Mode hand-offs, so there is no hand-off
    exception. Session history stays in the library.
- **The live transcript preview** runs only when you start it during a
  recording. It uses the local transcription model and is not saved; the
  full transcript replaces it after the meeting. **Turn-by-turn live text**
  (Settings → Meetings → Processing, off by default) makes it cut the audio
  at pauses on this Mac and transcribe one turn at a time, so a turn's text
  follows its speaker by about a second and Live Radar reads after each
  turn. It changes when text appears, not where audio goes: the preview
  still uses the Transcribe model you chose.
- **Calendar** is off until you turn on **Use calendar to improve detection**
  in Settings → Meetings. Instead of the Mac Calendar it reads:
  - private calendar links you add (an iCal feed such as Google Calendar's
    secret address or a published Outlook calendar, or a CalDAV collection).
    Each link is fetched from its own server every five minutes while
    calendar use is on, over an encrypted connection; a plain `http://` link
    is read only from a calendar server on this computer. Links can carry
    credentials, so they are kept only in
    the system credential store, and only their host appears in Settings and
    in logs;
  - on Linux, the calendars of Evolution Data Server (including GNOME Online
    Accounts), read on this computer over D-Bus.
  Events stay in memory. Matched recordings keep the same metadata as on
  macOS, including the agenda only with **Use invitation agendas**. The
  addresses you enter as your own are kept in settings to leave you out of
  attendee lists and skip invitations you declined. The pre-meeting brief on
  Today is written only by a Think model on this computer and is not saved.
- **Remote Think** is off until you choose a server or plan under Settings →
  Models → Online services and turn on its approval. The built-in model on this
  PC stays the default.
  - An Anthropic API URL (`api.anthropic.com`) uses its Messages API with
    prompt caching, as described above; Agent Mode reaches the same origin
    through Anthropic's OpenAI-compatible endpoint.
  - With OpenRouter, every Think request asks for private endpoints only:
    providers that do not collect inference data. **Follow my OpenRouter
    privacy settings** asks you to confirm, then leaves provider eligibility
    to your OpenRouter account, API key, workspace and guardrail settings.
    Reading OpenRouter's endpoint list for the model's context window sends
    only the model id, with no API key and no content.
  - The ChatGPT, Claude, Antigravity, and Gemini plans each need their own
    approval, separate from any API-server approval for the same company.
    Agent Mode can use the ChatGPT plan through the same per-task relay on
    `127.0.0.1` as on macOS, so the agent runtime never holds the plan's
    tokens; it can't use the Claude, Antigravity, or Gemini plans. ChatGPT
    sign-in returns to a listener on `127.0.0.1` (port 1455, or a free port
    when that one is taken). Its tokens, app registration and random
    per-install id are kept only in the system credential store, split across
    several entries where an entry is small; without a credential store the
    sign-in fails before your browser opens, and nothing is written anywhere
    else.
  - The Claude, Antigravity, and Gemini plans run the CLIs you installed and
    signed in to yourself (`claude`, `agy`, or `gemini` on your PATH, in
    standard install locations, or resolved from npm `.cmd` shims on Windows
    without passing arguments through `cmd.exe`). They use the same private
    temporary folders, tool-isolation layers, and stdin transport as on macOS,
    and LokalBot never reads their credentials or `~/.gemini/` files.
- **Updates.** While "Check for updates automatically" is on (the default),
  LokalBot reads one small update feed for its platform from GitHub Releases
  when it starts and once a day; "Check for Updates…" reads it on request.
  The request carries LokalBot's version in its user agent and no library
  data. The update archive downloads only when you choose Install and
  Relaunch, and is checked against its pinned size, SHA-256 and the release
  signature before it is unpacked.
- **Dictation** is off until you turn it on. **Use the focused window as
  context** is off on a new install. Its audio stays in memory unless you turn
  on **Keep dictation audio files**, which saves WAV files in `dictations/` in
  the library. Where a Wayland desktop reports nothing about focus, dictation
  still pastes, because the destination cannot be checked. Media pause uses
  MPRIS on Linux and System Media Transport Controls on Windows, reads each
  player's status and, on Linux, page address, and stores nothing; Windows
  can't see a browser session's page, so conference-domain and live-stream
  exclusions don't apply there. The tray menu shows a preview of recent
  dictations; on Linux other apps on the session bus can read it. The text is pasted through the clipboard, and your
  previous clipboard comes back about 300 ms later; when pasting isn't
  possible, the text is left on the clipboard instead. **Recent dictations**
  keeps the last 10 results (or the spoken words when Compose fails), with
  the app each was dictated into, so one can be copied again from the tray
  menu or Settings → Dictation: in `recent-dictations.json.enc` in the
  library, AES-GCM encrypted with a per-install key kept in the system
  credential store, owner-only on Linux, and flushed to the drive after each
  dictation. Without a credential store they stay in memory until LokalBot
  quits. A result older than 7 days is dropped when LokalBot starts or saves
  the next dictation, and **Clear** deletes the file. Text dictated into a
  password manager is never kept; password fields in other apps can't be
  detected there. **Learn from my dictation** works as on macOS once you turn it on.
- **Meeting detection** looks at which apps are using the microphone
  (PulseAudio source outputs on Linux, WASAPI capture sessions on Windows) and
  by default asks with a notification before recording. System audio comes
  from the detected meeting app alone where it can be separated (PulseAudio or
  PipeWire sink-input monitors on Linux, WASAPI process loopback on Windows 10
  build 20348 or later). Otherwise it comes from the whole output, so anything
  else playing is recorded too. While a browser holds the microphone, LokalBot
  reads its accessibility tree for a Google Meet room and its call controls,
  keeping only the room address; it never turns system accessibility on.
  **Detect other browser calls** and additional call apps work on Windows only;
  a configured app also matches the helper processes it starts, so shells,
  terminals and system hosts such as File Explorer cannot be chosen.
- **Permissions.** There are no macOS-style permission prompts. Windows uses
  its own microphone privacy setting (Settings → Privacy & security →
  Microphone, "Let desktop apps access your microphone"). On Linux, Wayland
  desktops may show portal prompts for screenshots and global shortcuts, some
  apps expose their text only once system accessibility is on, and GNOME needs
  the Window Calls extension for app and window activity.
- **External agents.** Settings → AI agents has a separate switch for each
  kind of data, where macOS has boxes under one switch: the meeting library,
  files, agent notes, screen memory, and What I shared about myself. The same
  commands work under the same toggle: the socket lives in your private
  runtime folder, or is a named pipe only your user can open on Windows, and
  `permissions` reports what the desktop allows instead of showing prompts.
- **Selection actions** work as on macOS, with Ctrl+C for ⌘C. Terminals are
  never sent Ctrl+C. On X11 the primary selection is read only when the
  frontmost app owns it; on Wayland it is not read. Apps without accessibility
  cannot be checked for a focused password field, so LokalBot relies on toolkits
  refusing to copy from one; results there are copy-only.
- **Coding-agent sessions** are read only after you choose it in setup or
  Settings → Screen & activity, even if an earlier version or a Mac saved the
  setting as on. Until then nothing under `~/.claude`, `~/.codex`,
  `~/.gemini/antigravity*`, or `~/.t3` is opened, and sessions a Mac recorded
  in the library aren't used.
- **Coding-agent notes.** **Read coding agent notes** is under Settings → Screen
  & activity, off until you turn it on after a notice, and works as described
  under [Data stored on your Mac](#data-stored-on-your-mac): the same files are read
  from `.claude/projects/*/memory` and `.codex/memories` in your home folder
  (`%USERPROFILE%` on Windows), never instruction files, and the notes are a
  search source only, in Ask and Quick Recall. The copy is `agent-notes.sqlite`
  in the library, with mode 0600 on Linux; on Windows it is protected by your
  user profile's folder permissions. Turning the setting off deletes it.
  External agents can search the notes only while **Allow external agents to
  search agent notes** is on in Settings → AI agents.
- **Review the day overnight** is under Settings → Daily review, on by default as
  on macOS.
- **Remembered voices.** The key is in the system credential store; without one,
  names stay on the transcript and no voice is kept. A voice match is only
  offered: it starts picked in **Name speakers**, and only **Save names** names
  the speaker. Sealed voice files are per install: on another computer they stay
  untouched and voices aren't remembered there. A meeting deleted while voices
  can't be opened is still deleted, this is reported, and its contributions leave
  at the next opening.
- **Files you choose.** Page counts and durations come from the files' own
  headers. Words in screenshots come from screen text recognition only if it's
  already available, and matched files open in their default app. A scanned page
  is read only when its picture is stored as a JPEG or plain raster; JBIG2, CCITT
  and JPEG 2000 scans stay unread.
- **Remote servers.** Think and Agent Mode refuse plain HTTP to any non-loopback
  server, including private and Tailscale addresses, even once approved. A
  transcription server you approve receives audio and vocabulary: clips of at most
  15 seconds, asked for text only unless the model is known to return word times,
  and redirects aren't followed. Without word times, clips are cut at speaker
  turns; there is no forced aligner.
- **Agent handoff.** When no `claude://`, `claude-cli://` or `codex://` link is
  registered, LokalBot starts the installed command-line agent in a new terminal
  and copies the prompt to the clipboard for you to paste. It never passes the
  prompt on a command line, and nothing is sent until you send it there.
- **Phones and tablets.** Settings → Phones & tablets works as described under
  [Phones and tablets](#phones-and-tablets), with this computer in place of the
  Mac. The long-term key is kept in Windows Credential Manager or the Secret
  Service; if neither can be reached, sharing stays off and says why. The local
  network announcement uses mDNS under the same neutral name, which also replaces
  the computer's host name in it. Windows Firewall may prompt when sharing starts,
  and a firewall can block the port on either system; Settings says what to allow.
- **Mac-only features.** Email, Live Radar (with screen answers and live
  answers), fast live text, Follow-through, Hand off, and Shadow Mode are not in the Windows
  and Linux app yet, so none of their data is collected or sent there.
- **Network access** is limited to model and runtime downloads you request
  (models from Hugging Face, or HF-Mirror or ModelScope if you choose them,
  and GitHub, the llama.cpp runtime from GitHub, the OCR model from the ocrs
  project's storage, Tesseract's language data from GitHub), Agent Mode setup,
  update checks, AI servers and subscription plans you approve, and the
  calendar links you add. Setup counts as asking: once its window opens, the
  models your choices there need (transcription, Think, search by meaning and
  the llama.cpp runtime, and screen text or autocomplete when you choose them)
  download in the background while you finish it. If huggingface.co may be
  blocked (Simplified Chinese or a mainland-China locale) and it's still the
  source, setup waits until you choose a source or start the download. If you
  already installed the llama.cpp runtime and an app update moves to a new
  build, LokalBot downloads that build from GitHub on its own, checks it
  against its pinned size and SHA-256, and removes the old one. CUDA is the
  exception: it waits until you set it up again. Removing the runtime in
  Settings stops this.

## Security and changes

No software can promise absolute security. Please report vulnerabilities using
the private channel in [SECURITY.md](SECURITY.md). Material changes to this
policy will be documented in the repository and release notes with a new
effective date.

## Contact

For privacy questions, open a support issue using the contact path in
[SUPPORT.md](SUPPORT.md). Do not include recordings, transcripts, secrets, or
other sensitive data in a public issue.
