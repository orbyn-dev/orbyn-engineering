import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { PERSON_HEADER } from "../../../api/personKey";
import { CompatibilitySection } from "./CompatibilitySection";
import { setReposApi } from "../api";
import type { CompatMatrix, RepoRow } from "../contract";

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });

const trustedRepos: RepoRow[] = [
  { id: "svc", name: "service-api", path: "/work/svc", is_git: true, trusted: true, branch: "main", branches: ["main"], has_remote: false, primary: true, clone: null },
  { id: "cli", name: "web-client", path: "/work/cli", is_git: true, trusted: true, branch: "main", branches: ["main"], has_remote: false, primary: false, clone: null },
];

const sampleMatrix = (over: Partial<CompatMatrix> = {}): CompatMatrix => ({
  id: "mat-1",
  project_id: "p1",
  service_repo_id: "svc",
  service_repo_name: "service-api",
  client_repo_id: "cli",
  client_repo_name: "web-client",
  service_current_ref: "main",
  service_current_sha: "1111111aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  service_candidate_ref: "feat/v2",
  service_candidate_sha: "2222222bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
  client_current_ref: "main",
  client_current_sha: "3333333ccccccccccccccccccccccccccccccccc",
  client_candidate_ref: "feat/v2",
  client_candidate_sha: "4444444ddddddddddddddddddddddddddddddddd",
  check: {
    name: "Protocol v2 check",
    command: ["node", "scripts/compat.mjs"],
    timeout_secs: 60,
    stateful_changes: true,
  },
  check_fingerprint: "cfp",
  environment_fingerprint: "efp",
  generation: 1,
  pairs: [
    {
      pair: "current_current",
      service_sha: "1111111aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      client_sha: "3333333ccccccccccccccccccccccccccccccccc",
      check_fingerprint: "cfp",
      environment_fingerprint: "efp",
      outcome: "pass",
      exit_code: 0,
      duration_ms: 42,
      evidence: "cc ok",
      stale: false,
      stale_reason: null,
      finished_at: "2026-12-30T00:00:00Z",
    },
    {
      pair: "current_candidate",
      service_sha: "1111111aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      client_sha: "4444444ddddddddddddddddddddddddddddddddd",
      check_fingerprint: "cfp",
      environment_fingerprint: "efp",
      outcome: "pass",
      exit_code: 0,
      duration_ms: 51,
      evidence: "cur_cand ok",
      stale: false,
      stale_reason: null,
      finished_at: "2026-12-30T00:00:01Z",
    },
    {
      pair: "candidate_current",
      service_sha: "2222222bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
      client_sha: "3333333ccccccccccccccccccccccccccccccccc",
      check_fingerprint: "cfp",
      environment_fingerprint: "efp",
      outcome: "contract_fail",
      exit_code: 1,
      duration_ms: 33,
      evidence: "client v1 rejected",
      stale: false,
      stale_reason: null,
      finished_at: "2026-12-30T00:00:02Z",
    },
    {
      pair: "candidate_candidate",
      service_sha: "2222222bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
      client_sha: "4444444ddddddddddddddddddddddddddddddddd",
      check_fingerprint: "cfp",
      environment_fingerprint: "efp",
      outcome: "unknown",
      exit_code: null,
      duration_ms: null,
      evidence: null,
      stale: true,
      stale_reason: "service_candidate revision changed",
      finished_at: null,
    },
  ],
  recommendation: {
    rollout_order: "client_first",
    rollout_reason: "Deploy candidate client first, then candidate service.",
    rollback_order: "service_first",
    rollback_reason: "Restore old service first, then old client (stateless code path).",
    stateful_caveat: "WARNING: Passing compatibility checks verify code interfaces only and CANNOT prove stateful rollback is safe.",
  },
  created_at: "2026-12-30T00:00:00Z",
  updated_at: "2026-12-30T00:00:02Z",
  ...over,
});

afterEach(() => {
  setReposApi(null);
  vi.unstubAllGlobals();
});

