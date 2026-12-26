import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../api/client";
import { DRAFT_KEY, SCRATCH, draftProjectSelection, useDraftStore } from "../product/state/draftStore";
import { redirect } from "../product/state/route";
import { clearBootPrefetch, useWorkspace } from "../product/state/workspace";
import { useUi } from "../product/state/ui";
import { installMockFetch } from "../test-support";
import { wireWrites } from "../wire.test-support";
import { holdEach } from "../wire.held.test-support";
import "./routeScreens.test-support";
import { App } from "./App";

it("keeps the project picked inside an unsent draft through a 401 and service sign-in", async () => {
  const mock = installMockFetch();
  const user = userEvent.setup();
  window.location.hash = "#/new/p-app";
  useUi.getState().setPrefs({ welcomeDone: true });
  render(<App />);
  const heading = await screen.findByRole("heading", { name: /What should we build in/ });
  await user.click(within(heading).getByRole("button"));
  await user.click(await screen.findByRole("option", { name: /marketing-site/ }));
  await user.type(screen.getByRole("textbox", { name: "Message" }), "Keep the invoice draft");
  expect(useUi.getState().draftProject).toBe("p-site");
  mock.reset("remote");
  await act(async () => { await api.info().catch(() => undefined); });
  await user.type(await screen.findByLabelText("Access key"), "orbyn-demo-key");
  await user.click(screen.getByRole("button", { name: "Sign in" }));
  await waitFor(() => expect(screen.getByRole("heading", { name: /What should we build in/ })).toHaveTextContent("marketing-site"));
  expect(screen.getByRole("textbox", { name: "Message" })).toHaveValue("Keep the invoice draft");
  expect(wireWrites().filter((call) => call.path === "/api/threads")).toEqual([]);
});

it("moves an unsent scratch draft into the folder explicitly added and trusted from its project picker", async () => {
  const mock = installMockFetch();
  mock.reset("empty");
  const user = userEvent.setup();
  window.location.hash = "#/new/scratch";
  useUi.getState().setPrefs({ welcomeDone: true });
  render(<App />);
  const scratch = await screen.findByRole("button", { name: "No project" });
  await user.type(screen.getByRole("textbox", { name: "Message" }), "Keep this draft");
  expect(useUi.getState().draftProject).toBe(SCRATCH);
  await user.click(scratch);
  await user.click(await screen.findByRole("option", { name: "Add project" }));
  const palette = await screen.findByRole("dialog", { name: "Command palette" });
  await user.type(await within(palette).findByLabelText("Folder path"), "/Users/dev/code/my-folder{Enter}");
  const trust = await screen.findByRole("button", { name: "Trust folder" });
  expect(useUi.getState().drafts[DRAFT_KEY]).toBe("Keep this draft");
  await user.click(trust);
  const heading = await screen.findByRole("heading", { name: /What should we build in/ });
  expect(within(heading).getByRole("button", { name: "my-folder" })).toBeVisible();
  const folder = useWorkspace.getState().projects.data?.find((project) => project.path === "/Users/dev/code/my-folder");
  expect(folder?.trusted).toBe(true);
  expect(window.location.hash).toBe(`#/new/${folder!.id}`);
  expect(useUi.getState().draftProject).toBe(folder!.id);
  expect(screen.getByRole("textbox", { name: "Message" })).toHaveValue("Keep this draft");
  expect(wireWrites().filter((call) => call.path === "/api/threads")).toEqual([]);
});

