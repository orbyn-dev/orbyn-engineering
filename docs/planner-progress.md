# Planner progress endpoint

**Status: proposed, not built.** The contract for [orbyn-planner#326](https://github.com/orbyn-dev/orbyn-planner/issues/326), task 7. It lets Orbyn Planner
read, on the same computer, which coding work ran, is open or merged.

**Needs a security review**: it adds a second credential to a local service. [crew.md](crew.md) (D7) puts connected apps after the beta, so confirm the timing with the owner before starting.

## The route

`GET /api/connected/planner/progress?since=<RFC 3339>`

```json
{ "version": 1, "generated_at": "2026-12-29T16:40:00Z", "truncated": false,
  "projects": [{ "id": "p1", "name": "orbyn-planner" }],
  "items": [{ "key": "pull:orbyn-dev/orbyn-planner#251", "project_id": "p1", "kind": "pull",
    "title": "Today project cards", "state": "merged", "number": 251,
    "url": "https://github.com/orbyn-dev/orbyn-planner/pull/251",
    "updated_at": "2026-12-29T15:20:00Z", "merged_at": "2026-12-29T15:20:00Z" }] }
```

- `kind`: `pull` or `thread` (`key` is `thread:<id>`). `state`: `running`, `open`, `needs_you`, `merged`, `closed`, `failed`.
- `needs_you` is a thread waiting for an approval or an answer, or an open, non-draft pull request whose checks are not failing or pending.
- At most 200 items, newest first; more sets `truncated`. Leave out scratch and library projects.
- `merged_at` is the forge's own merge time. `PullRequest` does not carry it today, so add it where the forge list is read. If unknown it is null; never put `updated_at` in its place.
- Never include paths, prompts, messages, diffs, branch names or costs.
- **Credential:** a new token, made in Settings, Labs, "Connect Orbyn Planner", shown once, stored only as a hash, and revocable. It opens this one route and nothing else. The service token and person key keep their current meaning. Loopback only; the `Host` and `Origin` guard still applies.
- **Finding the service:** its address changes per launch, so write `planner-link.json` in the data folder with the URL only. Planner must never read `service.json`.

## Tests to write

- The planner token gets 200 here and 401 on `/api/threads`, `/api/projects` and one `Person` route.
- A revoked token gets 401. The token never appears in logs or in `planner-link.json`.
- The response has no field outside the shape above.
- The route is classified in `crates/orbynd/tests/routes.json`.
