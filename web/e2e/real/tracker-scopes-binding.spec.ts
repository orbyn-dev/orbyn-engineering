import { execFileSync } from "node:child_process";
import { dirname, join } from "node:path";
import { expect, test } from "@playwright/test";
import { startProject, type Service } from "./service";
import { startForgejoStandIn } from "./forgejo-standin";
import { startGitLabStandIn } from "./gitlab-standin";
import { AZURE_STANDIN_TOKEN, LINEAR_STANDIN_TOKEN, startAzureStandIn, startLinearStandIn, type LinearStandIn } from "./tracker-standin";

/**
 * R15, the two read routes behind the Repository row's tracker choice and the bind they feed, through a real `orbynd` with
 * `ORBYN_ISSUES=1` at the HTTP edge (`service.api`, no browser): `GET /api/issues/trackers/{tracker}/scopes?search=`,
 * `GET /api/projects/{id}/issue-tracker` and `POST /api/projects/{id}/issue-tracker`. Each tracker is a stand-in behind the debug-only
 * `ORBYN_E2E_TRACKER_ORIGIN_<X>` override, with tokens kept in memory (`ORBYN_E2E_MEMORY_CREDENTIALS=1`, no keychain). The connect route
 * is the real one. The core-level cases are in `crates/orbynd/tests/issue_tracker_reads.rs`; this drives the same routes over the stand-ins.
 *
 * Where scopes come from (`crates/orbyn-core/src/issues/scopes_read.rs`): the connection's stored scope, plus the owner/repo of the origin
 * remote of each of the person's own git projects on the connection's host (Forgejo, GitLab, Azure DevOps), plus, for a Linear connection
 * that stores none, the workspace's teams in one cached request. No request is sent to a forge for its list. A listed scope is one the
 * bind accepts.
 *
 * Observed answers asserted here: not connected is `409 tracker_not_connected` ("<Name> is not connected."), a bad search is `400
 * invalid_input` ("The search text is not valid.") and is checked before the connection, an unlisted scope or an unconnected tracker on a
 * bind is `400 invalid_input` ("That scope is not part of this connection." / "<Name> is not connected."), an unknown project is `404
 * not_found` ("project not found"), an unbind is `204`.
 *
 * Covered: Forgejo, GitLab, Azure DevOps and Linear (not GitHub: it needs the stand-in `gh` and the core test already covers it). The
 * 100-scope cap with `truncated` is covered on Forgejo with 101 further projects; for Linear it cannot be reached, because the service's own
 * Linear client keeps at most 20 teams, so that is asserted instead. Not covered: a real tracker (the stand-ins are UNVERIFIED against one),
 * a real keychain, and the page that draws these answers.
 */

test.setTimeout(120_000);

const TRACKER_NAMES: Record<string, string> = {
  forgejo: "Forgejo",
  gitlab: "GitLab",
  azure_devops: "Azure DevOps",
  linear: "Linear",
};
const ALL_TRACKERS = Object.keys(TRACKER_NAMES);
const UNLISTED = "acme/not-listed";

interface Scopes {
  tracker: string;
  scopes: string[];
  can_list: boolean;
  truncated: boolean;
}
interface Binding {
  tracker: string;
  scope: string;
  host: string | null;
  connected: boolean;
}
interface BindingRead {
  binding: Binding | null;
}
interface TrackerRow {
  tracker: string;
  connected: boolean;
  host?: string | null;
  scope?: string | null;
}
interface ApiErrorBody {
  code: string;
  message: string;
}
/** What a stand-in must show: where it is, its token and everything it was asked. */
interface StandIn {
  origin: string;
  token: string;
  requests: readonly unknown[];
  stop(): Promise<void>;
}
interface Outcome<T = unknown> {
  /** The HTTP status. A success with no body is the route's `204`. */
  status: number;
  body: T;
}

/** One service call as an outcome; every raw answer is also kept in `seen` for the token check. */
function client(service: Service, seen: string[]) {
  return async function call<T = unknown>(method: string, path: string, body?: unknown): Promise<Outcome<T>> {
    try {
      const answer = await service.api<T | undefined>(method, path, body);
      seen.push(JSON.stringify(answer ?? null));
      return { status: answer === undefined ? 204 : 200, body: answer as T };
    } catch (error) {
      const message = (error as Error).message;
      seen.push(message);
      const parsed = /^[A-Z]+ \S+: (\d{3}) ([\s\S]*)$/.exec(message);
      if (!parsed) throw error;
      let json: unknown = parsed[2];
      try {
        json = JSON.parse(parsed[2] ?? "");
      } catch {
        // A body that is not JSON stays text.
      }
      return { status: Number(parsed[1]), body: json as T };
    }
  };
}

