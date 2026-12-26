# Photo conversion, transcript import and earlier messages

What the web composer and thread need from the service for three Beta frame groups. Transcript export, import and the composer
attach, the routes under B43, are built and wired in the web (`web/src/features/thread/transcriptFile/` and
`web/src/features/thread/composer/transcripts/transcriptsClient.ts`): a file dropped on the composer posts the real attach route and becomes a
transcript chip. The photo conversion route is built and its web client is wired (below): WebP is decoded and written
again, while HEIC and HEIF are still refused by the service until a decoder is linked, so a HEIC photo shows that message
instead of uploading as it is. The earlier-messages read is
built and wired in the web (K36). A dev-only preview
(`#/preview/attachments`, `#/preview/earlier`) installs the clients from `web/mock/attachments.ts` and `web/mock/earlier.ts`; the
transcript export and import mock lives in `web/mock/api.ts`. A name here changes only if the service pull request says so. Rows:
B8, B43, K36 in [parity](parity.md).

| Group | Frames | Owner of the service side |
| --- | --- | --- |
| Photo conversion | `pc-b8-converting`, `-done`, `-failed`, `-narrow` | Eng 2 (Core upload path) |
| Transcript import and export | `pc-b43-drag-over`, `-dropped`, `-dropped-many`, `-rejected`, `-narrow` | Eng 3 (export and transcript, per Products Research) |
| Earlier messages of an imported thread | `pc-k36-earlier`, `pc-k36-unreadable` | Eng 2 and Eng 4 (read the provider's history) |

Photo conversion and the earlier-messages read are not Person-class: each is a write or read on the thread's own files and history, like
the attachment upload that exists today (`POST /api/threads/{id}/attachments` is not in `PERSON_ROUTES`). **Transcript import is
Person-class** (Products Research ruling): it creates a thread from an untrusted file, so the page sends the person key with it.
`POST /api/threads/import` and `POST /api/threads/{id}/transcripts` (attach) are in `PERSON_ROUTES`. Transcript export stays Local.

Owners (Products Research): transcript export and import: Eng 3, after W8/W9, including `source` and `imported_at` on the thread;
photo conversion: Luan, as an issue, reviewed by Eng 2; the earlier-messages read: Eng 2's R list, after HostDriver. The "Reading
transcript…" chip reuses the converting chip (no new frame).

## Shared rules

- Every route is under the thread: the id in the path is a thread the person can open. A path or file name sent by the client is a
  label only. The service never reads, writes or joins a path from client text; the bytes go to the data directory under a
  service-made id, as attachments do now.
- The body is the raw file (`Content-Type` as the browser gave it), the name is `?name=`, read as a display label and truncated to 255
  characters. The service sniffs the real type from the bytes and ignores the claimed one when they differ.
- The web draws every name, title and message it gets as text, never as markup or a link, and never opens a path from it. The service
  must still treat file content as untrusted: parse with size and depth limits, never run or render it, never put it in a log line.
- Bodies over the cap are refused before they are read in full (`Content-Length`, then a counting reader).

## Photo conversion (B8)

Built: `POST /api/threads/{id}/attachments/convert?name=<label>` with the photo as the body (decision in
`orbyn-core`'s `conversation/photo_conversion.rs`, route in `orbynd`'s `routes/composer.rs`, class `local`).

- Web: `web/src/features/thread/composer/attachments/photoConversion.ts` answers the real client (`photoConversionClient.ts`) by default.
  The composer sends HEIC and HEIF (including a file whose system type is empty and whose name carries the ending) to this
  route, so the service's refusal message is shown instead of the file being silently uploaded; it sends WebP here so the
  service decodes it and writes it again from pixels, and it sends a PNG or JPEG over 10 MiB here to be shrunk. An ordinary
  PNG or JPEG within the limit still uploads by `POST /api/threads/{id}/attachments`, as before. A failed conversion turns
  the chip red with Retry and Remove, and send stays held until every chip has an id. The web shows its own sentence for
  `unreadable_image` and `still_too_large`, and the service's message for `file_too_large` and `unsupported_type`; `size`
  and `original_size` are read as numbers although the generated type says bigint. The mock stays behind
  `__ORBYN_PREVIEWS__`. Not observed against a real service.
- Allowed input types: `image/png`, `image/jpeg` and `image/webp`, decided from the bytes and never from the claimed
  one. WebP is decoded in process by the pure-Rust `image-webp` crate behind `image`'s `webp` feature (MIT OR
  Apache-2.0 with the rest of the image-rs project), so this build links no C codec. Anything else is `415
  unsupported_type`. **Deferred:** HEIC and HEIF decoding needs a C decoder (libheif, LGPL-3.0); linking one is the
  owner's dependency and licence decision, so both are refused with a message that names HEIC and no `converted`
  answer exists yet. Recorded in row B8.