it("hides cleanly when GET .../compat answers 404 or fewer than 2 trusted Git repos exist", async () => {
  const fetching = vi.fn(async () => json({ code: "not_found", message: "repo_compatibility not found" }, 404));
  vi.stubGlobal("fetch", fetching);
  const { container } = render(<CompatibilitySection projectId="p1" repos={trustedRepos} />);
  await waitFor(() => expect(fetching).toHaveBeenCalledTimes(1));
  await act(async () => { await Promise.resolve(); });
  expect(container).toBeEmptyDOMElement();

  const oneTrusted = [trustedRepos[0]!, { ...trustedRepos[1]!, trusted: false }];
  const single = render(<CompatibilitySection projectId="p1" repos={oneTrusted} />);
  expect(single.container).toBeEmptyDOMElement();
  expect(fetching).toHaveBeenCalledTimes(1);
});

it("creates a matrix via the form with person key and renders 4 cells, stale indicators, evidence, and rollout/rollback guidance", async () => {
  const created = sampleMatrix();
  const fetching = vi.fn(async (url: string, init?: RequestInit) => {
    const method = init?.method ?? "GET";
    if (method === "GET" && url.endsWith("/compat")) return json([]);
    if (method === "POST" && url.endsWith("/compat")) return json(created);
    return json({ code: "not_found" }, 404);
  });
  vi.stubGlobal("fetch", fetching);

  const user = userEvent.setup();
  render(<CompatibilitySection projectId="p1" repos={trustedRepos} />);

  const cmdInput = await screen.findByLabelText("Authorized check command");
  await user.type(cmdInput, "node scripts/compat.mjs");
  await user.click(screen.getByRole("checkbox", { name: /Includes stateful or schema changes/i }));
  await user.click(screen.getByRole("button", { name: "Create matrix" }));

  await waitFor(() => expect(screen.getByText("Protocol v2 check")).toBeVisible());
  const postCall = fetching.mock.calls.find(([, init]) => init?.method === "POST");
  expect(postCall).toBeDefined();
  expect(new Headers(postCall![1]?.headers).get(PERSON_HEADER)).toBe("mock-person-key");

  const grid = screen.getByRole("list", { name: "Compatibility combinations" });
  expect(within(grid).getByText("Current × Current")).toBeVisible();
  expect(within(grid).getByText("Current × Candidate")).toBeVisible();
  expect(within(grid).getByText("Candidate × Current")).toBeVisible();
  expect(within(grid).getByText("Candidate × Candidate")).toBeVisible();
  expect(within(grid).getAllByText("svc 1111111").length).toBeGreaterThan(0);
  expect(within(grid).getByText("Stale")).toBeVisible();
  expect(within(grid).getByText("service_candidate revision changed")).toBeVisible();
  expect(within(grid).getByText("client v1 rejected")).toBeInTheDocument();

  expect(screen.getByText(/Recheck current revisions/)).toBeVisible();
  expect(screen.queryByText(/Deploy candidate client first/)).toBeNull();
  expect(screen.getByRole("note")).toHaveTextContent("CANNOT prove stateful rollback is safe");
});

it("triggers run, cancel, update revisions, and delete with the person key", async () => {
  const initial = sampleMatrix();
  const running = sampleMatrix({
    pairs: initial.pairs.map((p, idx) => (idx === 0 ? { ...p, outcome: "running" } : p)),
  });
  const cancelled = sampleMatrix({
    pairs: initial.pairs.map((p, idx) => (idx === 0 ? { ...p, outcome: "cancelled" } : p)),
  });
  const updated = sampleMatrix({ generation: 2, service_candidate_ref: "release/v2" });

  const fetching = vi.fn(async (url: string, init?: RequestInit) => {
    const method = init?.method ?? "GET";
    if (method === "GET" && url.endsWith("/compat")) return json([initial]);
    if (method === "POST" && url.endsWith("/compat/mat-1/run")) return json(running);
    if (method === "POST" && url.endsWith("/compat/mat-1/cancel")) return json(cancelled);
    if (method === "POST" && url.endsWith("/compat/mat-1/update")) return json(updated);
    if (method === "DELETE" && url.endsWith("/compat/mat-1")) return new Response(null, { status: 204 });
    return json({ code: "not_found" }, 404);
  });
  vi.stubGlobal("fetch", fetching);

  const user = userEvent.setup();
  render(<CompatibilitySection projectId="p1" repos={trustedRepos} />);
  await screen.findByText("Protocol v2 check");

  await user.click(screen.getByRole("button", { name: "Run" }));
  await waitFor(() => expect(screen.getByRole("button", { name: "Cancel" })).toBeVisible());

  await user.click(screen.getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(screen.getByText("Cancelled")).toBeVisible());

  await user.click(screen.getByRole("button", { name: "Update revisions" }));
  const candField = screen.getByLabelText("Service candidate");
  await user.clear(candField);
  await user.type(candField, "release/v2");
  await user.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.getByText(/gen 2/)).toBeVisible());

  await user.click(screen.getByRole("button", { name: "Delete" }));
  await waitFor(() => expect(screen.queryByText("Protocol v2 check")).toBeNull());
});