const scopesPath = (tracker: string, search?: string) =>
  `/api/issues/trackers/${tracker}/scopes${search === undefined ? "" : `?search=${encodeURIComponent(search)}`}`;
const bindingPath = (projectId: string) => `/api/projects/${encodeURIComponent(projectId)}/issue-tracker`;
const sorted = (rows: string[]) => [...rows].sort();

const git = (cwd: string, ...args: string[]) =>
  execFileSync("git", ["-c", "user.name=Test", "-c", "user.email=test@example.com", ...args], { cwd, stdio: "ignore" });

/** A further project: a git folder beside the service's own, with an origin remote and one commit, registered by its path. */
async function addProject(service: Service, name: string, remote: string): Promise<string> {
  const folder = join(dirname(service.folder), name);
  execFileSync("git", ["init", "-q", "-b", "main", folder], { stdio: "ignore" });
  git(folder, "remote", "add", "origin", remote);
  git(folder, "commit", "--allow-empty", "-qm", "First");
  const added = await service.api<{ id: string }>("POST", "/api/projects/add", { path: folder });
  return added.id;
}

function expectNotConnected(outcome: Outcome, tracker: string) {
  expect(outcome.status).toBe(409);
  expect(outcome.body).toMatchObject({ code: "tracker_not_connected", message: `${TRACKER_NAMES[tracker]} is not connected.` });
}

const SEARCH_INVALID = { code: "invalid_input", message: "The search text is not valid." };

// 1. Not connected: every tracker, before any connect. -------------------------------------------------------------------------------

test("before any connect every tracker's scopes read is 409 and a bind is refused with a 400", async () => {
  const { service, projectId } = await startProject({ issues: true, env: { ORBYN_E2E_MEMORY_CREDENTIALS: "1" } });
  try {
    const call = client(service, []);
    for (const tracker of ALL_TRACKERS) {
      expectNotConnected(await call("GET", scopesPath(tracker)), tracker);
      expectNotConnected(await call("GET", scopesPath(tracker, "anything")), tracker);
      // The search text is checked before the connection: a bad one is a 400 even when nothing is connected.
      const bad = await call("GET", scopesPath(tracker, "x".repeat(65)));
      expect(bad.status).toBe(400);
      expect(bad.body).toMatchObject(SEARCH_INVALID);

      // The write route's own refusal, not the reads' 409.
      const bind = await call("POST", bindingPath(projectId), { tracker, scope: "acme/widgets" });
      expect(bind.status).toBe(400);
      expect(bind.body).toMatchObject({ code: "invalid_input", message: `${TRACKER_NAMES[tracker]} is not connected.` });
    }
    // Nothing was stored by the refusals.
    expect((await call<BindingRead>("GET", bindingPath(projectId))).body).toEqual({ binding: null });
  } finally {
    await service.stop();
  }
});

test("an unknown project is 404 on the binding read and on a bind", async () => {
  const { service } = await startProject({ issues: true, env: { ORBYN_E2E_MEMORY_CREDENTIALS: "1" } });
  try {
    const call = client(service, []);
    const read = await call("GET", bindingPath("no-such-project"));
    expect(read.status).toBe(404);
    expect(read.body).toMatchObject({ code: "not_found", message: "project not found" });
    const bind = await call("POST", bindingPath("no-such-project"), { tracker: "forgejo", scope: "acme/widgets" });
    expect(bind.status).toBe(404);
    expect(bind.body).toMatchObject({ code: "not_found" });
    const unbind = await call("POST", bindingPath("no-such-project"), { tracker: null });
    expect(unbind.status).toBe(404);
  } finally {
    await service.stop();
  }
});

// The forges and Azure DevOps: scopes from the connection and the projects' remotes. --------------------------------------------------

