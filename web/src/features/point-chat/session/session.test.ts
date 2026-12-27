import { afterEach, expect, it, vi } from "vitest";
import type { SnapShotDraft } from "../../snapshot";
import { receiptStatus, type PointChatView } from "../model";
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
    receiptStatus: (id: string) => receiptStatus({ queued: id === "queued", unconfirmed: id === "uncertain" }),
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

it("rejects a late pick after expiry and confirms dismissal before discarding", async () => {
  const { act, ports, revoke, view, expire } = await fixture();
  let resolve!: (value: SnapShotDraft) => void;
  ports.pick.mockReturnValueOnce(new Promise((done) => { resolve = done; }));
  const adding = act({ kind: "add" });
  await vi.waitFor(() => expect(ports.pick).toHaveBeenCalledTimes(2));
  expire();
  resolve(shot("late"));
  await adding;
  expect(view()).toMatchObject({ phase: "expired", picks: [] });
  expect(revoke.mock.calls).toEqual([["blob:one"], ["blob:late"]]);
  await act({ kind: "cancel" });
  expect(view().confirm).toBe(true);
  await act({ kind: "discard" });
  await act(send);
  expect(ports.ended).toHaveBeenCalledOnce();
  expect(ports.prepare).not.toHaveBeenCalled();
});

it("suppresses duplicate sends and retries an uncertain receipt with the same attempt", async () => {
  const { act, ports, deliver, attempt, view } = await fixture();
  attempt.uncertain = true;
  deliver.mockRejectedValueOnce(new Error("lost response"));
  await Promise.all([act(send), act(send)]);
  expect(deliver).toHaveBeenCalledOnce();
  expect(view().phase).toBe("retry");
  await act(send);
  await act({ kind: "retry" });
  expect(ports.prepare).toHaveBeenCalledOnce();
  expect(deliver).toHaveBeenCalledTimes(2);
  expect(view()).toMatchObject({ phase: "reply", message: "Done", picks: [] });
  await act(send);
  await act({ kind: "open_thread" });
  expect(ports.open).toHaveBeenCalledWith("receipt");
  expect(deliver).toHaveBeenCalledTimes(2);
});

it("does not reopen a closed panel when an approval arrives late", async () => {
  const { act, ports, view } = await fixture();
  let resolve!: (result: { phase: "approval"; message: string }) => void;
  ports.watch.mockReturnValueOnce(new Promise((done) => { resolve = done; }));
  const sent = act(send);
  await vi.waitFor(() => expect(view().phase).toBe("working"));
  await act({ kind: "cancel" });
  expect(ports.watch.mock.calls[0]?.[1].aborted).toBe(true);
  resolve({ phase: "approval", message: "Review" });
  await sent;
  expect(ports.panel).toHaveBeenLastCalledWith({ kind: "close", reveal: false });
});

it("warns one minute before expiry, clears local picks and blocks delivery", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const { act, ports, view, revoke, finish } = await fixture();
  vi.advanceTimersByTime(4 * 60_000);
  expect(view().expiring).toBe(true);
  expect(view().picks).toHaveLength(1);
  vi.advanceTimersByTime(60_000);
  expect(view()).toMatchObject({ phase: "expired", picks: [], expiring: false });
  expect(revoke).toHaveBeenCalledWith("blob:one");
  await act(send);
  expect(ports.prepare).not.toHaveBeenCalled();
  await finish();
});

it("preserves the uncertain attempt when revealing Orbyn before retry", async () => {
  const { act, ports, deliver, attempt, view } = await fixture();
  attempt.uncertain = true;
  deliver.mockRejectedValueOnce(new Error("lost response"));
  await act(send);
  await act({ kind: "open_thread" });
  expect(ports.reveal).toHaveBeenCalledOnce();
  expect(ports.ended).not.toHaveBeenCalled();
  expect(view().phase).toBe("retry");
  await act({ kind: "retry" });
  expect(ports.prepare).toHaveBeenCalledOnce();
  expect(deliver).toHaveBeenCalledTimes(2);
});

