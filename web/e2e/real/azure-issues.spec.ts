import { isAzureWiqlRead } from "./service/azureRequests";
import { expect, test } from "@playwright/test";
import { startProject, type Service } from "./service";
import { AZURE_STANDIN_TOKEN, startAzureStandIn, type AzureStandIn } from "./tracker-standin";

// One stand-in and one connection are shared, and each test builds on what the one before wrote.
test.describe.configure({ mode: "serial" });

/**
 * R15 (Azure DevOps): the issue update, state, candidates and the refusal on a cut read, through a real `orbynd` with
 * `ORBYN_ISSUES=1` and the Azure DevOps stand-in (`tracker-standin.ts`) behind the debug-only
 * `ORBYN_E2E_TRACKER_ORIGIN_AZURE`. The PAT goes into the in-memory credential store (`ORBYN_E2E_MEMORY_CREDENTIALS=1`), never
 * the keychain, and the stand-in never records it. The connection is made through the real connect route; every assertion
 * goes through the service routes and then the stand-in's own recorded requests and state.
 *
 * "Cut read" is docs/issues.md "As built, Azure DevOps": the read cuts a description at 64 KiB and keeps only the first 100
 * labels, so a body or label write on a work item that holds more is `400 invalid` and nothing is written (the stored work item
 * is read first, and a body of about 64 KiB is refused before any request).
 */

const SCOPE = "acme/Orbyn";
const TOKEN_LEAK = AZURE_STANDIN_TOKEN;

let service: Service;
let azure: AzureStandIn;

const writes = () => azure.requests.filter((request) => request.method !== "GET" && !isAzureWiqlRead(SCOPE, request));
const patches = () => azure.requests.filter((request) => request.method === "PATCH");

async function failure(method: string, path: string, body?: unknown): Promise<string> {
  try {
    await service.api(method, path, body);
    return "";
  } catch (error) {
    return (error as Error).message;
  }
}

const now = "2026-11-10T00:00:00Z";

test.beforeAll(async () => {
  azure = await startAzureStandIn();
  // Two work items the read cuts: one whose description is past 64 KiB, one with more than 100 tags.
  azure.state.issues.push(
    {
      id: 4,
      title: "A very long description",
      body: `<p>${"a".repeat(70_000)}</p>`,
      state: "Active",
      workItemType: "Bug",
      labels: ["bug"],
      assignee: null,
      author: "ann@example.test",
      createdAt: now,
      updatedAt: now,
      comments: [],
    },
    {
      id: 5,
      title: "Tagged beyond one read",
      body: "<p>Many tags.</p>",
      state: "Active",
      workItemType: "Bug",
      labels: Array.from({ length: 101 }, (_, index) => `tag${index}`),
      assignee: null,
      author: "ann@example.test",
      createdAt: now,
      updatedAt: now,
      comments: [],
    },
  );
  ({ service } = await startProject({
    issues: true,
    env: {
      ORBYN_E2E_TRACKER_ORIGIN_AZURE: azure.origin,
      ORBYN_E2E_MEMORY_CREDENTIALS: "1",
    },
  }));
});
test.afterAll(async () => {
  await service?.stop();
  await azure?.stop();
});

test("the real connect route stores the connection and never echoes the token", async () => {
  const connected = await service.api<{ tracker: string; connected: boolean; scope?: string | null; host?: string | null }>(
    "POST",
    "/api/issues/trackers/azure_devops/connect",
    { host: "https://dev.azure.com", scope: SCOPE, token: AZURE_STANDIN_TOKEN },
  );
  expect(connected).toMatchObject({ tracker: "azure_devops", connected: true, scope: SCOPE, host: "https://dev.azure.com" });
  expect(JSON.stringify(connected)).not.toContain(TOKEN_LEAK);
  const rows = await service.api<{ tracker: string; connected: boolean }[]>("GET", "/api/issues/trackers");
  expect(rows.find((row) => row.tracker === "azure_devops")?.connected).toBe(true);
});