interface ForgeCase {
  label: string;
  tracker: string;
  envVar: string;
  host: string;
  start(): Promise<StandIn>;
  /** The scope the connect body stores; it is also the scope of the service's own project's remote (a duplicate to fold). */
  main: string;
  /** The scope of the one further project's remote. */
  extra: string;
  /** The service's own project's origin remote. */
  mainRemote: string;
  extraRemote: string;
  /** A remote on a host the connection is not on: its scope is never listed. */
  foreignRemote: string;
  /** Matches `main` only, in a different case than it is stored in. */
  needle: string;
}

const FORGES: ForgeCase[] = [
  {
    label: "Forgejo",
    tracker: "forgejo",
    envVar: "ORBYN_E2E_TRACKER_ORIGIN_FORGEJO",
    host: "https://forge.example.test",
    start: () => startForgejoStandIn({ scope: "acme/widgets" }),
    main: "acme/widgets",
    extra: "acme/Gadgets",
    mainRemote: "https://forge.example.test/acme/widgets.git",
    extraRemote: "https://forge.example.test/acme/Gadgets.git",
    foreignRemote: "https://other.example.test/zed/zip.git",
    needle: "WIDGET",
  },
  {
    label: "GitLab",
    tracker: "gitlab",
    envVar: "ORBYN_E2E_TRACKER_ORIGIN_GITLAB",
    host: "https://gitlab.example.test",
    start: () => startGitLabStandIn({ scope: "acme/widgets" }),
    main: "acme/widgets",
    extra: "acme/Gadgets",
    mainRemote: "https://gitlab.example.test/acme/widgets.git",
    extraRemote: "https://gitlab.example.test/acme/Gadgets.git",
    foreignRemote: "https://other.example.test/zed/zip.git",
    needle: "WIDGET",
  },
  {
    label: "Azure DevOps",
    tracker: "azure_devops",
    envVar: "ORBYN_E2E_TRACKER_ORIGIN_AZURE",
    host: "https://dev.azure.com",
    start: () => startAzureStandIn(),
    main: "acme/Orbyn",
    extra: "acme/Other",
    mainRemote: "https://dev.azure.com/acme/Orbyn/_git/Orbyn",
    extraRemote: "https://dev.azure.com/acme/Other/_git/Other",
    foreignRemote: "https://other.example.test/zed/zip.git",
    needle: "orbyn",
  },
];