it("ignores repeat openings during startup and expires an in-flight first pick", async () => {
  const { ports, finish, revoke, view } = await fixture();
  await finish();
  ports.panel.mockClear();
  let complete!: (shot: SnapShotDraft) => void;
  ports.pick.mockReturnValueOnce(new Promise((done) => { complete = done; }));
  const next = createSession(ports);
  const start = next.start();
  await next.show();
  await next.act({ kind: "ready" });
  await next.start();
  await next.show();
  expect(ports.panel).not.toHaveBeenCalled();
  expect(ports.pick).toHaveBeenCalledTimes(2);
  next.expire();
  complete(shot("late"));
  await start;
  expect(revoke).toHaveBeenCalledWith("blob:late");
  expect(view()).toMatchObject({ phase: "expired", picks: [], prompt: "" });
  await next.finish();
});

it("expires during destination loading without opening the picker", async () => {
  const { ports, finish, view } = await fixture();
  await finish();
  const next = createSession(ports);
  const started = next.start();
  next.expire();
  await started;
  await next.act({ kind: "ready" });
  expect(ports.pick).toHaveBeenCalledOnce();
  expect(view()).toMatchObject({ phase: "expired", picks: [] });
  await next.finish();
});

it("keeps a successful acknowledgement across expiry without exposing the response", async () => {
  const { act, ports, deliver, view, expire } = await fixture();
  let accept!: (id: string) => void;
  deliver.mockReturnValueOnce(new Promise((done) => { accept = done; }));
  const sending = act(send);
  expire();
  expect(view()).toMatchObject({ picks: [], prompt: "", busy: true });
  accept("accepted");
  await sending;
  expect(view()).toMatchObject({ phase: "reply", picks: [], prompt: "", busy: false });
  expect(ports.watch).not.toHaveBeenCalled();
  await act({ kind: "open_thread" });
  expect(ports.open).toHaveBeenCalledWith("accepted");
});

it.each(["pending", "lost"])("retains only the detached retry across expiry (%s)", async (when) => {
  const { act, ports, deliver, attempt, replay, revoke, view, expire, finish } = await fixture();
  attempt.uncertain = true;
  deliver.mockRejectedValueOnce(new Error("lost"));
  const sending = act(send);
  if (when === "pending") expire();
  await sending;
  expire();
  expire();
  expect(attempt.detachReplay).toHaveBeenCalledOnce();
  expect(revoke).toHaveBeenCalledOnce();
  expect(view()).toMatchObject({ phase: "retry", picks: [], prompt: "", includeText: false });
  await act(send);
  replay.send.mockRejectedValueOnce(new Error("lost again"));
  await act({ kind: "retry" });
  expect(view().phase).toBe("retry");
  await act({ kind: "retry" });
  expect(replay.send).toHaveBeenCalledTimes(2);
  expect(deliver).toHaveBeenCalledOnce();
  expect(ports.prepare).toHaveBeenCalledOnce();
  expect(view().phase).toBe("reply");
  await finish();
});

it("invalidates pending draft transfer and ignores late completion after lock", async () => {
  const { act, ports, view, expire, finish } = await fixture();
  let complete!: () => void;
  ports.draft.mockReturnValueOnce(new Promise((done) => { complete = done; }));
  const pending = act({ kind: "draft", prompt: "Context" });
  expire();
  expect(ports.draft.mock.calls[0]![3]()).toBe(false);
  complete();
  await pending;
  expect(view()).toMatchObject({ phase: "expired", picks: [], busy: false });
  expect(ports.ended).not.toHaveBeenCalled();
  await finish();
});

it("clears the text flag after removing the only selection with text", async () => {
  const { act, ports, view, finish } = await fixture();
  const other = shot("image");
  delete other.source.accessible_text;
  ports.pick.mockResolvedValueOnce(other);
  await act({ kind: "add" });
  await act({ kind: "remove", index: 0 });
  expect(view().includeText).toBe(false);
  await act(send);
  expect(ports.prepare.mock.calls[0]![3]).toBe(false);
  await finish();
});

