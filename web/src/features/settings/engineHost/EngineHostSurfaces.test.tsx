import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { withoutSharedStream } from "../../../api/streamHub";
import { createEngineHostMock, hostFixtures } from "../../../../mock/engineHost";
import { CauseChain } from "./HostParts";
import { EngineHostBanner, EngineHostCard } from "./HostCard";
import { EngineHostGroup } from "./HostGroup";
import { setEngineHostApi, type HostRow } from "../../enginehost";

afterEach(() => { setEngineHostApi(null); vi.unstubAllGlobals(); });
beforeEach(() => { withoutSharedStream(); });
const rowOf = (name: string) => screen.getByText(name, { selector: ".name" }).closest("[role=row]") as HTMLElement;

it("draws nothing, and no error, while the service answers 404 for the engine host", async () => {
  const fetching = vi.fn(async (_url: string, _init?: RequestInit) => new Response(JSON.stringify({ code: "not_found", message: "No such route." }), { status: 404, headers: { "content-type": "application/json" } }));
  vi.stubGlobal("fetch", fetching);
  render(<><EngineHostGroup /><EngineHostCard engineId="codex" /><EngineHostBanner engineId="codex" /></>);
  await act(async () => { await Promise.resolve(); });
  expect(screen.queryByText("Engine host")).toBeNull();
  expect(screen.queryByRole("table", { name: "Engine host" })).toBeNull();
  expect(screen.queryByRole("alert")).toBeNull();
  expect(fetching.mock.calls.every(([url, init]) => url === "/api/engine-host" && init!.method === "GET")).toBe(true);
});

it("lists one row per host with its chip and its line, as the frame does", async () => {
  setEngineHostApi(createEngineHostMock());
  render(<EngineHostGroup />);
  const table = await screen.findByRole("table", { name: "Engine host" });
  expect(within(table).getAllByRole("row").filter((row) => row.querySelector(".name"))).toHaveLength(6);
  expect(screen.getByText("Runs each engine family; starts on demand and restarts on crash.")).toBeVisible();
  expect(within(rowOf("Cursor")).getByText("Running")).toBeVisible();
  expect(within(rowOf("Cursor")).getByText("One host for every Cursor thread · since 09:30")).toBeVisible();
  expect(within(rowOf("Codex")).getByText("Restart 3 of 5 · next try in 4 s")).toBeVisible();
  expect(within(rowOf("Codex")).getByText("Restarting")).toBeVisible();
  expect(within(rowOf("Pi")).getByText("Version mismatch")).toBeVisible();
  expect(within(rowOf("Pi")).getByText("The engine host does not match this app version. Host protocol 2, app protocol 1.")).toBeVisible();
  // Try again is the only action, and only on the family that waits for the person.
  expect(screen.getAllByRole("button", { name: /try again/i })).toHaveLength(1);
  expect(within(rowOf("ACP agents")).getByRole("button", { name: "Try again" })).toBeVisible();
});

it("writes once for one Try again click, however fast the clicks come", async () => {
  const mock = createEngineHostMock({ delayMs: 20 });
  setEngineHostApi(mock);
  const user = userEvent.setup();
  render(<EngineHostGroup />);
  const button = await within(await screen.findByRole("table", { name: "Engine host" })).findByRole("button", { name: "Try again" });
  await user.dblClick(button);
  await waitFor(() => expect(within(rowOf("ACP agents")).getByText("Starting")).toBeVisible());
  expect(mock.writes).toEqual(["retry:acp"]);
  expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
});