it("keeps an interrupted first send in its original project when another project appears in the new-thread URL", async () => {
  installMockFetch();
  window.location.hash = "#/new/p-site";
  useUi.getState().setPrefs({ welcomeDone: true, draftProject: "p-app" });
  useUi.getState().setDraft(DRAFT_KEY, "Check whether this arrived");
  const launch = { phase: "uncertain" as const, threadId: "t-done" };
  useDraftStore.setState({ launch });
  try {
    render(<App />);
    const review = await screen.findByRole("link", { name: "Review thread" });
    expect(review).toHaveAttribute("href", "#/threads/t-done");
    const heading = await screen.findByRole("heading", { name: /What should we build in/ });
    expect(within(heading).getByRole("button", { name: "orbyn-engineering-app" })).toBeDisabled();
    expect(screen.getByRole("textbox", { name: "Message" })).toHaveValue("Check whether this arrived");
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    expect(useUi.getState().draftProject).toBe("p-app");
    expect(useDraftStore.getState().launch).toEqual(launch);
    expect(wireWrites().filter((call) => call.path === "/api/threads" || call.path.endsWith("/runs"))).toEqual([]);
  } finally {
    act(() => useDraftStore.setState({ launch: null }));
  }
});

async function openScratchPicker() {
  const user = userEvent.setup();
  window.location.hash = "#/new/scratch";
  useUi.getState().setPrefs({ welcomeDone: true });
  render(<App />);
  await user.type(await screen.findByRole("textbox", { name: "Message" }), "Keep this draft");
  const picker = async () => {
    await user.click(await screen.findByRole("button", { name: "No project" }));
    await user.click(await screen.findByRole("option", { name: "Add project" }));
    const dialog = await screen.findByRole("dialog", { name: "Command palette" });
    return { dialog, field: await within(dialog).findByLabelText("Folder path") };
  };
  return { user, picker };
}

it("ignores a late folder add after Escape and reopening the same scratch draft picker", async () => {
  installMockFetch().reset("empty");
  // Project adds do not pass an AbortSignal. Track the held request itself.
  const held = holdEach("POST", "/api/projects/add");
  try {
    const { user, picker } = await openScratchPicker();
    const first = await picker();
    await user.type(first.field, "/Users/dev/code/first-folder{Enter}");
    await waitFor(() => expect(held).toHaveLength(1));
    expect(wireWrites()).toContainEqual({
      method: "POST", path: "/api/projects/add", body: { path: "/Users/dev/code/first-folder" },
    });
    expect(first.dialog).toBeVisible();
    expect(window.location.hash).toBe("#/new/scratch");
    // jsdom does not dispatch the native dialog cancel event for Escape.
    fireEvent(first.dialog, new Event("cancel", { cancelable: true }));
    await waitFor(() => expect(first.dialog).not.toBeInTheDocument());
    const second = await picker();
    await user.type(second.field, "/Users/dev/code/second-folder");
    await act(async () => { held[0]!.release(); });
    expect(second.dialog).toBeVisible();
    expect(second.field).toHaveValue("/Users/dev/code/second-folder");
    expect(window.location.hash).toBe("#/new/scratch");
    expect(useUi.getState().draftProject).toBe(SCRATCH);
    expect(useUi.getState().drafts[DRAFT_KEY]).toBe("Keep this draft");
    expect(useDraftStore.getState().pendingTrust).toBeNull();
    expect(wireWrites().filter((call) => call.path.endsWith("/trust"))).toEqual([]);
  } finally {
    for (const request of held) request.release();
  }
});