it("does not redisplay late response text after lock while keeping the thread link", async () => {
  const { act, ports, view, expire } = await fixture();
  let complete!: (result: { phase: "reply"; message: string }) => void;
  ports.watch.mockReturnValueOnce(new Promise((done) => { complete = done; }));
  const sending = act(send);
  await vi.waitFor(() => expect(view().phase).toBe("working"));
  expire();
  expect(ports.watch.mock.calls[0]![1].aborted).toBe(true);
  complete({ phase: "reply", message: "Private reply" });
  await sending;
  expect(view()).toMatchObject({ phase: "reply", prompt: "", picks: [] });
  expect(view().message).toBeUndefined();
  await act({ kind: "open_thread" });
  expect(ports.open).toHaveBeenCalledWith("receipt");
});

const located = (name: string, key: string, toggle = false, x = -700) => ({
  ...shot(name), selection: { key, toggle, x, y: 32, width: 340, height: 230 },
});

it("anchors to the last successful pick and keeps picker identity out of every outgoing view and draft", async () => {
  const { act, view, ports, revoke } = await fixture(undefined, located("A", "1234567890abcdef"));
  ports.pick.mockResolvedValueOnce(located("B", "8765432100abcdef", true, 250)).mockResolvedValueOnce(null)
    .mockResolvedValueOnce(located("A-again", "1234567890abcdef", true));
  await act({ kind: "replace", index: 0 });
  expect(view().picks.map((p) => p.label)).toEqual(["A", "B"]);
  await act({ kind: "add" });
  await act({ kind: "add" });
  expect(view().picks.map((p) => p.label)).toEqual(["B"]);
  expect(revoke.mock.calls).toEqual([["blob:A"], ["blob:A-again"]]);
  const shows = ports.panel.mock.calls.map(([op]) => op).filter((op) => op.kind === "show");
  expect(shows).toEqual([-700, 250, 250, 250].map((x) =>
    ({ kind: "show", anchor: { x, y: 32, width: 340, height: 230 } })));
  expect(JSON.stringify(ports.panel.mock.calls)).not.toMatch(/1234567890abcdef|8765432100abcdef|toggle/);
  await act({ kind: "draft", prompt: "Keep this question" });
  expect(ports.draft.mock.calls[0]![1]).toEqual([shot("B")]);
  expect(ports.draft.mock.calls[0]![2]).toBe("Keep this question");
});

it("does not replace at the limit on additive picks and permits toggling off by key", async () => {
  const { act, view, ports, revoke, finish } = await fixture(undefined, located("A", "000000000000000a"));
  for (const name of ["b", "c", "d", "e"]) {
    ports.pick.mockResolvedValueOnce(located(name, name.repeat(16), true));
    await act({ kind: "add" });
  }
  expect(view().canAdd).toBe(false);
  ports.pick.mockResolvedValueOnce(located("too many", "ffffffffffffffff", true))
    .mockResolvedValueOnce(located("b-again", "bbbbbbbbbbbbbbbb", true));
  await act({ kind: "replace", index: 0 });
  expect(revoke).toHaveBeenCalledWith("blob:too many");
  expect(view().picks.map((p) => p.label)).toEqual(["A", "b", "c", "d", "e"]);
  await act({ kind: "replace", index: 0 });
  expect(view().canAdd).toBe(true);
  await act(send);
  const sent = ports.prepare.mock.calls[0]![2];
  expect(sent.map((s) => s.captureId)).toEqual(["A", "c", "d", "e"]);
  expect(sent.every((s) => !("selection" in s))).toBe(true);
  await finish();
});

it("opens Orbyn from the empty project state without starting a selection", async () => {
  const { ports, act } = await fixture([]);
  await act({ kind: "open_thread" });
  expect(ports.pick).not.toHaveBeenCalled();
  expect(ports.panel).toHaveBeenLastCalledWith({ kind: "close", reveal: true });
  expect(ports.ended).toHaveBeenCalledOnce();
});