it("says why a Try again failed on the row and keeps the button", async () => {
  const mock = createEngineHostMock();
  mock.retry = async () => { throw new Error("The host binary is missing."); };
  setEngineHostApi(mock);
  const user = userEvent.setup();
  render(<EngineHostGroup />);
  await user.click(await screen.findByRole("button", { name: "Try again" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("The host binary is missing.");
  expect(screen.getByRole("button", { name: "Try again" })).toBeEnabled();
});

it("shows the running card: version, protocol, SDK and what the host can do", async () => {
  setEngineHostApi(createEngineHostMock());
  render(<EngineHostCard engineId="cursor" />);
  const card = await screen.findByRole("group", { name: "Engine host" });
  expect(within(card).getByText("Running")).toBeVisible();
  expect(within(card).getByText("orbyn-engine-host 0.1.0")).toBeVisible();
  expect(within(card).getByText(/protocol 1/)).toBeVisible();
  expect(within(card).getByText("@cursor/sdk")).toBeVisible();
  expect(within(card).getByText("Steer a run, fork, background work, roll back, list models, report usage")).toBeVisible();
});

it("shows the restarting card with its last error closed, then the cause chain without a stack", async () => {
  const rows = hostFixtures().map((row) => (row.id === "codex" ? { ...row, last_error: { ...row.last_error!, stack: "at secret (host.mjs:1)" } as never } : row));
  setEngineHostApi(createEngineHostMock({ hosts: rows }));
  const user = userEvent.setup();
  render(<><EngineHostBanner engineId="codex" /><EngineHostCard engineId="codex" /></>);
  expect(await screen.findByRole("alert")).toHaveTextContent("The Codex engine host stopped at 09:41. 2 threads that were running on it failed. Your work in the project is kept.");
  expect(screen.getByText("Restart 3 of 5 · next try in 4 s")).toBeVisible();
  expect(screen.getByText("The engine host closed its output")).toBeVisible();
  expect(screen.queryByText("EPIPE")).toBeNull();
  await user.click(screen.getByRole("button", { name: "Show details" }));
  expect(screen.getByText("Kind: host")).toBeVisible();
  expect(screen.getByText("EPIPE")).toBeVisible();
  expect(screen.queryByText(/host\.mjs/)).toBeNull();
  await user.click(screen.getByRole("button", { name: "Hide details" }));
  expect(screen.queryByText("EPIPE")).toBeNull();
});

it("shows a mismatch with both protocol numbers and no button to fix it", async () => {
  setEngineHostApi(createEngineHostMock());
  render(<><EngineHostBanner engineId="pi" /><EngineHostCard engineId="pi" /></>);
  expect(await screen.findByRole("alert")).toHaveTextContent("The host speaks protocol 2; this app speaks protocol 1.");
  expect(screen.getByText("Refused at hello. Nothing is running on it.")).toBeVisible();
  expect(screen.getByText("orbyn-engine-host 0.2.0")).toBeVisible();
  expect(screen.getByText("Protocol 1")).toBeVisible();
  expect(screen.queryByRole("button")).toBeNull();
});

it("shows Not used with its own sentence", async () => {
  const rows: HostRow[] = [{ id: "cursor", name: "Cursor", state: "not_used", can_retry: false }];
  setEngineHostApi(createEngineHostMock({ hosts: rows }));
  render(<EngineHostCard engineId="cursor" />);
  expect(await screen.findByText("Not used. Cursor keeps running through its own program.")).toBeVisible();
});

it("numbers every cause outermost first and ends on the loop marker in plain words", () => {
  const causes = [{ name: "SessionError", message: "could not start the turn" }, { name: "Error", message: "read ECONNRESET", code: "ECONNRESET" },
    { name: "Error", message: "[Circular error cause]" }];
  render(<CauseChain kind="network" causes={causes} />);
  const items = screen.getAllByRole("listitem");
  expect(items.map((item) => item.textContent)).toEqual(["1SessionError could not start the turn", "2Error read ECONNRESET ECONNRESET", "3[Circular error cause]"]);
  expect(screen.getByText("Kind: network")).toBeVisible();
});

beforeEach(() => vi.useRealTimers());

it("opens nothing on the card for a crash that left neither how it ended nor words, and shows the text as written when it did", async () => {
  const base = hostFixtures().find((row) => row.id === "codex")!;
  const crash = { at: new Date().toISOString(), message: "x", stderr_tail: "", error_kind: undefined } as never;
  const bare: HostRow = { ...base, state: "crashed", restart: null, restart_count: 0, last_error: { message: "The host process closed its output.", causes: [] }, last_crash: crash };
  setEngineHostApi(createEngineHostMock({ hosts: [bare] }));
  const { unmount } = render(<EngineHostCard engineId="codex" />);
  expect(await screen.findByText("The host process closed its output.")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Show details" })).toBeNull();
  unmount();
  const words: HostRow = { ...bare, last_crash: { at: new Date().toISOString(), message: "x", stderr_tail: "line one\n<b>two</b> https://example.com", error_kind: "closed_output", exit_code: 3 } as never };
  setEngineHostApi(createEngineHostMock({ hosts: [words] }));
  const user = userEvent.setup();
  render(<EngineHostCard engineId="codex" />);
  await user.click(await screen.findByRole("button", { name: "Show details" }));
  const text = screen.getByText(/line one/);
  expect(text.tagName).toBe("PRE");
  expect(text.textContent).toBe("line one\n<b>two</b> https://example.com");
  expect(text.querySelector("a, b")).toBeNull();
});

it("enginehost-crashed-try-again, -busy, -failed: the card draws Try again beside Crashed, shows the spinner while sent, and says why in red when it fails", async () => {
  const crashed: HostRow = { id: "codex", name: "Codex", state: "crashed", stopped_at: new Date(2026, 10, 21, 9, 41).toISOString(), failed_threads: 2, can_retry: true,
    last_error: { message: "The host process closed its output.", causes: [] } };
  const mock = createEngineHostMock({ hosts: [crashed], delayMs: 30 });
  setEngineHostApi(mock);
  const user = userEvent.setup();
  const { unmount } = render(<EngineHostCard engineId="codex" />);
  const button = await screen.findByRole("button", { name: "Try again" });
  expect(within(button.closest(".setting-line") as HTMLElement).getByText("Crashed")).toBeVisible();
  expect(screen.getByText("Stopped at 09:41. 2 threads failed.")).toBeVisible();
  await user.click(button);
  expect(button).toHaveAttribute("aria-busy", "true");
  expect(screen.queryByRole("dialog")).toBeNull();
  await waitFor(() => expect(mock.writes).toEqual(["retry:codex"]));
  unmount();

  const failing = createEngineHostMock({ hosts: [crashed] });
  failing.retry = async () => { throw new Error("The service did not answer. Nothing changed."); };
  setEngineHostApi(failing);
  render(<EngineHostCard engineId="codex" />);
  await user.click(await screen.findByRole("button", { name: "Try again" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("The service did not answer. Nothing changed.");
  expect(screen.getByRole("button", { name: "Try again" })).toBeEnabled();
  expect(screen.getByText("Crashed")).toBeVisible();
});

it("engine-new-opencode-serve-stopped: OpenCode serve offers Start when stopped or not started, Restart when running or failed, and posts to /restart", async () => {
  const user = userEvent.setup();
  for (const state of ["stopped", "not_started"] as const) {
    const calls: { url: string; method: string }[] = [];
    vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
      calls.push({ url, method: init?.method ?? "GET" });
      if ((init?.method ?? "GET") === "GET") {
        return new Response(JSON.stringify([{ family: "opencode", state, restart_count: 0 }]), { status: 200, headers: { "content-type": "application/json" } });
      }
      return new Response(JSON.stringify({ family: "opencode", state: "starting", restart_count: 0 }), { status: 200, headers: { "content-type": "application/json" } });
    }));
    const { unmount } = render(<EngineHostCard engineId="opencode" />);
    const start = await screen.findByRole("button", { name: "Start" });
    expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Restart" })).toBeNull();
    await user.click(start);
    await waitFor(() => expect(calls.some((call) => call.method === "POST" && call.url === "/api/engine-host/opencode/restart")).toBe(true));
    unmount();
    setEngineHostApi(null);
    vi.unstubAllGlobals();
  }

  for (const state of ["running", "crashed", "cant_start", "restarting"] as const) {
    const row: HostRow = { id: "opencode_serve", name: "OpenCode", state, can_retry: state === "crashed" || state === "cant_start" };
    const mock = createEngineHostMock({ hosts: [row] });
    setEngineHostApi(mock);
    const { unmount } = render(<><EngineHostCard engineId="opencode" /><EngineHostGroup /></>);
    const restarts = await screen.findAllByRole("button", { name: "Restart" });
    expect(restarts).toHaveLength(2);
    expect(screen.queryByRole("button", { name: "Start" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
    await user.click(restarts[0]!);
    await waitFor(() => expect(mock.writes).toEqual(["retry:opencode_serve"]));
    unmount();
    setEngineHostApi(null);
  }

  const nonWritable = { ...createEngineHostMock({ hosts: [{ id: "opencode", name: "OpenCode", state: "stopped", can_retry: false }] }), writable: false };
  setEngineHostApi(nonWritable);
  render(<EngineHostCard engineId="opencode" />);
  expect(await screen.findByText("Stopped")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Start" })).toBeNull();
});
