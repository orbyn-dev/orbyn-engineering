# Planner progress endpoint

The service contract for [orbyn-planner#326](https://github.com/orbyn-dev/orbyn-planner/issues/326), task 7. It lets Orbyn Planner
read, on the same computer, which coding work ran, is open or merged.

This read-only local link is built before the beta and needs an independent security
review before merge. Other connected apps work remains after the beta ([D7](crew.md)).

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
- `merged_at` is the forge's own merge time, or null when unknown. Azure's `closedDate` counts only for completed pulls. Legacy `tea` may lack a merge time.
- Never include paths, prompts, messages, diffs, branch names or costs.
- **Credential:** a revocable token shown once, stored only as a hash. Use the "Connect Orbyn Planner" row in Settings > General. The token opens this one route and nothing else. The service token and person key keep their current meaning. Loopback only. The `Host` and `Origin` guard still applies.
- **Finding the service:** its address changes per launch, so write `planner-link.json` in the data folder with the URL only. Planner must never read `service.json`.

## Access and discovery

The desktop uses `POST /api/connected/planner` to create or replace the grant.
Only this response contains `{"token":"..."}`. `DELETE` on the same path revokes
it immediately and returns 204. Both require Person access. The ordinary Local
`GET` returns only `connected` and `created_at` (null without a grant).

Progress accepts the Planner bearer in the Authorization header only. Neither
the service credential, the person key nor a remote session grants this read.
The socket peer must be loopback even in remote mode. Host checks apply and any
Origin is refused. A local forwarding proxy counts as a local peer, so keep this
route out of remote proxy configurations.

The protected data folder holds the SHA-256 digest and creation time in
`planner-token.json`. While connected, the service atomically publishes
`planner-link.json` as `{"url":"http://127.0.0.1:<port>"}` at startup and on issue.
Revocation and clean shutdown remove the file only if the URL still matches.

## Freshness and selection

`generated_at` dates the snapshot. It does not date a forge read. Each request
reads current local projects and unarchived threads. For threads in the final
page, Engineering redacts secrets in the stored title. It uses `New thread`
for imported or delegated threads, when the first user message is unavailable,
or when that message contains the title. The comparison ignores case, extra
whitespace, Markdown prefixes and a trailing ellipsis.
Thread number, URL and merge time are null. A thread without
a run is open. Active runs are running unless waiting, failed or interrupted
runs are failed, and completed or cancelled runs are closed.

Progress returns immediately from memory. The first authorized poll starts a
background read of all pull states across projects, so pulls may first appear
on a later poll. The next poll at least five minutes after an attempt starts
another read, even after failure. A change in covered projects or disabled hosts
makes a read due immediately. Only one Planner read runs at a time. It shares
Engineering's list cache and any matching read already in progress.

Planner keeps the last list in memory until replacement, revocation or restart.
Projects that fail to refresh keep their previous rows, which can be arbitrarily
old. Only currently visible, trusted Git projects and enabled hosts qualify.
Newer rows from Engineering's unfiltered open, closed, merged and all lists
take precedence. These live caches hold up to 128 keys each, can refresh after
20 seconds and expire after 60 seconds. The retained list has no such expiry.
GitHub, GitLab and legacy tea request up to 100 rows per list. Azure and Forgejo
page through at most 20 pages of 100 and 50 respectively. Only HTTPS pull links
and rows with a known update time qualify.

The optional RFC 3339 `since` includes equal update times. Invalid values give
400. The newest update for each key wins. Equal times sort by key ascending.
`truncated` describes the 200-item response cap only. Missing items do not
establish that a pull was closed or merged.

## Tests

- The planner token gets 200 here and 401 on `/api/threads`, `/api/projects` and one `Person` route.
- A revoked token gets 401. The token never appears in logs or in `planner-link.json`.
- The response has no field outside the shape above.
- The route is classified in `crates/orbynd/tests/routes.json`.