it("does not reuse a skipped trust visit when the same folder is trusted later from a direct link", async () => {
  installMockFetch();
  const user = userEvent.setup();
  const scratch = { name: "new", projectId: SCRATCH } as const;
  const trust = { name: "trust", projectId: "p-new", threadId: null } as const;
  redirect(scratch);
  useUi.getState().setPrefs({ welcomeDone: true, draftProject: SCRATCH });
  useUi.getState().setDraft(DRAFT_KEY, "Keep this draft");
  useUi.getState().setPalette("add-draft-project");
  // Leave the route screen unmounted to model its lazy chunk still loading.
  // A mounted App can read location.hash on any render, before hashchange fires.
  const select = draftProjectSelection();
  expect(select?.(trust.projectId, false)).toBe(true);
  useUi.getState().setPalette(null);
  redirect(trust);
  expect(useDraftStore.getState().pendingTrust?.projectId).toBe(trust.projectId);
  redirect(scratch);
  expect(useDraftStore.getState().pendingTrust).toBeNull();

  // Only the later, independent trust visit gets a chance to mount.
  redirect(trust);
  render(<App />);
  await user.click(await screen.findByRole("button", { name: "Trust folder" }));
  await waitFor(() => expect(window.location.hash).toBe("#/new/p-new"));
  expect(useWorkspace.getState().projects.data?.find((project) => project.id === "p-new")?.trusted).toBe(true);
  expect(await screen.findByRole("button", { name: "No project" })).toBeVisible();
  expect(screen.getByRole("textbox", { name: "Message" })).toHaveValue("Keep this draft");
  expect(useUi.getState().draftProject).toBe(SCRATCH);
  expect(useDraftStore.getState().pendingTrust).toBeNull();
});

it("adds a completed background clone without taking over a newer draft project picker", async () => {
  installMockFetch().reset("empty");
  const { user, picker } = await openScratchPicker();
  const first = await picker();
  await user.click(within(first.dialog).getByRole("button", { name: /Clone a repository/ }));
  const clone = await screen.findByRole("dialog", { name: "Clone a repository" });
  const held = holdEach("GET", "/api/clones");
  try {
    await user.type(within(clone).getByLabelText("Git URL or owner/name"), "https://example.com/team/invoice-tools.git{Enter}");
    await waitFor(() => expect(first.dialog).not.toBeInTheDocument());
    const next = await picker();
    await user.type(next.field, "/Users/dev/code/another-folder");
    await waitFor(() => expect(held).toHaveLength(1), { timeout: 3000 });
    await act(async () => { held[0]!.release(); });
    await waitFor(() => expect(useWorkspace.getState().projects.data).toContainEqual(
      expect.objectContaining({ name: "invoice-tools", trusted: false }),
    ));
    expect(next.dialog).toBeVisible();
    expect(next.field).toHaveValue("/Users/dev/code/another-folder");
    expect(window.location.hash).toBe("#/new/scratch");
    expect(useUi.getState().draftProject).toBe(SCRATCH);
    expect(useUi.getState().drafts[DRAFT_KEY]).toBe("Keep this draft");
    expect(useDraftStore.getState().pendingTrust).toBeNull();
  } finally {
    for (const request of held) request.release();
  }
});