test("candidates are the project's tags and its teams' people, with the id a write takes", async () => {
  const candidates = await service.api<{
    labels: { name: string; color?: string | null }[];
    assignees: { login: string; name?: string | null; id: string }[];
    truncated: boolean;
  }>("GET", `/api/issues/candidates?tracker=azure_devops&scope=${encodeURIComponent(SCOPE)}`);
  expect(candidates.labels.map((label) => label.name)).toEqual(["bug", "ui", "docs"]);
  // A tag carries no colour; an assignee's id is the identity's uniqueName, which is the login.
  expect(candidates.labels.every((label) => !label.color)).toBe(true);
  expect(candidates.assignees).toEqual([
    { login: "ann@example.test", name: "Ann", id: "ann@example.test" },
    { login: "bo@example.test", name: "Bo", id: "bo@example.test" },
  ]);
  expect(candidates.truncated).toBe(false);
  // The stand-in was asked, with the saved token (never recorded), for the tags and the team list and its members.
  const paths = azure.requests.filter((request) => request.method === "GET").map((request) => request.path);
  expect(paths).toEqual(expect.arrayContaining(["/acme/Orbyn/_apis/wit/tags", "/acme/_apis/projects/Orbyn/teams"]));
  expect(azure.requests.every((request) => request.authorized)).toBe(true);
  expect(JSON.stringify(azure.requests)).not.toContain(TOKEN_LEAK);
});

test("an update writes the present fields as one PATCH and answers the work item read back", async () => {
  const before = patches().length;
  const updated = await service.api<{
    tracker: string;
    scope: string;
    key: string;
    title: string;
    body: string;
    labels: { name: string }[];
    assignees: { login: string }[];
  }>("POST", "/api/issues/item/update", {
    tracker: "azure_devops",
    scope: SCOPE,
    key: "2",
    title: "Add dark mode (system theme)",
    body: "Follow the system theme on the settings page.",
    labels: ["ui", "docs"],
    assignees: ["bo@example.test"],
  });
  expect(updated).toMatchObject({
    tracker: "azure_devops",
    scope: SCOPE,
    key: "2",
    title: "Add dark mode (system theme)",
    body: "Follow the system theme on the settings page.",
  });
  expect(updated.labels.map((label) => label.name)).toEqual(["ui", "docs"]);
  expect(updated.assignees.map((assignee) => assignee.login)).toEqual(["bo@example.test"]);

  // The tracker holds it, and took exactly one PATCH on that work item.
  const held = azure.state.issues.find((issue) => issue.id === 2);
  expect(held).toMatchObject({ title: "Add dark mode (system theme)", labels: ["ui", "docs"], assignee: "bo@example.test" });
  expect(held?.body).toContain("Follow the system theme on the settings page.");
  expect(patches()).toHaveLength(before + 1);
  expect(patches().at(-1)).toMatchObject({ method: "PATCH", path: "/acme/Orbyn/_apis/wit/workitems/2", authorized: true });

  // Only the fields present are written: a title-only update leaves the rest as it was.
  const titleOnly = await service.api<{ title: string; body: string; labels: { name: string }[] }>("POST", "/api/issues/item/update", {
    tracker: "azure_devops",
    scope: SCOPE,
    key: "2",
    title: "Add dark mode",
  });
  expect(titleOnly.title).toBe("Add dark mode");
  expect(titleOnly.body).toBe("Follow the system theme on the settings page.");
  expect(titleOnly.labels.map((label) => label.name)).toEqual(["ui", "docs"]);

  // An empty set clears the labels and the assignee.
  const cleared = await service.api<{ labels: unknown[]; assignees: unknown[] }>("POST", "/api/issues/item/update", {
    tracker: "azure_devops",
    scope: SCOPE,
    key: "2",
    labels: [],
    assignees: [],
  });
  expect(cleared.labels).toEqual([]);
  expect(cleared.assignees).toEqual([]);
  expect(azure.state.issues.find((issue) => issue.id === 2)).toMatchObject({ labels: [] });
});

test("a refused update changes nothing and sends nothing", async () => {
  const before = writes().length;
  // Nothing to change is the route's own 400.
  expect(await failure("POST", "/api/issues/item/update", { tracker: "azure_devops", scope: SCOPE, key: "2" })).toContain("400");
  // Azure DevOps assigns one person, and a tag cannot hold a semicolon.
  const two = await failure("POST", "/api/issues/item/update", {
    tracker: "azure_devops",
    scope: SCOPE,
    key: "2",
    assignees: ["ann@example.test", "bo@example.test"],
  });
  expect(two).toContain("400");
  expect(two).toContain("Azure DevOps assigns one person to a work item.");
  const semicolon = await failure("POST", "/api/issues/item/update", { tracker: "azure_devops", scope: SCOPE, key: "2", labels: ["a;b"] });
  expect(semicolon).toContain("400");
  expect(semicolon).toContain("Azure DevOps cannot use a label with a semicolon in it.");
  expect(writes()).toHaveLength(before);
});

