import { afterEach, expect, it, vi } from "vitest";
import type { SnapShotDraft } from "../../snapshot";
import type { PointChatView } from "../model";
import { createSession, type Ports } from "./session";

const solo = { id: "s", kind: "solo" as const, label: "Solo", notice: "Local", preferred: true, threadId: "a" };
const crew = { ...solo, id: "c", kind: "channel" as const, label: "Crew", threadId: "b" };
type TestPorts = Ports<typeof solo | typeof crew, string>;
const send = { kind: "send", prompt: "Compare" } as const;
function shot(name: string): SnapShotDraft {
  return { name, captureId: name, preview: "blob:" + name, file: new File([name], name, { type: "image/png" }),
    source: { kind: "snap_shot", captured_at: "2026-11-22T14:32:08Z", app_name: "App", app_id: "app",
      window_title: name, accessible_text: "Private" } };
}
afterEach(() => { vi.unstubAllGlobals(); vi.useRealTimers(); });

async function fixture(routes = [{ ...crew }, { ...solo }], first: SnapShotDraft | null = shot("one")) {
  const revoke = vi.fn();
  vi.stubGlobal("URL", class extends URL { static override revokeObjectURL = revoke; });
  let view!: PointChatView;
  const deliver = vi.fn(async () => "receipt");
  const replay = { send: vi.fn<(check: () => boolean) => Promise<string>>(async () => "receipt"), uncertain: true };
  const attempt = { send: deliver, uncertain: false, detachReplay: vi.fn(() => replay) };
  const ports = {
    destinations: async () => routes,
    pick: vi.fn<TestPorts["pick"]>().mockResolvedValue(first),
    panel: vi.fn<TestPorts["panel"]>(async (op) => { if (op.kind === "update") view = op.view; }),
    prepare: vi.fn<TestPorts["prepare"]>(() => attempt),
    watch: vi.fn<TestPorts["watch"]>().mockResolvedValue({ phase: "reply", message: "Done" }),
    open: vi.fn<TestPorts["open"]>(), draft: vi.fn<TestPorts["draft"]>(),
    reveal: vi.fn(), setup: vi.fn(), ended: vi.fn(), deliveryInterrupted: vi.fn(), unavailable: vi.fn<TestPorts["unavailable"]>(), textAllowed: () => true, appearance: () => ({}),
  };
  const session = createSession(ports);
  await session.start();
  await session.act({ kind: "ready" });
  return { ...session, ports, revoke, attempt, replay, deliver, view: () => view };
}

it("never defaults to Crew, even when preferred, and requires an explicit choice", async () => {
  const { act, view, ports } = await fixture([crew]);
  expect(view().selected).toBe(-1);
  await act(send);
  expect(ports.prepare).not.toHaveBeenCalled();
  await act({ kind: "choose", index: 0 });
  await act(send);
  expect(ports.prepare.mock.calls[0]?.[0]).toEqual(crew);
});

it("pins Solo through navigation and retains the capture when delivery revalidation rejects it", async () => {
  const routes = [{ ...crew }, { ...solo }];
  const { act, view, ports, deliver, finish } = await fixture(routes);
  expect(view().selected).toBe(1);
  routes[1]!.threadId = "other";
  deliver.mockRejectedValueOnce(new Error("access revoked"));
  await act(send);
  expect(ports.prepare.mock.calls[0]?.[0]).toEqual(solo);
  expect(view()).toMatchObject({ phase: "edit", error: expect.any(String), picks: [{ label: "one" }] });
  expect(ports.watch).not.toHaveBeenCalled();
  await finish();
});

it("ends on initial cancellation but restores existing picks after a cancelled or failed add", async () => {
  const cancelled = await fixture(undefined, null);
  expect(cancelled.ports.ended).toHaveBeenCalledOnce();
  expect(cancelled.ports.panel).not.toHaveBeenCalledWith({ kind: "show" });
  const { act, ports, view, finish } = await fixture();
  ports.pick.mockResolvedValueOnce(null).mockRejectedValueOnce(new Error("No window"));
  await act({ kind: "add" });
  expect(view().picks).toHaveLength(1);
  await act({ kind: "add" });
  expect(view()).toMatchObject({ error: "No window", picks: [{ label: "one" }] });
  expect(ports.ended).not.toHaveBeenCalled();
  await finish();
});

it("releases replaced and removed URLs and strips optional text before draft transfer", async () => {
  const { act, ports, revoke, view } = await fixture();
  ports.pick.mockResolvedValueOnce(shot("two")).mockResolvedValueOnce(shot("three"));
  await act({ kind: "replace", index: 0 });
  expect(revoke).toHaveBeenCalledWith("blob:one");
  await act({ kind: "add" });
  await act({ kind: "remove", index: 0 });
  expect(revoke).toHaveBeenCalledWith("blob:two");
  await act({ kind: "text", enabled: false });
  expect(view().picks[0]).not.toHaveProperty("text");
  await act({ kind: "draft", prompt: "Continue" });
  expect(ports.draft.mock.calls[0]?.[1][0]?.source).not.toHaveProperty("accessible_text");
  expect(ports.panel).toHaveBeenLastCalledWith({ kind: "close", reveal: true });
});