describe("Boot waterfall parallelization", () => {
  beforeEach(() => { installMockFetch(); clearBootPrefetch(); sessionStorage.clear(); window.location.hash = ""; useUi.setState({ projectFolders: true, toasts: [] }); useUi.getState().setPrefs({ welcomeDone: true }); });
  afterEach(() => { clearBootPrefetch(); sessionStorage.clear(); window.location.hash = ""; vi.unstubAllGlobals(); vi.restoreAllMocks(); });

  it("kicks off projects, threads, shell, engines, and ide status concurrently with /api/info", async () => {
    sessionStorage.setItem("orbyn.token", "tok");
    let resolveInfo!: (r: Response) => void;
    const baseFetch = globalThis.fetch;
    const counts = new Map<string, number>();
    vi.stubGlobal("fetch", vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const path = String(input).split("?")[0] ?? String(input);
      counts.set(path, (counts.get(path) ?? 0) + 1);
      return path === "/api/info" && counts.get("/api/info") === 1 ? new Promise<Response>((r) => { resolveInfo = r; }) : baseFetch(input, init);
    }));
    render(<App />);
    await waitFor(() => { for (const p of ["/api/info", "/api/projects", "/api/threads", "/api/shell", "/api/engines", "/api/ide/status"]) expect(counts.get(p), p).toBe(1); });
    await act(async () => { resolveInfo(await baseFetch("/api/info")); });
    await screen.findByRole("navigation", { name: "Workspace" });
    expect([counts.get("/api/projects"), counts.get("/api/threads"), counts.get("/api/engines")]).toEqual([1, 1, 1]);
  });

  it("gates remote unauthenticated boot on /api/info and aborts preflight on 401 with zero toasts", async () => {
    vi.stubGlobal("location", { ...window.location, hostname: "remote.orbyn.example", hash: "", search: "", href: "https://remote.orbyn.example/" });
    const baseFetch = globalThis.fetch;
    const calls: string[] = [];
    vi.stubGlobal("fetch", vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const path = String(input).split("?")[0] ?? String(input);
      calls.push(path);
      return path === "/api/info" ? Promise.resolve(new Response(JSON.stringify({ code: "unauthorized", message: "Sign in." }), { status: 401 })) : baseFetch(input, init);
    }));
    const first = render(<App />);
    expect(await screen.findByLabelText("Access key")).toBeInTheDocument();
    expect(calls.filter((p) => p !== "/api/shell")).toEqual(["/api/info"]);
    expect(useUi.getState().toasts).toHaveLength(0);
    first.unmount();

    vi.stubGlobal("location", { ...window.location, hostname: "localhost", href: "http://localhost/" });
    sessionStorage.setItem("orbyn.token", "expired");
    vi.stubGlobal("fetch", vi.fn((input: RequestInfo | URL) => Promise.resolve(
      String(input).startsWith("/api/") ? new Response(JSON.stringify({ code: "unauthorized", message: "Sign in." }), { status: 401 }) : new Response("", { status: 404 }),
    )));
    render(<App />);
    expect(await screen.findByLabelText("Access key")).toBeInTheDocument();
    expect(useUi.getState().toasts).toHaveLength(0);
    expect([useWorkspace.getState().projects.error, useWorkspace.getState().engines.error]).toEqual([null, null]);
    expect([useWorkspace.getState().projects.loading, useWorkspace.getState().engines.loading]).toEqual([false, false]);
  });

  it("keeps the signed-in workspace when an older request finally returns 401", async () => {
    const mock = installMockFetch();
    mock.reset("remote");
    const user = userEvent.setup();
    const held = holdEach("GET", "/api/skills");
    render(<App />);
    await screen.findByLabelText("Access key");
    const pending = api.skills();
    await waitFor(() => expect(held).toHaveLength(1));
    await user.type(screen.getByLabelText("Access key"), "orbyn-demo-key");
    await user.click(screen.getByRole("button", { name: "Sign in" }));
    await screen.findByRole("navigation", { name: "Workspace" });
    await act(async () => {
      held[0]!.release();
      await expect(pending).rejects.toMatchObject({ status: 401 });
    });
    expect(screen.getByRole("navigation", { name: "Workspace" })).toBeVisible();
    expect(screen.queryByLabelText("Access key")).toBeNull();
  });

  it("aborts preflight on non-401 /api/info error and skips preflight on auxiliary routes", async () => {
    window.location.hash = "#/menubar";
    const paths: string[] = [];
    const signals: AbortSignal[] = [];
    const baseFetch = globalThis.fetch;
    vi.stubGlobal("fetch", vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const path = String(input).split("?")[0] ?? String(input);
      paths.push(path);
      if (init?.signal) signals.push(init.signal);
      return path === "/api/info" ? Promise.resolve(new Response(JSON.stringify({ code: "down", message: "Down" }), { status: 503 })) : baseFetch(input, init);
    }));
    const aux = render(<App />);
    expect(await screen.findByText("Can't reach Orbyn")).toBeInTheDocument();
    expect(paths.filter((p) => p !== "/api/shell")).toEqual(["/api/info"]);
    aux.unmount();

    window.location.hash = "";
    signals.length = 0;
    render(<App />);
    expect(await screen.findByText("Can't reach Orbyn")).toBeInTheDocument();
    await waitFor(() => expect(signals.some((s) => s.aborted)).toBe(true));
  });
});