for (const c of FORGES) {
  test.describe(`${c.label} scopes and binding`, () => {
    let standIn: StandIn;
    let service: Service;
    let projectId: string;

    test.beforeAll(async () => {
      standIn = await c.start();
      ({ service, projectId } = await startProject({
        issues: true,
        env: { [c.envVar]: standIn.origin, ORBYN_E2E_MEMORY_CREDENTIALS: "1" },
      }));
      git(service.repo, "remote", "add", "origin", c.mainRemote);
      await addProject(service, "extra-project", c.extraRemote);
      await addProject(service, "foreign-project", c.foreignRemote);
    });
    test.afterAll(async () => {
      await service?.stop();
      await standIn?.stop();
    });

    const connect = (scope: string | null) =>
      service.api<TrackerRow>("POST", `/api/issues/trackers/${c.tracker}/connect`, { host: c.host, token: standIn.token, ...(scope === null ? {} : { scope }) });

    // Every test starts connected with the stored scope and no binding, so none depends on another's leftovers.
    test.beforeEach(async () => {
      await connect(c.main);
      await service.api("POST", bindingPath(projectId), { tracker: null });
    });

    test("the list holds the connection's scope and the project remotes' scopes, once each, with no request to the tracker", async () => {
      const call = client(service, []);
      const from = standIn.requests.length;
      const answer = await call<Scopes>("GET", scopesPath(c.tracker));
      expect(answer.status).toBe(200);
      expect(answer.body).toMatchObject({ tracker: c.tracker, can_list: true, truncated: false });
      // The stored scope and the service's own remote name the same scope: it appears once. The foreign host's remote is absent.
      expect(sorted(answer.body.scopes)).toEqual(sorted([c.main, c.extra]));
      expect(new Set(answer.body.scopes).size).toBe(answer.body.scopes.length);
      expect(standIn.requests.slice(from)).toEqual([]);
    });

    test("with no stored scope the same list comes from the project remotes alone", async () => {
      await connect(null);
      const call = client(service, []);
      const answer = await call<Scopes>("GET", scopesPath(c.tracker));
      expect(answer.body).toMatchObject({ can_list: true, truncated: false });
      expect(sorted(answer.body.scopes)).toEqual(sorted([c.main, c.extra]));
    });

    test("search narrows by a case-insensitive part of the scope; no match is an empty list; a bad search is 400", async () => {
      const call = client(service, []);
      const hit = await call<Scopes>("GET", scopesPath(c.tracker, c.needle));
      expect(hit.status).toBe(200);
      expect(hit.body).toEqual({ tracker: c.tracker, scopes: [c.main], can_list: true, truncated: false });
      // The search text is trimmed; one made only of blanks is no search.
      expect((await call<Scopes>("GET", scopesPath(c.tracker, `  ${c.needle.toLowerCase()}  `))).body.scopes).toEqual([c.main]);
      expect(sorted((await call<Scopes>("GET", scopesPath(c.tracker, "   "))).body.scopes)).toEqual(sorted([c.main, c.extra]));
      // A part that two scopes share narrows to both, in whatever case.
      expect(sorted((await call<Scopes>("GET", scopesPath(c.tracker, "ACME/"))).body.scopes)).toEqual(sorted([c.main, c.extra]));

      const none = await call<Scopes>("GET", scopesPath(c.tracker, "zzz-matches-nothing"));
      expect(none.status).toBe(200);
      expect(none.body).toEqual({ tracker: c.tracker, scopes: [], can_list: true, truncated: false });

      // 64 characters is the longest search; 65 is refused. A control character is refused.
      const longest = await call<Scopes>("GET", scopesPath(c.tracker, "x".repeat(64)));
      expect(longest.status).toBe(200);
      expect(longest.body.scopes).toEqual([]);
      const tooLong = await call("GET", scopesPath(c.tracker, "x".repeat(65)));
      expect(tooLong.status).toBe(400);
      expect(tooLong.body).toMatchObject(SEARCH_INVALID);
      const control = await call("GET", `/api/issues/trackers/${c.tracker}/scopes?search=a%07b`);
      expect(control.status).toBe(400);
      expect(control.body).toMatchObject(SEARCH_INVALID);
    });

    test("binding: none, bind a listed scope, read it, an unlisted scope is refused and the binding stays, unbind", async () => {
      const call = client(service, []);
      const row = await connect(c.main);
      const from = standIn.requests.length;

      expect((await call<BindingRead>("GET", bindingPath(projectId))).body).toEqual({ binding: null });

      const listed = (await call<Scopes>("GET", scopesPath(c.tracker, c.needle))).body.scopes[0];
      expect(listed).toBe(c.main);
      const bound = await call("POST", bindingPath(projectId), { tracker: c.tracker, scope: listed });
      expect(bound.status).toBe(200);
      expect(bound.body).toMatchObject({ tracker: c.tracker, scope: c.main });
      const expected: Binding = { tracker: c.tracker, scope: c.main, host: row.host ?? null, connected: true };
      expect((await call<BindingRead>("GET", bindingPath(projectId))).body).toEqual({ binding: expected });
      expect(expected.host).not.toBeNull();

      // A scope the list does not show is refused, nothing changes.
      const refused = await call("POST", bindingPath(projectId), { tracker: c.tracker, scope: UNLISTED });
      expect(refused.status).toBe(400);
      expect(refused.body).toMatchObject({ code: "invalid_input", message: "That scope is not part of this connection." });
      expect((await call<BindingRead>("GET", bindingPath(projectId))).body).toEqual({ binding: expected });

      // Binding the other listed scope replaces the first.
      const second = await call("POST", bindingPath(projectId), { tracker: c.tracker, scope: c.extra });
      expect(second.status).toBe(200);
      expect((await call<BindingRead>("GET", bindingPath(projectId))).body).toEqual({ binding: { ...expected, scope: c.extra } });

      const unbound = await call("POST", bindingPath(projectId), { tracker: null });
      expect(unbound.status).toBe(204);
      expect(unbound.body).toBeUndefined();
      expect((await call<BindingRead>("GET", bindingPath(projectId))).body).toEqual({ binding: null });
      // A second unbind is the same end state.
      expect((await call("POST", bindingPath(projectId), { tracker: null })).status).toBe(204);

      // Listing, binding and reading asked the tracker nothing.
      expect(standIn.requests.slice(from)).toEqual([]);
    });

    test("disconnecting while bound keeps the binding and reads it as not connected; the scopes read is then 409", async () => {
      const call = client(service, []);
      await call("POST", bindingPath(projectId), { tracker: c.tracker, scope: c.main });
      const before = (await call<BindingRead>("GET", bindingPath(projectId))).body.binding;
      expect(before).toMatchObject({ scope: c.main, connected: true });

      const gone = await call<TrackerRow>("POST", `/api/issues/trackers/${c.tracker}/disconnect`);
      expect(gone.body).toMatchObject({ tracker: c.tracker, connected: false });

      const after = await call<BindingRead>("GET", bindingPath(projectId));
      expect(after.status).toBe(200);
      expect(after.body.binding).toMatchObject({ tracker: c.tracker, scope: c.main, connected: false });
      expectNotConnected(await call("GET", scopesPath(c.tracker)), c.tracker);
      // A new bind to the disconnected tracker is refused (the write route's 400) and the old binding stays.
      const rebind = await call("POST", bindingPath(projectId), { tracker: c.tracker, scope: c.extra });
      expect(rebind.status).toBe(400);
      expect(rebind.body).toMatchObject({ code: "invalid_input", message: `${c.label} is not connected.` });
      expect((await call<BindingRead>("GET", bindingPath(projectId))).body.binding?.scope).toBe(c.main);
    });

    test("no answer carries the token, and the tracker is never asked for a scope list", async () => {
      const seen: string[] = [];
      const call = client(service, seen);
      const from = standIn.requests.length;
      await call("GET", scopesPath(c.tracker));
      await call("GET", scopesPath(c.tracker, c.needle));
      await call("GET", scopesPath(c.tracker, "x".repeat(65)));
      await call("POST", bindingPath(projectId), { tracker: c.tracker, scope: c.main });
      await call("POST", bindingPath(projectId), { tracker: c.tracker, scope: UNLISTED });
      await call("GET", bindingPath(projectId));
      await call("GET", bindingPath("no-such-project"));
      await call("POST", `/api/issues/trackers/${c.tracker}/disconnect`);
      await call("GET", scopesPath(c.tracker));
      await call("GET", bindingPath(projectId));
      expect(seen.length).toBe(10);
      expect(seen.join("\n")).not.toContain(standIn.token);
      expect(seen.join("\n")).not.toContain(AZURE_STANDIN_TOKEN);
      expect(standIn.requests.slice(from)).toEqual([]);
    });
  });
}

