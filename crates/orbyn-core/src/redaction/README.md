# Redaction

One list of what Orbyn knows as a secret, the person's own patterns, and the settings that
decide where each applies (Settings › Secrets, W4).

| Module | Owns |
| --- | --- |
| `builtin` | The recognised formats: id, label, example, the class Crew's refusals name, the patterns |
| `changes` | The list of state-changing `/api/settings/secrets` routes refused by Autopilot's N1 policy |
| `custom` | A person's pattern: reading it (text or regular expression), the checks and limits, plain-words errors |
| `literal` | Exact-match chunk-safe masking (`LiteralMasker`) for environment values in workflow terminal output |
| `redactor` | The compiled detectors and what they do to text: find, spans, `[hidden: label]`, dots |
| `prefilter` | The one-pass set that names the detectors that can match, so the rest skip their pass; a pattern too big for a set keeps its own |
| `settings` | The stored document, its safe defaults and the per-surface and per-project rules |
| `api` | Reading the view, one change at a time with its audit row, trying a pattern |

## Where it applies

| Surface | Set | Settings can change it |
| --- | --- | --- |
| Crew: H2 scan, ledger rows, evidence, every Crew object | `Redactor::locked`, every format | No, never. It reads no setting |
| What is shown back to a person: the Crew ledger and the audit log's `detail` and `target` | The person's own patterns | Patterns, by adding or editing one |
| Engine failure text and server error text (`agents`) | `Redactor::locked`, on top of their own rules | No |
| Terminal blocks | Formats left on, then the person's patterns | Yes, one switch |
| What agents read | The same, unless the project is switched off | Yes, one switch, and one per project |

Terminal blocks are redacted: a block's command, working directory and output go through the Terminal set before
they are stored and again before they are answered, a hidden value becoming a run of dots, one per character
(`host/blocks/store.rs`). A command or working directory over 4096 characters is redacted whole and then cut, so a
value the cut splits keeps no front. The set does not reach the terminal's own screen or its scrollback. A terminal that
carries a library workflow run's environment sets keeps no blocks at all: its output hides those exact values
(`literal`, docs/execution-profiles-and-library.md), by literal match across chunks, whatever these settings say.
What agents read is masked once, where a run starts
(`conversation/runs/turn.rs`, so every engine gets it) and where a steer is sent
(`runs/admission.rs`): the message, queued follow-ups, steers, review text and Crew briefs that go through
`launch` or `steer`. Each value becomes `[hidden: label]`. The person's own message, queue and timeline keep
what was typed. An attached text file (valid UTF-8, no NUL byte, at most 1 MiB) is masked too: the engine is told the
path of a masked copy in the run's own folder (`runs/masked_files.rs`), and the upload is never rewritten. A binary,
an image, a larger file and a file with nothing to hide keep their own path. An engine's own tool output and Crew
messages held for a worker turn are not masked here (Crew's own locked rule covers what Crew stores).
What is shown back to a person (the Crew ledger and an audit row's `detail` and `target`) is masked on the read with
the person's own patterns.

## Rules

- A missing, unreadable or partly unknown stored document means everything is hidden.
- A format turned off, the Terminal switch, the agents switch and a project switched off can only
  widen what a screen or an agent sees. Each change is one transaction with an audit row (`redaction.*`,
  ids and names only, never a pattern's text).
- Patterns: at most 50, 60 characters of name, 200 of pattern. A regular expression is parsed with a
  nesting limit and compiled under a program-size limit. The engine does not backtrack, so a pattern
  cannot run away; look-around and back-references are refused. A pattern that hides 90% or more of
  ordinary text (or of the recent terminal lines the screen sends) is `pattern_too_broad` and is saved
  only with `accept_broad`.
- The settings are stored in the `settings` table under `redaction`. They are not a preference, so the
  account's settings sync never reads or writes them.