it("drops prior evidence when a trusted repo is replaced or the project changes", async () => {
  const fetching = vi.fn(async () => json([sampleMatrix()]));
  vi.stubGlobal("fetch", fetching);
  const { rerender } = render(<CompatibilitySection projectId="p1" repos={trustedRepos} />);
  expect(await screen.findByText("Protocol v2 check")).toBeVisible();
  const replacement = [trustedRepos[0]!, { ...trustedRepos[1]!, id: "other" }];
  rerender(<CompatibilitySection projectId="p1" repos={replacement} />);
  expect(await screen.findByLabelText("Authorized check command")).toBeVisible();
  expect(screen.queryByText("Protocol v2 check")).toBeNull();
  rerender(<CompatibilitySection projectId="p2" repos={trustedRepos} />);
  expect(await screen.findByLabelText("Authorized check command")).toBeVisible();
  expect(screen.queryByText("Protocol v2 check")).toBeNull();
});

it("never saves an open edit after controls become disabled", async () => {
  const fetching = vi.fn(async () => json([sampleMatrix()]));
  vi.stubGlobal("fetch", fetching);
  const user = userEvent.setup();
  const { rerender } = render(<CompatibilitySection projectId="p1" repos={trustedRepos} />);
  await user.click(await screen.findByRole("button", { name: "Update revisions" }));
  rerender(<CompatibilitySection projectId="p1" repos={trustedRepos} disabled />);
  expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
  await user.type(screen.getByLabelText("Service candidate"), "{Enter}");
  expect(fetching).toHaveBeenCalledTimes(1);
});

it("withdraws the order and reloads after a run rejects moved pins", async () => {
  const matrix = sampleMatrix();
  const fresh = sampleMatrix({ pairs: matrix.pairs.map((p) => ({ ...p, stale: false, outcome: "pass" })) });
  const fetching = vi.fn()
    .mockResolvedValueOnce(json([fresh]))
    .mockResolvedValueOnce(json({ code: "invalid_input", message: "Pins moved." }, 400))
    .mockResolvedValueOnce(json([sampleMatrix({ generation: 2 })]));
  vi.stubGlobal("fetch", fetching);
  const user = userEvent.setup();
  render(<CompatibilitySection projectId="p1" repos={trustedRepos} />);
  expect(await screen.findByText(/Deploy candidate client first/)).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Run" }));
  expect(await screen.findByText(/gen 2/)).toBeVisible();
  expect(screen.queryByText(/Deploy candidate client first/)).toBeNull();
  expect(fetching).toHaveBeenCalledTimes(3);
});

it("hides evidence on a failed poll and keeps cancellation and retry available", async () => {
  const running = sampleMatrix({ pairs: sampleMatrix().pairs.map((p) => ({ ...p, outcome: "running" })) });
  const fetching = vi.fn()
    .mockResolvedValueOnce(json([running]))
    .mockRejectedValueOnce(new Error("Offline"))
    .mockResolvedValueOnce(json([sampleMatrix()]));
  vi.stubGlobal("fetch", fetching);
  const user = userEvent.setup();
  render(<CompatibilitySection projectId="p1" repos={trustedRepos} />);
  expect(await screen.findByText("cc ok")).toBeInTheDocument();
  const retry = await screen.findByRole("button", { name: "Retry" }, { timeout: 3000 });
  expect(screen.queryByText("cc ok")).toBeNull();
  expect(screen.getByRole("button", { name: /Cancel Protocol/ })).toBeEnabled();
  await user.click(retry);
  expect(await screen.findByText("Protocol v2 check")).toBeVisible();
});