// The cap: more than 100 scopes, on Forgejo with further projects. ------------------------------------------------------------------

test.describe("Forgejo scopes past the cap", () => {
  const HOST = "https://forge.example.test";
  const MORE = 101;
  const name = (index: number) => `acme/repo-${String(index).padStart(3, "0")}`;
  let standIn: StandIn;
  let service: Service;
  let projectId: string;

  test.beforeAll(async () => {
    test.setTimeout(240_000);
    standIn = await startForgejoStandIn({ scope: "acme/widgets" });
    ({ service, projectId } = await startProject({
      issues: true,
      env: { ORBYN_E2E_TRACKER_ORIGIN_FORGEJO: standIn.origin, ORBYN_E2E_MEMORY_CREDENTIALS: "1" },
    }));
    git(service.repo, "remote", "add", "origin", `${HOST}/acme/widgets.git`);
    // Added in small batches so the service is not asked for everything at once.
    for (let start = 1; start <= MORE; start += 10) {
      const batch = Array.from({ length: Math.min(10, MORE - start + 1) }, (_, offset) => start + offset);
      await Promise.all(batch.map((index) => addProject(service, `more-${index}`, `${HOST}/${name(index)}.git`)));
    }
    await service.api("POST", "/api/issues/trackers/forgejo/connect", { host: HOST, token: standIn.token });
  });
  test.afterAll(async () => {
    await service?.stop();
    await standIn?.stop();
  });

  test("102 scopes answer exactly 100 with truncated, a search reaches the rest, and a hidden scope still binds", async () => {
    const call = client(service, []);
    const everything = new Set([...Array.from({ length: MORE }, (_, index) => name(index + 1)), "acme/widgets"]);
    const all = await call<Scopes>("GET", scopesPath("forgejo"));
    expect(all.status).toBe(200);
    expect(all.body).toMatchObject({ tracker: "forgejo", can_list: true, truncated: true });
    expect(all.body.scopes).toHaveLength(100);
    expect(new Set(all.body.scopes).size).toBe(100);
    expect(all.body.scopes.every((scope) => everything.has(scope))).toBe(true);

    // A search that matches more than 100 is still capped; one that matches few is not truncated.
    const wide = await call<Scopes>("GET", scopesPath("forgejo", "ACME/"));
    expect(wide.body.scopes).toHaveLength(100);
    expect(wide.body.truncated).toBe(true);
    const narrow = await call<Scopes>("GET", scopesPath("forgejo", "repo-10"));
    expect(sorted(narrow.body.scopes)).toEqual([name(100), name(101)]);
    expect(narrow.body.truncated).toBe(false);

    // The two the first answer left out are reachable by search, and the bind takes them (it checks the whole list, not the page).
    const listed = new Set(all.body.scopes);
    const hidden = [...everything].filter((scope) => !listed.has(scope));
    expect(hidden).toHaveLength(2);
    for (const scope of hidden) {
      const found = await call<Scopes>("GET", scopesPath("forgejo", scope));
      expect(found.body.scopes).toEqual([scope]);
      const bound = await call("POST", bindingPath(projectId), { tracker: "forgejo", scope });
      expect(bound.status).toBe(200);
      expect((await call<BindingRead>("GET", bindingPath(projectId))).body.binding).toMatchObject({ scope, connected: true });
    }
    expect((await call("POST", bindingPath(projectId), { tracker: null })).status).toBe(204);
    expect(standIn.requests).toEqual([]);
  });
});