it("removes text from earlier and pending picks even after the preference is restored", async () => {
  const { act, view, ports, finish } = await fixture();
  let complete!: (draft: SnapShotDraft) => void;
  ports.pick.mockReturnValueOnce(new Promise((done) => { complete = done; }));
  const picking = act({ kind: "add" });
  await vi.waitFor(() => expect(ports.pick).toHaveBeenCalledTimes(2));
  await act({ kind: "text", enabled: false });
  complete(shot("late"));
  await picking;
  expect(view().includeText).toBe(false);
  expect(view().picks.every((p) => !p.text)).toBe(true);
  await act(send);
  expect(ports.prepare.mock.calls[0]![2].every((s) => !s.source.accessible_text)).toBe(true);
  await finish();
});

it.each(["pending", "lost", "expired"])("never replays revoked text after a lost acknowledgement (%s)", async (when) => {
  const { act, view, ports, deliver, attempt, replay, expire, finish } = await fixture();
  attempt.uncertain = true;
  deliver.mockRejectedValueOnce(new Error("lost"));
  const sending = act(send);
  if (when === "pending") await act({ kind: "text", enabled: false });
  await sending;
  if (when === "expired") expire();
  await act({ kind: "text", enabled: false });
  expect(ports.prepare.mock.calls[0]![4]()).toBe(false);
  expect(view()).toMatchObject({ phase: "reply", picks: [], prompt: "", message: expect.stringMatching(/unconfirmed/) });
  await act({ kind: "retry" });
  expect(deliver).toHaveBeenCalledOnce();
  expect(replay.send).not.toHaveBeenCalled();
  await finish();
});

it("keeps the image-only retry when text access is revoked", async () => {
  const { act, view, deliver, attempt, finish } = await fixture();
  await act({ kind: "text", enabled: false });
  attempt.uncertain = true;
  deliver.mockRejectedValueOnce(new Error("lost"));
  await act(send);
  await act({ kind: "text", enabled: false });
  expect(view().phase).toBe("retry");
  await act({ kind: "retry" });
  expect(deliver).toHaveBeenCalledTimes(2);
  await finish();
});

it("invalidates the text-bearing transfer even if a later image-only send succeeds", async () => {
  const { act, ports, view, finish } = await fixture();
  let complete!: () => void;
  ports.draft.mockReturnValueOnce(new Promise((done) => { complete = done; }));
  const draft = act({ kind: "draft", prompt: "Review" });
  await act({ kind: "text", enabled: false });
  const current = ports.draft.mock.calls[0]![3];
  expect(current()).toBe(false);
  complete();
  await draft;
  expect(view()).toMatchObject({ phase: "edit", includeText: false, picks: [{ label: "one" }] });
  await act(send);
  expect(current()).toBe(false);
  expect(ports.prepare.mock.calls[0]![3]).toBe(false);
  await finish();
});

it.each(["discard", "revoke"])("withdraws authorization while a detached retry checks its target (%s)", async (reason) => {
  const { act, deliver, attempt, replay, expire, finish } = await fixture();
  attempt.uncertain = true;
  deliver.mockRejectedValueOnce(new Error("lost"));
  await act(send);
  expire();
  let resume!: () => void;
  replay.send.mockReturnValueOnce(new Promise((_, reject) => { resume = () => reject(new Error("cancelled")); }));
  const retry = act({ kind: "retry" });
  const allowed = replay.send.mock.calls[0]![0];
  expect(allowed()).toBe(true);
  if (reason === "discard") await act({ kind: "discard" });
  else await act({ kind: "text", enabled: false });
  expect(allowed()).toBe(false);
  resume();
  await retry;
  await finish();
});