test("a state write moves the work item through the type's own states", async () => {
  const offered = await service.api<{ states?: { name: string; category: string }[] | null }>(
    "GET",
    `/api/issues/item?tracker=azure_devops&scope=${encodeURIComponent(SCOPE)}&key=1`,
  );
  expect(offered.states?.map((state) => [state.name, state.category])).toEqual([
    ["New", "open"],
    ["Active", "open"],
    ["Resolved", "closed"],
    ["Closed", "closed"],
  ]);

  const before = patches().length;
  const closed = await service.api<{ state: { category: string; name: string; close_reason?: string | null }; closed_at?: string | null }>(
    "POST",
    "/api/issues/item/state",
    { tracker: "azure_devops", scope: SCOPE, key: "1", state: "Closed", close_reason: "not_planned" },
  );
  // Azure DevOps stores no close reason, so none comes back whatever was sent.
  expect(closed.state).toMatchObject({ category: "closed", name: "Closed" });
  expect(closed.state.close_reason ?? null).toBeNull();
  expect(azure.state.issues.find((issue) => issue.id === 1)?.state).toBe("Closed");
  expect(patches()).toHaveLength(before + 1);
  expect(patches().at(-1)).toMatchObject({ path: "/acme/Orbyn/_apis/wit/workitems/1", authorized: true });

  const reopened = await service.api<{ state: { category: string; name: string } }>("POST", "/api/issues/item/state", {
    tracker: "azure_devops",
    scope: SCOPE,
    key: "1",
    state: "Active",
  });
  expect(reopened.state).toMatchObject({ category: "open", name: "Active" });
  expect(azure.state.issues.find((issue) => issue.id === 1)?.state).toBe("Active");
  expect(patches()).toHaveLength(before + 2);

  // A name the work item type does not offer is 400 invalid, with nothing written.
  const refused = await failure("POST", "/api/issues/item/state", { tracker: "azure_devops", scope: SCOPE, key: "1", state: "Shipped" });
  expect(refused).toContain("400");
  expect(patches()).toHaveLength(before + 2);
  expect(azure.state.issues.find((issue) => issue.id === 1)?.state).toBe("Active");
});

test("a body of about 64 KiB is refused before the tracker is asked anything", async () => {
  const before = azure.requests.length;
  const refused = await failure("POST", "/api/issues/item/update", { tracker: "azure_devops", scope: SCOPE, key: "2", body: "b".repeat(65_534) });
  expect(refused).toContain("400");
  expect(refused).toContain("An Azure DevOps description of about 64 KiB cannot be written: the read may have cut it. Edit it in Azure DevOps.");
  expect(azure.requests).toHaveLength(before);
});

test("a description the read cut refuses a body write, and nothing is written", async () => {
  const before = patches().length;
  const stored = azure.state.issues.find((issue) => issue.id === 4)?.body;
  const refused = await failure("POST", "/api/issues/item/update", { tracker: "azure_devops", scope: SCOPE, key: "4", body: "Short replacement." });
  expect(refused).toContain("400");
  expect(refused).toContain(
    "This Azure DevOps description is longer than one read, so Orbyn only has its first 64 KiB: writing it back would drop the rest. Edit it in Azure DevOps.",
  );
  // The stored work item was read first; no PATCH followed and the description is untouched.
  expect(azure.requests.some((request) => request.method === "GET" && request.path === "/acme/Orbyn/_apis/wit/workitems/4")).toBe(true);
  expect(patches()).toHaveLength(before);
  expect(azure.state.issues.find((issue) => issue.id === 4)?.body).toBe(stored);
  // A title-only write needs no read of the description, so it is not refused.
  const renamed = await service.api<{ title: string }>("POST", "/api/issues/item/update", {
    tracker: "azure_devops",
    scope: SCOPE,
    key: "4",
    title: "A very long description (renamed)",
  });
  expect(renamed.title).toBe("A very long description (renamed)");
  expect(patches()).toHaveLength(before + 1);
});

test("more tags than one read returns refuse a label write, and nothing is written", async () => {
  const before = patches().length;
  const stored = [...(azure.state.issues.find((issue) => issue.id === 5)?.labels ?? [])];
  const refused = await failure("POST", "/api/issues/item/update", { tracker: "azure_devops", scope: SCOPE, key: "5", labels: ["bug"] });
  expect(refused).toContain("400");
  expect(refused).toContain(
    "This Azure DevOps work item has more labels than one read, so Orbyn only has the first 100: writing the set back would drop the rest. Change them in Azure DevOps.",
  );
  expect(patches()).toHaveLength(before);
  expect(azure.state.issues.find((issue) => issue.id === 5)?.labels).toEqual(stored);
  // The description of that work item is whole, so a body write is still served.
  const written = await service.api<{ body: string }>("POST", "/api/issues/item/update", {
    tracker: "azure_devops",
    scope: SCOPE,
    key: "5",
    body: "Now documented.",
  });
  expect(written.body).toBe("Now documented.");
  expect(patches()).toHaveLength(before + 1);
});