// Linear: the workspace's teams, one cached request. --------------------------------------------------------------------------------

test.describe("Linear scopes and binding", () => {
  // Twenty-five teams, so the service's own cap of 20 (`MAX_TEAMS`) is visible; the list's cap of 100 cannot be reached here.
  const TEAMS = ["ENG", ...Array.from({ length: 24 }, (_, index) => `T${String(index + 1).padStart(2, "0")}`)];
  let linear: LinearStandIn;
  let service: Service;
  let projectId: string;

  test.beforeAll(async () => {
    linear = await startLinearStandIn({ state: { teamKeys: TEAMS } });
    ({ service, projectId } = await startProject({
      issues: true,
      env: { ORBYN_E2E_TRACKER_ORIGIN_LINEAR: linear.origin, ORBYN_E2E_MEMORY_CREDENTIALS: "1" },
    }));
  });
  test.afterAll(async () => {
    await service?.stop();
    await linear?.stop();
  });

  const connect = (scope: string | null) =>
    service.api<TrackerRow>("POST", "/api/issues/trackers/linear/connect", { token: LINEAR_STANDIN_TOKEN, ...(scope === null ? {} : { scope }) });
  const teamReads = () => linear.requests.filter((request) => request.operation === "OrbynTeams").length;

  // A fresh connection with no stored scope and no binding: connecting also drops the service's cached teams.
  test.beforeEach(async () => {
    await connect(null);
    await service.api("POST", bindingPath(projectId), { tracker: null });
  });

  test("the teams are one request, kept to the first 20, read from the cache afterwards, and the list is not truncated", async () => {
    const call = client(service, []);
    const from = linear.requests.length;
    const answer = await call<Scopes>("GET", scopesPath("linear"));
    expect(answer.status).toBe(200);
    expect(answer.body).toEqual({ tracker: "linear", scopes: TEAMS.slice(0, 20), can_list: true, truncated: false });
    expect(linear.requests.slice(from).map((request) => request.operation)).toEqual(["OrbynTeams"]);
    expect(linear.requests.slice(from).every((request) => request.authorized)).toBe(true);

    // A second read, a search and a bind to a listed team send nothing more.
    await call("GET", scopesPath("linear"));
    await call("GET", scopesPath("linear", "eng"));
    await call("POST", bindingPath(projectId), { tracker: "linear", scope: "ENG" });
    await call("GET", bindingPath(projectId));
    expect(linear.requests.slice(from).map((request) => request.operation)).toEqual(["OrbynTeams"]);
  });

  test("a connection that stores a team lists just it, and asks Linear nothing", async () => {
    await connect("ENG");
    const call = client(service, []);
    const from = linear.requests.length;
    const answer = await call<Scopes>("GET", scopesPath("linear"));
    expect(answer.body).toEqual({ tracker: "linear", scopes: ["ENG"], can_list: true, truncated: false });
    expect((await call<Scopes>("GET", scopesPath("linear", "en"))).body.scopes).toEqual(["ENG"]);
    expect((await call<Scopes>("GET", scopesPath("linear", "T0"))).body.scopes).toEqual([]);
    expect(linear.requests.slice(from)).toEqual([]);
  });

  test("search narrows case-insensitively, no match is an empty list, a bad search is 400", async () => {
    const call = client(service, []);
    expect((await call<Scopes>("GET", scopesPath("linear", "eng"))).body).toEqual({ tracker: "linear", scopes: ["ENG"], can_list: true, truncated: false });
    expect((await call<Scopes>("GET", scopesPath("linear", " t0 "))).body.scopes).toEqual(TEAMS.slice(1, 10));
    const none = await call<Scopes>("GET", scopesPath("linear", "zzz"));
    expect(none.status).toBe(200);
    expect(none.body.scopes).toEqual([]);
    expect(none.body.can_list).toBe(true);
    expect((await call<Scopes>("GET", scopesPath("linear", "x".repeat(64)))).status).toBe(200);
    for (const bad of [scopesPath("linear", "x".repeat(65)), "/api/issues/trackers/linear/scopes?search=a%07b"]) {
      const outcome = await call("GET", bad);
      expect(outcome.status).toBe(400);
      expect(outcome.body).toMatchObject(SEARCH_INVALID);
    }
  });

  test("binding: none, a listed team binds, an unlisted one is refused and the binding stays, unbind", async () => {
    const call = client(service, []);
    const row = await connect(null);
    expect((await call<BindingRead>("GET", bindingPath(projectId))).body).toEqual({ binding: null });

    const bound = await call("POST", bindingPath(projectId), { tracker: "linear", scope: "ENG" });
    expect(bound.status).toBe(200);
    expect(bound.body).toMatchObject({ tracker: "linear", scope: "ENG" });
    // The host is the one the tracker list reports for this connection.
    const expected: Binding = { tracker: "linear", scope: "ENG", host: row.host ?? null, connected: true };
    expect((await call<BindingRead>("GET", bindingPath(projectId))).body).toEqual({ binding: expected });

    // A team past the first 20 is not a listed one, and a team the workspace lacks is not either.
    for (const scope of ["T24", "ZZZ"]) {
      const refused = await call("POST", bindingPath(projectId), { tracker: "linear", scope });
      expect(refused.status).toBe(400);
      expect(refused.body).toMatchObject({ code: "invalid_input", message: "That scope is not part of this connection." });
    }
    expect((await call<BindingRead>("GET", bindingPath(projectId))).body).toEqual({ binding: expected });

    const unbound = await call("POST", bindingPath(projectId), { tracker: null });
    expect(unbound.status).toBe(204);
    expect((await call<BindingRead>("GET", bindingPath(projectId))).body).toEqual({ binding: null });
  });

  test("disconnecting while bound keeps the binding and reads it as not connected", async () => {
    const call = client(service, []);
    await call("POST", bindingPath(projectId), { tracker: "linear", scope: "ENG" });
    await call("POST", "/api/issues/trackers/linear/disconnect");
    const after = await call<BindingRead>("GET", bindingPath(projectId));
    expect(after.status).toBe(200);
    expect(after.body.binding).toMatchObject({ tracker: "linear", scope: "ENG", connected: false });
    expectNotConnected(await call("GET", scopesPath("linear")), "linear");
  });

  test("no answer carries the token, and the only request Linear saw is the teams read", async () => {
    const seen: string[] = [];
    const call = client(service, seen);
    const from = linear.requests.length;
    await call("GET", scopesPath("linear"));
    await call("GET", scopesPath("linear", "eng"));
    await call("GET", scopesPath("linear", "x".repeat(65)));
    await call("POST", bindingPath(projectId), { tracker: "linear", scope: "ENG" });
    await call("POST", bindingPath(projectId), { tracker: "linear", scope: "ZZZ" });
    await call("GET", bindingPath(projectId));
    await call("GET", bindingPath("no-such-project"));
    await call("POST", "/api/issues/trackers/linear/disconnect");
    await call("GET", scopesPath("linear"));
    await call("GET", bindingPath(projectId));
    expect(seen.length).toBe(10);
    expect(seen.join("\n")).not.toContain(LINEAR_STANDIN_TOKEN);
    expect(linear.requests.slice(from).map((request) => request.operation)).toEqual(["OrbynTeams"]);
    expect(teamReads()).toBeGreaterThanOrEqual(1);
  });
});