const threeTrustedRepos: RepoRow[] = [
  ...trustedRepos,
  { id: "extra", name: "third-repo", path: "/work/third", is_git: true, trusted: true, branch: "stable", branches: ["stable"], has_remote: false, primary: false, clone: null },
];

const EDITED_REFS = [
  ["Service current ref", "srv-now"],
  ["Service candidate ref", "srv-next"],
  ["Client current ref", "cli-now"],
  ["Client candidate ref", "cli-next"],
] as const;

async function setupEditedCompatForm(repos: RepoRow[]) {
  const fetching = vi.fn(async (url: string, init?: RequestInit) => {
    const method = init?.method ?? "GET";
    if (method === "GET" && url.endsWith("/compat")) return json([]);
    if (method === "POST" && url.endsWith("/compat")) return json(sampleMatrix());
    return json({ code: "not_found" }, 404);
  });
  vi.stubGlobal("fetch", fetching);
  const user = userEvent.setup();
  render(<CompatibilitySection projectId="p1" repos={repos} />);
  await waitFor(() => expect(screen.getByRole("button", { name: "Client repository" })).toHaveTextContent("web-client"));
  for (const [label, value] of EDITED_REFS) {
    const input = screen.getByLabelText(label);
    await user.clear(input);
    await user.type(input, value);
    expect(input).toHaveValue(value);
  }
  return { user, fetching };
}

function expectEditedRefsIntact() {
  for (const [label, value] of EDITED_REFS) {
    expect(screen.getByLabelText(label)).toHaveValue(value);
  }
}

async function pickRepoOption(
  user: ReturnType<typeof userEvent.setup>,
  role: "Service" | "Client",
  method: "keyboard" | "pointer",
  selection: { key: string; label?: string },
) {
  const trigger = screen.getByRole("button", { name: `${role} repository` });
  if (method === "keyboard") {
    trigger.focus();
    await user.keyboard("{Enter}");
  } else {
    await user.click(trigger);
  }
  const listbox = await screen.findByRole("listbox", { name: `${role} repository` });
  if (selection.key === "{Escape}") {
    await user.keyboard("{Escape}");
  } else if (method === "keyboard") {
    await user.keyboard(selection.key);
  } else {
    await user.click(within(listbox).getByRole("option", { name: selection.label! }));
  }
  await waitFor(() => expect(screen.queryByRole("listbox")).toBeNull());
  expect(trigger).toHaveFocus();
  return trigger;
}

it.each(["keyboard", "pointer"] as const)(
  "UX-722: rejects selecting the Service repository as Client via %s while preserving edited refs, focus, and valid submission",
  async (method) => {
    const { user, fetching } = await setupEditedCompatForm(threeTrustedRepos);
    const clientTrigger = await pickRepoOption(user, "Client", method, { key: "{Home}{Enter}", label: "service-api" });

    expect(screen.getByRole("button", { name: "Service repository" })).toHaveTextContent("service-api");
    expect(clientTrigger).toHaveTextContent("web-client");
    expectEditedRefsIntact();

    const alert = screen.getByRole("alert");
    expect(alert).toHaveTextContent(/Service and client must be different repositories/i);
    expect(clientTrigger).toHaveAttribute("aria-describedby", alert.id);
    expect(fetching.mock.calls.every(([, init]) => (init?.method ?? "GET") === "GET")).toBe(true);

    await user.type(screen.getByLabelText("Authorized check command"), "node scripts/compat.mjs");
    await user.click(screen.getByRole("button", { name: "Create matrix" }));
    await waitFor(() => expect(fetching.mock.calls.some(([, init]) => init?.method === "POST")).toBe(true));
    const postCall = fetching.mock.calls.find(([, init]) => init?.method === "POST");
    const payload = JSON.parse(String(postCall![1]?.body));
    expect(payload).toMatchObject({
      service_repo_id: "svc",
      client_repo_id: "cli",
      service_current_ref: "srv-now",
      service_candidate_ref: "srv-next",
      client_current_ref: "cli-now",
      client_candidate_ref: "cli-next",
    });
  },
);