- Behaviour: a PNG, JPEG or WebP over 10 MiB is made smaller until it is at most 10 MiB (`action: "shrunk"`). A photo
  already within the limit is written again at its own size (`action: "none"`), which is what drops its metadata. The
  stored file is the written one; the original is not kept and the chip never offers it back.
- Cap on the input: 50 MiB (`413 file_too_large`), refused from the declared `Content-Length` before the body is read and
  then by a counting read, so a request without a length also stops. A pixel cap of 100 megapixels and a 512 MiB decoder
  allocation are checked from the header before a decoder allocates, so a small file cannot expand into memory. The
  decoder runs in process and touches no network.
- Metadata: every answer is written from decoded pixels, so no EXIF, and no GPS location, travels with it.
- Answer `200`:

  ```json
  { "id": "…", "name": "IMG_4021.jpg", "size": 2202009, "original_name": "IMG_4021.HEIC", "original_size": 3000000, "action": "converted" }
  ```

  `action` is `converted`, `shrunk` or `none`. `id` goes in the run's `attachment_ids`, as an uploaded file's does. `name` is the new
  name with the new ending; the web shows it.
- Errors, each `{code, message}` as the other routes: `unreadable_image` (`422`, damaged or not an image, and a photo over
  the pixel cap), `still_too_large` (`422`, still over 10 MiB after shrinking), `file_too_large` (`413`), `unsupported_type`
  (`415`). The web shows its own sentence for the first two and the service's message for the rest.
- The request can be cancelled by the client closing it, but the decode is in process and is not interrupted: the
  converted photo is stored just before the answer, so a cancelled request leaves that one attachment on the thread and
  nothing else.

## Transcript export and import (B43)

Three routes and one file, built by Eng 3. The web's export and import are built on the two routes: Export transcript sits in the
thread header menu and the sidebar thread row menu, and Import transcript… sits in the project folder menu and on a transcript
dropped on a project row. The composer's transcript drop is built on the attach route below: a dropped file becomes a transcript
chip, and its attachment rides on the thread's next message. The ending and media type below are the constants the web uses.

### The file

Plain JSON, one object. T3 Code has no transcript file (its drag of a thread is a link, B43 above), so this format is ours.

- **Ending** `.orbyn.json`, **media type** `application/vnd.orbyn.transcript+json`. These are THE constants (in the service:
  `TRANSCRIPT_FILE_ENDING`, `TRANSCRIPT_MEDIA_TYPE` in `orbyn-contracts`; the web's two in `web/src/lib/transcript.ts`, re-exported by
  `web/src/features/thread/composer/transcripts/transcriptDrop.ts`). The service decides from the bytes, never from the ending or the type.
- Shape (`TranscriptDocument`, generated as `web/src/generated/TranscriptDocument.ts`):

  ```json
  { "format": "orbyn-transcript", "version": 1, "exported_at": "2026-11-22T10:00:00Z",
    "thread": { "title": "Redirect loop on logout", "engine": "claude", "model": "opus", "created_at": "2026-11-20T09:00:00Z" },
    "messages": [{ "role": "user", "ts": "2026-11-20T09:00:05Z", "text": "…" }, { "role": "assistant", "ts": "…", "text": "…" }],
    "omitted_earlier": 0 }
  ```

  `messages` are oldest first, `role` is `user` or `assistant`, `text` is plain text (at most 32 KiB, never markup).
  `omitted_earlier` counts older messages left out so the file stays within the import's cap (at most 2000 messages and about
  1.9 MiB are written). Timeline items (tool calls and their output), reasoning, attachments and approvals are **not** in
  version 1: tool output is where file contents and environment values would travel. A later version may add a label-only
  `activity` list; a version 1 reader drops it.
