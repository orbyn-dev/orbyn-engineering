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
Ids are in docs/match-kit.md. A change that draws nothing says "Frames built: none". Attach screenshots manually below. -->

Frames built:

## Before / After (UI/UX)

**Keep visible changes in Draft until both screenshots render here.**
Paste or drop sanitized running-app captures into the PR editor. Automatic previews are disabled.
Put measurements below the images. Local paths, design links and text cannot replace either image.

<!-- Desktop and Web/PWA: replace each cell with the full image markup GitHub generates when
you paste or drop a screenshot. Use one row per changed screen or state. Match window size,
theme and sample data. For a new screen, show the previous entry point. Check Preview, then reopen the saved PR.
Only for a PR with no visible changes, replace this section’s contents with "n/a (no UI changes)". -->

| Before | After |
| :---: | :---: |
| Base app screenshot required | Changed app screenshot required |

<!-- If upload fails, keep the draft and describe the blocker here. -->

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

- [ ] I reopened the saved PR and saw both images in every row, or this change has no visible effect.
- [ ] Works on Windows and macOS (and Linux for `orbynd` / `orbyn-confine` changes)
- [ ] `web/src/generated` with any contract change; `docs/architecture.md` with any rule change
- [ ] No copied source, secrets, credentials or personal data; no AI attribution in commits, title or branch