it.each(["keyboard", "pointer"] as const)(
  "UX-722: Escape changes nothing and a valid third repository remains selectable with edits preserved via %s",
  async (method) => {
    const { user } = await setupEditedCompatForm(threeTrustedRepos);

    await pickRepoOption(user, "Client", method, { key: "{Escape}" });
    expect(screen.getByRole("button", { name: "Service repository" })).toHaveTextContent("service-api");
    expect(screen.getByRole("button", { name: "Client repository" })).toHaveTextContent("web-client");
    expectEditedRefsIntact();
    expect(screen.queryByRole("alert")).toBeNull();

    await pickRepoOption(user, "Client", method, { key: "{Home}{Enter}", label: "service-api" });
    expect(screen.getByRole("alert")).toBeVisible();

    const clientTrigger = await pickRepoOption(user, "Client", method, { key: "{End}{Enter}", label: "third-repo" });
    expect(screen.getByRole("button", { name: "Service repository" })).toHaveTextContent("service-api");
    expect(clientTrigger).toHaveTextContent("third-repo");
    expect(clientTrigger).not.toHaveAttribute("aria-describedby");
    expectEditedRefsIntact();
    expect(screen.queryByRole("alert")).toBeNull();
  },
);

it.each(["keyboard", "pointer"] as const)(
  "handles intentional Service changes to a third repository or current Client without discarding edited refs via %s",
  async (method) => {
    const { user, fetching } = await setupEditedCompatForm(threeTrustedRepos);

    const svcTrigger = await pickRepoOption(user, "Service", method, { key: "{End}{Enter}", label: "third-repo" });
    expect(svcTrigger).toHaveTextContent("third-repo");
    expect(screen.getByRole("button", { name: "Client repository" })).toHaveTextContent("web-client");
    expectEditedRefsIntact();
    expect(screen.queryByRole("alert")).toBeNull();

    await pickRepoOption(user, "Service", method, { key: "{Home}{ArrowDown}{Enter}", label: "web-client" });
    expect(svcTrigger).toHaveTextContent("web-client");
    expect(screen.getByRole("button", { name: "Client repository" })).toHaveTextContent("third-repo");
    expectEditedRefsIntact();
    expect(screen.queryByRole("alert")).toBeNull();
    const status = screen.getByRole("status");
    expect(status).toHaveTextContent(/Moved Client to third-repo/i);
    expect(svcTrigger).toHaveAttribute("aria-describedby", status.id);

    await user.type(screen.getByLabelText("Authorized check command"), "node scripts/compat.mjs");
    await user.click(screen.getByRole("button", { name: "Create matrix" }));
    await waitFor(() => expect(fetching.mock.calls.some(([, init]) => init?.method === "POST")).toBe(true));
    const postCall = fetching.mock.calls.find(([, init]) => init?.method === "POST");
    const payload = JSON.parse(String(postCall![1]?.body));
    expect(payload.service_repo_id).toBe("cli");
    expect(payload.client_repo_id).toBe("extra");
  },
);

it("allows swapping Service and Client in a two-repo project while preserving edited refs and rejecting duplicate Client", async () => {
  const { user } = await setupEditedCompatForm(trustedRepos);

  await pickRepoOption(user, "Service", "pointer", { key: "", label: "web-client" });
  expect(screen.getByRole("button", { name: "Service repository" })).toHaveTextContent("web-client");
  expect(screen.getByRole("button", { name: "Client repository" })).toHaveTextContent("service-api");
  expectEditedRefsIntact();
  expect(screen.queryByRole("alert")).toBeNull();

  const clientTrigger = await pickRepoOption(user, "Client", "keyboard", { key: "{Home}{ArrowDown}{Enter}" });
  expect(screen.getByRole("button", { name: "Service repository" })).toHaveTextContent("web-client");
  expect(clientTrigger).toHaveTextContent("service-api");
  expectEditedRefsIntact();
  expect(screen.getByRole("alert")).toHaveTextContent(/web-client is selected as Service/i);
});
