<!-- Title: `type(scope): summary`, under 72 characters. See CONTRIBUTING.md#titles.
Public docs hub: https://github.com/orbyn-dev/orbyn-doc
Keep it short: bullets and fragments, under about 150 words outside AI usage.
No repair rounds, retries or pasted results: the check workflows are disabled on GitHub, so
record in Testing what you ran yourself. -->

## Summary

- <!-- what changes for a user, one line each -->

Closes #

## Parity rows

<!-- Row IDs from docs/parity.md, such as I13, or "none". -->

## Frames built

<!-- A change to the web app names the screens it draws and the design version from
https://github.com/orbyn-dev/orbyn-designs, for example:
Frames built: pr-list-failed, pr-detail-running @ v56
Ids are in docs/match-kit.md. A change that draws nothing says "Frames built: none". The UI preview
workflow reads this line and posts screenshots of those screens (ours only, from the dev mock, Light
first, up to 12); it is disabled on GitHub, so nothing is posted, and nothing is blocked if you leave it out. -->

Frames built:

## Before / After (UI/UX)

<!-- Required for any visible UI/UX change (Desktop or Web/PWA). Embed real side-by-side screenshots for every changed screen or state (one row per screen/state), or write "n/a (no UI changes)". -->

| Before | After |
| :---: | :---: |
| ![Before — screen 1](<!-- image url -->) | ![After — screen 1](<!-- image url -->) |
| ![Before — screen 2](<!-- image url -->) | ![After — screen 2](<!-- image url -->) |

## Testing

- <!-- what you ran yourself, with its result: local checks, packaged app, real engine, manual -->
- Not tested: <!-- or "none" -->

## Co-authors

none

## AI usage

<!-- CONTRIBUTING.md#ai-usage asks for this, and the PR AI usage workflow checks it, but that
workflow is disabled on GitHub. Tick "Written by hand", or fill every line from what ran. -->

- [ ] Written by hand, with no AI
- Harness and version: <!-- such as Claude Code 2.1.150 -->
- Models: <!-- exact ID and role, such as claude-opus-5-5 (all) -->
- Effort: <!-- low, medium or high -->
- Human role: <!-- what you decided or reviewed -->
- Sources: <!-- links, or "none" -->

## Checklist

- [ ] Works on Windows and macOS (and Linux for `orbynd` / `orbyn-confine` changes)
- [ ] `web/src/generated` with any contract change; `docs/architecture.md` with any rule change
- [ ] No copied source, secrets, credentials or personal data; no AI attribution in commits, title or branch