it("offers an explicit one-shot draft handoff after a failed show without forwarding picker metadata", async () => {
  const { ports, show, act, fallbackPending, revoke } = await fixture(undefined, located("one", "private-key"));
  ports.panel.mockRejectedValueOnce(new Error("no panel"));
  await show();
  expect(fallbackPending()).toBe(true);
  expect(ports.panel).toHaveBeenLastCalledWith({ kind: "close", reveal: true });
  expect(ports.draft).not.toHaveBeenCalled();
  expect(revoke).not.toHaveBeenCalled();
  await act(send);
  await act({ kind: "choose", index: 0 });
  expect(ports.prepare).not.toHaveBeenCalled();
  const attach = ports.unavailable.mock.calls[0]![0]!;
  await Promise.all([attach(), attach()]);
  expect(ports.draft).toHaveBeenCalledExactlyOnceWith(solo, [shot("one")], "", expect.any(Function));
  expect(ports.ended).toHaveBeenCalledOnce();
  expect(fallbackPending()).toBe(false);
  expect(revoke).toHaveBeenCalledExactlyOnceWith("blob:one");
});

it("offers only the selection to the chosen channel after a rejected send, never its old prompt", async () => {
  const routes = [{ ...crew }, { ...solo }];
  const { ports, act, deliver } = await fixture(routes);
  deliver.mockRejectedValueOnce(new Error("rejected"));
  await act(send);
  ports.panel.mockRejectedValueOnce(new Error("update failed"));
  await act({ kind: "choose", index: 0 });
  routes.reverse();
  await ports.unavailable.mock.calls[0]![0]!();
  expect(ports.unavailable).toHaveBeenCalledWith(expect.any(Function), crew.label);
  expect(ports.draft).toHaveBeenCalledExactlyOnceWith(crew, [shot("one")], "", expect.any(Function));
  expect(deliver).toHaveBeenCalledOnce();
});

it("releases picks immediately when no existing conversation was selected", async () => {
  const { ports, show, revoke } = await fixture([crew]);
  ports.panel.mockRejectedValueOnce(new Error("no panel"));
  await show();
  expect(ports.unavailable).toHaveBeenCalledExactlyOnceWith();
  expect(revoke).toHaveBeenCalledOnce();
  expect(ports.ended).toHaveBeenCalledOnce();
});

it.each(["changed", "rejected"])("offers a retake after unsafe or failed handoff (%s)", async (why) => {
  const routes = [{ ...solo }];
  const { ports, show, revoke } = await fixture(routes);
  ports.panel.mockRejectedValueOnce(new Error("no panel"));
  await show();
  if (why === "changed") routes[0]!.threadId = "different";
  else ports.draft.mockRejectedValueOnce(new Error("composer unavailable"));
  const attach = ports.unavailable.mock.calls[0]![0]!;
  await attach();
  await attach();
  expect(ports.draft).toHaveBeenCalledTimes(why === "changed" ? 0 : 1);
  expect(ports.unavailable).toHaveBeenCalledTimes(2);
  expect(ports.unavailable).toHaveBeenLastCalledWith();
  expect(ports.ended).toHaveBeenCalledOnce();
  expect(revoke).toHaveBeenCalledOnce();
});

it.each(["timeout", "revoke", "finish", "lock"])("invalidates a retained fallback on %s", async (cause) => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const { ports, show, act, expire, finish, revoke } = await fixture();
  vi.advanceTimersByTime(290_000);
  ports.panel.mockRejectedValueOnce(new Error("no panel"));
  await show();
  const attach = ports.unavailable.mock.calls[0]![0]!;
  if (cause === "timeout") vi.advanceTimersByTime(10_000);
  if (cause === "revoke") await act({ kind: "text", enabled: false });
  if (cause === "finish") await finish();
  if (cause === "lock") expire();
  await attach();
  expect(ports.draft).not.toHaveBeenCalled();
  expect(ports.ended).toHaveBeenCalledOnce();
  expect(revoke).toHaveBeenCalledOnce();
});

