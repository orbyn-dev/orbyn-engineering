import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AcpRegistryEntry, ProviderList } from "../../../../api/types";
import { forgetKept } from "../../../../lib/keptData";
import { useConnection } from "../../../../product/state/connection";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { AcpRegistryView } from "../AcpRegistry";
import { AddProviderView } from "../AddEngineView";
import { useEngineUpdates } from "../engineUpdates";

const INITIAL_WORKSPACE = useWorkspace.getState();
const INLINE_CATALOG: ProviderList = { providers: [], install_commands: { antigravity: "curl -fsSL https://example.invalid/install.sh | bash" } };
const POPULATED: AcpRegistryEntry[] = [
  { id: "kimi", name: "Kimi Code", version: "1.0.0", description: "Moonshot CLI", installable: ["binary"], engine: null },
  { id: "goose", name: "Goose", version: "1.2.0", description: "Block agent", installable: ["binary"], engine: null },
];
const RECOVERED: AcpRegistryEntry[] = [
  ...POPULATED,
  { id: "qwen", name: "Qwen Code", version: "0.4.0", description: "Qwen CLI", installable: ["npx"], engine: null },
];

type Deferred = { promise: Promise<Response>; resolve: (entries: AcpRegistryEntry[]) => void; reject: (status: number, message: string) => void };
const jsonRes = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
const deferred = (): Deferred => {
  let done!: (res: Response) => void;
  const promise = new Promise<Response>((r) => { done = r; });
  return { promise, resolve: (entries) => done(jsonRes(entries)), reject: (status, message) => done(jsonRes({ code: "registry_error", message }, status)) };
};

function setupRegistryFetch(steps: Array<AcpRegistryEntry[] | Deferred | { status: number; message: string }>) {
  const base = fetch;
  let calls = 0;
  vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    if ((init?.method ?? "GET") === "GET" && String(input).startsWith("/api/acp/registry?")) {
      const step = steps[calls++] ?? steps[steps.length - 1];
      if (!step) return jsonRes([]);
      return Array.isArray(step) ? jsonRes(step) : "promise" in step ? step.promise : jsonRes({ code: "registry_error", message: step.message }, step.status);
    }
    return base(input, init);
  }));
  return () => calls;
}

const renderView = (inline: boolean) =>
  render(inline ? <AddProviderView onBack={() => undefined} onOpen={() => undefined} catalogOverride={INLINE_CATALOG} /> : <AcpRegistryView onBack={() => undefined} />);
const btn = (name: string) => screen.getByRole<HTMLButtonElement>("button", { name });
const refreshName = (inline: boolean) => (inline ? "Recheck" : "Refresh");