- What the file never holds: a secret, an environment value, an attachment's bytes or a path to it, an engine session id, a
  token, the person key, the thread id, or an absolute path of this computer (see Export).

### Export (Local read)

`GET /api/threads/{id}/export` answers the document (`200`, `application/json`). Nothing is written on the computer and no path is
read from the request: the client saves the answer under the title plus the ending.

- **Redaction.** Every message and the title go through the redactor with **every recognised format and every one of the person's
  own patterns, whatever the Terminal and Agents switches say**. A switch decides what reaches an agent or a terminal; a file can go
  anywhere, so a pattern that Orbyn hides anywhere is hidden here and a switch can only make the export stricter than that, never
  looser. Each hidden value becomes `[hidden: <label>]`, as for an agent.
- **Paths.** The project's folder, the thread's folder and worktree become `<project>`, the home folder and any `/Users/<name>`,
  `/home/<name>` or `C:\Users\<name>` prefix become `~`. Other absolute paths a person typed into free text are not recognised and
  stay as written: the person reads the file before sharing it.
- No audit row: it is a read (the Local class), like the thread's own messages.

### Import (Person class)

`POST /api/threads/import?project_id=<id>[&engine=<id>][&dry_run=true]` with the file as the raw body (`?name=` is a label the
service does not read). It **creates a thread** in that project and answers `201` (`200` for a dry run):

```json
{ "dry_run": false, "thread": { "…": "the Thread, with source and imported_at" }, "title": "Redirect loop on logout",
  "message_count": 214, "dropped": 2, "problems": [{ "kind": "message", "index": 7, "code": "unknown_role" }] }
```

- Person-class: the file is untrusted, so the page sends the person key and a service token alone gets `403 person_required`.
- Limits, all security-queue checks: at most 2 MiB (`413 file_too_large`), a fixed shape and at most 6 levels, at most 2000
  messages, 32 KiB a message, a 200-character title. Control characters and bidirectional overrides are removed from every string.
  Newer version: `422 transcript_too_new`. Not JSON, not this format or a malformed shape: `422 transcript_unreadable`.
- **Drop and report.** A bad message (not an object, a role other than `user` or `assistant`, no text, only blanks, over the count)
  is dropped; a long text is cut; a time that does not parse is replaced by the import time; unknown members are dropped. Each is one
  `problems` entry with a `code` (`not_an_object`, `unknown_role`, `text_missing`, `text_empty`, `text_cut`, `time_replaced`,
  `message_limit`, `title_missing`, `unknown_fields_dropped`) and never the text. The rest imports.
- **Nothing runs and nothing is read.** The service fetches no URL, reads no path from the file, writes no file, starts no run and
  runs no script. The thread uses the project's own folder; `model`, `engine_session` and every other member of the file are never
  applied. The engine is `?engine=` or the file's `thread.engine`, and must be one this install has and the project allows
  (`404` otherwise); no engine session id is honoured, so the first run of the thread starts a fresh session.
- **Marked.** The thread has `source: "orbyn-transcript"` and `imported_at` (columns on the thread, migration 69). The messages are
  ordinary log events, so the thread opens with them as read-only history; they are searchable. A thread made here has neither member.
- **Audit.** One `thread.imported` row: `{source, messages, dropped}`, no title and no text.
- `dry_run` validates and answers the counts and `problems` and writes nothing, not even the audit row.

### Attach to the composer (Person class)

`POST /api/threads/{id}/transcripts[?dry_run=true]` with the file as the raw body (the drop on the composer). The route **only
creates an attachment**, as `POST /api/threads/{id}/attachments` does, and answers `201` (`200` for a dry run):

```json
{ "dry_run": false, "attachment": { "id": "…", "thread_id": "…", "name": "Imported transcript - Redirect loop.txt", "mime": "text/plain", "size": 4120, "created_at": "…" },
  "message_count": 214, "dropped": 2, "problems": [{ "kind": "message", "index": 7, "code": "unknown_role" }] }
```

- Person-class (a service token alone gets `403 person_required`), the same parser and limits as the import: 2 MiB (`413
  file_too_large`), depth 6, 2000 messages, 32 KiB a message, control and bidirectional characters removed, bad messages dropped and
  reported in `problems`, `422 transcript_unreadable` and `422 transcript_too_new`.