it("invalidates the draft transfer guard when a fallback is replaced during handoff", async () => {
  const { ports, show, finish, revoke } = await fixture();
  ports.panel.mockRejectedValueOnce(new Error("no panel"));
  await show();
  let done!: () => void;
  ports.draft.mockReturnValueOnce(new Promise((resolve) => { done = resolve; }));
  const pending = ports.unavailable.mock.calls[0]![0]!();
  await vi.waitFor(() => expect(ports.draft).toHaveBeenCalledOnce());
  const current = ports.draft.mock.calls[0]![3];
  expect(current()).toBe(true);
  await finish();
  expect(current()).toBe(false);
  done();
  await pending;
  expect(ports.ended).toHaveBeenCalledOnce();
  expect(revoke).toHaveBeenCalledOnce();
});

it.each(["pending", "lost", "confirmed"])("never suggests a retake after a %s delivery", async (state) => {
  const { ports, act, show, attempt, deliver, revoke } = await fixture();
  let resolve!: (receipt: string) => void;
  if (state === "pending") deliver.mockReturnValueOnce(new Promise((done) => { resolve = done; }));
  if (state === "lost") {
    attempt.uncertain = true;
    deliver.mockRejectedValueOnce(new Error("lost"));
  }
  const sending = act(send);
  if (state !== "pending") await sending;
  ports.panel.mockRejectedValueOnce(new Error("no panel"));
  await show();
  if (state === "pending") resolve("late");
  await sending;
  expect(ports.deliveryInterrupted).toHaveBeenCalledExactlyOnceWith(state === "confirmed");
  expect(ports.unavailable).not.toHaveBeenCalled();
  expect(ports.ended).toHaveBeenCalledOnce();
  expect(revoke).toHaveBeenCalledOnce();
  expect(deliver).toHaveBeenCalledOnce();
});

it.each(["Failed", "Stopped", "Queued", "Completed", "Unconfirmed"] as const)("retains only the %s status on lock", async (status) => {
  const { act, ports, expire, view } = await fixture();
  ports.watch.mockResolvedValueOnce({ phase: "reply", status, message: "Private details" });
  await act(send);
  expire();
  expect(view()).toMatchObject({ phase: "reply", status, prompt: "", picks: [] });
  expect(view().message).toBeUndefined();
  await act({ kind: "open_thread" });
  expect(ports.open).toHaveBeenCalledWith("receipt");
});

it.each([
  ["queued", "Queued"], ["uncertain", "Unconfirmed"], ["accepted", "Sent"],
] as const)("keeps %s receipts accurate after expiry and detached replay", async (id, status) => {
  for (const detached of [false, true]) {
    const { act, ports, deliver, attempt, replay, view, expire, finish } = await fixture();
    if (detached) {
      attempt.uncertain = true;
      deliver.mockRejectedValueOnce(new Error("lost"));
      await act(send);
      expire();
      replay.send.mockResolvedValueOnce(id);
      await act({ kind: "retry" });
    } else {
      deliver.mockResolvedValueOnce(id);
      const pending = act(send);
      expire();
      await pending;
    }
    expect(view()).toMatchObject({ phase: "reply", status, prompt: "", picks: [] });
    expect(view().message).toBeUndefined();
    expect(ports.watch).not.toHaveBeenCalled();
    await finish();
  }
});

it("UX-289: requests discard confirmation on cancel during retry with unsent work instead of closing immediately", async () => {
  const { act, ports, deliver, attempt, view } = await fixture();
  attempt.uncertain = true;
  deliver.mockRejectedValueOnce(new Error("lost response"));
  await act(send);
  expect(view()).toMatchObject({ phase: "retry", prompt: "Compare", picks: [{ label: "one" }] });

  // Cancel (e.g. native close or Close button) must confirm before discarding the unsent retry.
  await act({ kind: "cancel" });
  expect(view().confirm).toBe(true);
  expect(ports.ended).not.toHaveBeenCalled();

  // Explicit discard ends the session; retry remains available until discarded.
  await act({ kind: "discard" });
  expect(ports.ended).toHaveBeenCalledOnce();
});