async function triggerManualFail(user: ReturnType<typeof userEvent.setup>, inline: boolean, message: string) {
  const refresh = btn(refreshName(inline));
  await waitFor(() => expect(refresh).toBeEnabled());
  refresh.focus();
  await user.keyboard("{Enter}");
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent(inline ? /Couldn’t refresh the ACP registry\./i : /Couldn't refresh the registry\./i);
  expect(alert).toHaveTextContent(message);
  expect(alert).toHaveTextContent(/Showing the previous result/i);
  expect(refresh).toHaveFocus();
  return within(alert).getByRole<HTMLButtonElement>("button", { name: "Retry" });
}

async function startRetryNoDuplicates(user: ReturnType<typeof userEvent.setup>, inline: boolean, retry: HTMLButtonElement, getCalls: () => number, expected: number) {
  retry.focus();
  expect(retry).toHaveFocus();
  fireEvent.click(retry);
  fireEvent.click(retry);
  await waitFor(() => expect(retry).toHaveAttribute("aria-busy", "true"));
  expect(retry).toBeDisabled();
  expect(btn(refreshName(inline))).toBeDisabled();
  await user.click(btn(refreshName(inline)));
  await user.keyboard("{Enter}");
  expect(getCalls()).toBe(expected);
}

const settleAndWaitCleared = async (done: () => void) => {
  await act(async () => done());
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
};

function resetState() {
  forgetKept();
  useConnection.setState({ offline: false, serviceDown: false, remote: false });
  useUi.setState({ toasts: [] });
  useEngineUpdates.setState({ running: {}, said: {}, logs: {}, ended: {} });
}

beforeEach(async () => { resetState(); installMockFetch(); await useWorkspace.getState().refreshEngines(); });
afterEach(() => { vi.restoreAllMocks(); resetState(); useWorkspace.setState({ engines: INITIAL_WORKSPACE.engines, refreshEngines: INITIAL_WORKSPACE.refreshEngines }); });

describe("UX-667: Engine registry refresh failure stale alert and recovery", () => {
  it.each([
    { inline: false, label: "populated dedicated AcpRegistryView" },
    { inline: true, label: "populated inline AddProviderView" },
  ])("$label shows alert + Retry + stale label, blocks duplicate loads, and recovers focus", async ({ inline }) => {
    const user = userEvent.setup();
    const [retryFail, retryRecover] = [deferred(), deferred()];
    const getCalls = setupRegistryFetch([POPULATED, { status: 502, message: "Registry upstream timed out." }, retryFail, retryRecover]);

    renderView(inline);
    const table = await screen.findByRole("table", { name: inline ? "Add provider" : "ACP registry" });
    const container = inline ? await within(table).findByRole("rowgroup", { name: "ACP registry" }) : table;
    expect(within(container).getByText("Kimi Code", { selector: ".name" })).toBeVisible();
    expect(container).not.toHaveAttribute("aria-describedby");

    const retry = await triggerManualFail(user, inline, "Registry upstream timed out.");
    const staleId = container.getAttribute("aria-describedby");
    expect(staleId).toBeTruthy();
    expect(document.getElementById(staleId!)).toHaveTextContent(/Stale · showing previous results/i);
    expect(within(container).getByText("Kimi Code", { selector: ".name" })).toBeVisible();

    await startRetryNoDuplicates(user, inline, retry, getCalls, 3);
    await act(async () => retryFail.reject(503, "Still unreachable."));
    await waitFor(() => expect(btn("Retry")).toBeEnabled());
    expect(screen.getByRole("alert")).toHaveTextContent("Still unreachable.");
    expect(btn("Retry")).toHaveFocus();

    await user.keyboard("{Enter}");
    await waitFor(() => expect(btn("Retry")).toHaveAttribute("aria-busy", "true"));
    expect(getCalls()).toBe(4);

    // Simulate Chromium pre-removal blur when the alert unmounts on recovery.
    const bannerEl = screen.getByRole("alert");
    const parent = bannerEl.parentNode!;
    const origRemoveChild = parent.removeChild.bind(parent);
    let sawPreRemovalBlur = false;
    const removeSpy = vi.spyOn(parent, "removeChild").mockImplementation(<T extends Node>(child: T): T => {
      if ((child as Node) === bannerEl) {
        sawPreRemovalBlur = true;
        const retryBtn = btn("Retry");
        const wasDisabled = retryBtn.disabled;
        retryBtn.disabled = false;
        retryBtn.blur();
        retryBtn.disabled = wasDisabled;
        expect(document.activeElement).toBe(document.body);
      }
      return origRemoveChild(child);
    });
    try { await settleAndWaitCleared(() => retryRecover.resolve(RECOVERED)); } finally { removeSpy.mockRestore(); }

    expect(sawPreRemovalBlur).toBe(true);
    expect(screen.queryByText(/Stale · showing previous results/i)).toBeNull();
    expect(container).not.toHaveAttribute("aria-describedby");
    expect(within(container).getByText("Qwen Code", { selector: ".name" })).toBeVisible();
    expect(btn(refreshName(inline))).toHaveFocus();
  });

  it("empty dedicated AcpRegistryView shows alert + Retry + stale empty label on refresh failure and recovers", async () => {
    const user = userEvent.setup();
    const retryRecover = deferred();
    const getCalls = setupRegistryFetch([[], { status: 500, message: "Registry cache expired." }, retryRecover]);

    renderView(false);
    expect(await screen.findByText("The registry is empty")).toBeVisible();

    const retry = await triggerManualFail(user, false, "Registry cache expired.");
    expect(screen.getByText("The registry is empty")).toBeVisible();
    expect(screen.getByText(/Stale · showing the previous empty result/i)).toBeVisible();

    await startRetryNoDuplicates(user, false, retry, getCalls, 3);
    await settleAndWaitCleared(() => retryRecover.resolve([]));
    expect(screen.queryByText(/Stale · showing the previous empty result/i)).toBeNull();
    expect(btn("Refresh")).toHaveFocus();
  });

  it.each([false, true])(
    "inline=%s respects deliberate focus moves and background clicks, survives OS window blur, and suppresses alert offline",
    async (inline) => {
      const user = userEvent.setup();
      const [pendingMove, pendingBg, pendingWinBlur] = [deferred(), deferred(), deferred()];
      setupRegistryFetch([
        POPULATED,
        { status: 500, message: "Fail 1." }, pendingMove,
        { status: 500, message: "Fail 2." }, pendingBg,
        { status: 500, message: "Fail 3." }, pendingWinBlur,
        { status: 503, message: "Upstream error." },
      ]);

      renderView(inline);
      await screen.findByText("Kimi Code", { selector: ".name" });

      const r1 = await triggerManualFail(user, inline, "Fail 1.");
      r1.focus();
      await user.keyboard("{Enter}");
      await waitFor(() => expect(r1).toHaveAttribute("aria-busy", "true"));
      const search = screen.getByRole("textbox", { name: inline ? "Search providers" : "Search the registry" });
      search.focus();
      await settleAndWaitCleared(() => pendingMove.resolve(POPULATED));
      expect(search).toHaveFocus();

      const r2 = await triggerManualFail(user, inline, "Fail 2.");
      r2.focus();
      await user.keyboard("{Enter}");
      await waitFor(() => expect(r2).toHaveAttribute("aria-busy", "true"));
      await user.click(screen.getByText(/Stale · showing previous results/i));
      if (document.activeElement === r2) {
        await act(async () => { r2.disabled = false; r2.blur(); await Promise.resolve(); r2.disabled = true; });
      }
      expect(document.activeElement).toBe(document.body);
      await settleAndWaitCleared(() => pendingBg.resolve(POPULATED));
      expect(document.activeElement).toBe(document.body);

      const r3 = await triggerManualFail(user, inline, "Fail 3.");
      r3.focus();
      const hasFocusSpy = vi.spyOn(document, "hasFocus").mockReturnValue(false);
      try {
        window.dispatchEvent(new FocusEvent("blur"));
        r3.blur();
        await act(async () => {});
        fireEvent.click(r3);
        await settleAndWaitCleared(() => pendingWinBlur.resolve(RECOVERED));
      } finally { hasFocusSpy.mockRestore(); }
      expect(btn(refreshName(inline))).toHaveFocus();

      await triggerManualFail(user, inline, "Upstream error.");
      act(() => useConnection.setState({ offline: true }));
      expect(screen.queryByRole("alert")).toBeNull();
      expect(screen.getByRole("status")).toHaveTextContent(/you['’]re offline/i);
    },
  );
});