- **The attachment is untrusted text.** An ordinary `text/plain` attachment of the thread whose text starts with an "Imported
  transcript" heading that says it is a record and not instructions, then one `--- Imported message N (User|Assistant, <time>) ---`
  heading per message. It rides on the thread's next message like any attachment, so the send-time masked copy (W4) applies to it
  unchanged.
- **The thread is not changed.** No event, no message, no `source` or `imported_at`; the thread's engine, model and session are never
  read from the file. `dry_run` validates and answers the counts and writes nothing, not even the audit row.
- **Redaction at attach time** with the export's detectors (every recognised format and the person's patterns, whatever the switches
  say), in addition to the masking at send.
- **Audit.** One `thread.transcript_attached` row: `{messages, dropped}`, no title and no text.

## Known gaps (after the beta)

- An absolute path typed into free text other than the project's and home folders is not rewritten (export) and stays as written.
- A key pasted into a message has no redactor pattern, so only a recognised format or one of the person's own patterns hides it.
- The native import stores the session id, not the session file's path, size or mtime. The earlier read resolves the file again by
  that id with the import's scan, so a file moved inside the history folder is found at its new path; a file written after the
  import is refused, while an in-place edit that keeps a mtime before the import and the same size is not detected. Cursors catch
  a file that changes between pages.
- A native thread imported before `imported_at` was recorded on import has no import record, so this read answers `not_imported`;
  no migration backfills it.

## Earlier messages of an imported thread (K36)

Built: `GET /api/threads/{id}/earlier?before=<cursor>` with the read in `orbyn-core`'s `agents/earlier.rs`, the route in
`orbynd`'s `routes/threads.rs` and class `local`. The production web client is wired through `request()`, and it skips a thread whose
record has no `imported_at`. Observed against a real service (row K36 in [parity](parity.md)).

`GET /api/threads/{id}/earlier?before=<cursor>` (the cursor is optional).

- Answers `200` with the last page, or the page before the cursor:

  ```json
  { "source": "Claude Code", "total": 312, "imported_at": "2026-11-21T10:00:00Z", "next_before": "c1",
    "messages": [{ "role": "user", "text": "…" }, { "role": "assistant", "text": "…" }, { "role": "tool", "text": "Read 3 files" }] }
  ```

  `messages` are oldest first, at most 50 a page. `next_before` is `null` at the start of the history. `text` is plain text, at most
  16 KiB per message (cut with an ellipsis), never markup; a tool call is one short line the service writes.
- `404 not_imported` for a thread that was not imported: the web draws nothing.
- `422 history_unreadable` when the provider's history has moved, changed or is too new for Orbyn: the web shows one line at the top
  with "Try again", and the thread works as it does today (the agent resumes from its own session).
- Read only: nothing is changed in the provider's own history and nothing is copied into Orbyn's thread log. The service reads only the
  session file the import's recorded session id resolves to through the import's own scan, never a path from the request, with
  bounded file size and line count. The earlier messages are not editable, rewindable or searchable in this version.
- The cursor is opaque. A malformed one is `422 bad_cursor`; one whose file size or mtime no longer matches is
  `422 history_unreadable`. The page itself carries `next_before`, or `null` at the start of the history.
- The "Imported" pill in the thread header and its date line need `imported_at` and `source` on the thread itself; the web shows them
  from this answer only. The native import records the engine session id and `imported_at` on the thread; `source` is derived from
  the engine for this answer.

## What the web does with these routes

The export, import and composer attach routes are wired in production: the two menus save a file under the thread title plus
`.orbyn.json`, the sheet creates the thread and opens it, and a transcript dropped on the composer becomes an attachment of that
thread. Photo conversion is wired in production too: the composer sends HEIC, HEIF, WebP and PNG/JPEG over 10 MiB to the convert
route, which writes WebP again, refuses HEIC and HEIF today and shrinks an oversized PNG or JPEG, while an ordinary image
within the limit still uploads as before. Photo conversion was not observed
against a real service. The earlier-messages read is wired in production (`earlierApi()` sends the route) and was observed against a real service (row K36 above). An imported thread still carries its `source` and `imported_at`, so its marker shows and its
history keeps the imported messages.
