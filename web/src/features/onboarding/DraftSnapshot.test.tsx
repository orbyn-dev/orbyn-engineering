import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../api/client";
import type { Attachment, EngineStatus, Project, Run } from "../../api/types";
import { installMockFetch } from "../../test-support";
import { wire, wireWrites } from "../../wire.test-support";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { DRAFT_KEY, useDraftStore } from "../../product/state/draftStore";
import { createSnapshotMock } from "../../../mock/snapshot";
import { SnapshotRuntime, transferSnapshots } from "../snapshot";
import { installSnapshotTransport } from "../snapshot/shell";
import { resetSnapshotRuntimeForTests, useSnapshot } from "../snapshot/runtime";
import { macState, sourceOf, takeOf } from "../snapshot/snapshotFixture.test-support";
import { DraftView } from "./DraftView";

const created = () => wireWrites().filter((call) => call.method === "POST" && call.path === "/api/threads");
const uploads = () => wire().filter((call) => /^\/api\/threads\/[^/]+\/attachments\?/.test(call.path));
const sources = () => wireWrites().filter((call) => /^\/api\/attachments\/[^/]+\/source$/.test(call.path));
const runs = () => wireWrites().filter((call) => /^\/api\/threads\/[^/]+\/runs$/.test(call.path));

let mock: ReturnType<typeof createSnapshotMock>;

beforeEach(() => {
  mock = createSnapshotMock({
    manual: true,
    state: macState({ supported: true, enabled: true, permissions: { screen_recording: true, accessibility: true }, needs_setup: null }),
  });
  installSnapshotTransport(mock);
  const service = installMockFetch();
  service.handle("PUT", "/api/projects/p-app/preferences", { values: { default_engine: "codex", default_model: "m", disabled_engines: [] } });
  useWorkspace.setState({
    projects: { data: [{ id: "p-app", name: "Fixture", trusted: true, is_git: true, path: "/fixture/a" } as Project], loading: false, error: null },
    engines: { data: [{ id: "codex", name: "Codex", auth: "logged_in", installed: true, capabilities: { managed: true } } as EngineStatus], loading: false, error: null },
  });
  useUi.setState({
    lastModel: { engine: "codex", model: "m", effort: null },
    drafts: { [DRAFT_KEY]: "Send this shot" },
  });
  useUi.getState().setPrefs({ snapshotEnabled: true });
  useDraftStore.setState({ files: [], snapShots: [], launch: null });
});

afterEach(() => {
  resetSnapshotRuntimeForTests();
  installSnapshotTransport(null);
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const view = () => render(<><SnapshotRuntime /><DraftView projectId="p-app" /></>);

describe("the new-thread composer", () => {
  it("keeps the draft caret after cancelling a pointer capture and respects keyboard focus", async () => {
    const user = userEvent.setup();
    view();
    const button = await screen.findByRole("button", { name: "Point and Chat" });
    const field = screen.getByRole<HTMLTextAreaElement>("textbox");
    await user.click(field);
    field.setSelectionRange(5, 5);
    await user.click(button);
    await waitFor(() => expect(useSnapshot.getState().capture?.id).toBeTruthy());
    act(() => mock.emit("snapshot://cancelled", { id: useSnapshot.getState().capture!.id }));
    expect(field).toHaveFocus();
    await user.keyboard("only ");
    expect(field).toHaveValue("Send only this shot");

    button.focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(useSnapshot.getState().capture?.id).toBeTruthy());
    act(() => mock.emit("snapshot://cancelled", { id: useSnapshot.getState().capture!.id }));
    expect(button).toHaveFocus();
  });

  it("holds a capture as a draft chip and uploads and sources it only when the person sends", async () => {
    useUi.setState({ snapshotIncludeAccessibility: true });
    mock.setTake(takeOf({ source: sourceOf({ accessible_text: "private" }) }));
    const user = userEvent.setup();
    view();
    await user.click(await screen.findByRole("button", { name: "Point and Chat" }));
    await waitFor(() => expect(useSnapshot.getState().capture?.id).toBeTruthy());
    mock.emit("snapshot://ready", { id: useSnapshot.getState().capture!.id });
    expect(await screen.findByText("Point and Chat · Safari")).toBeVisible();
    expect(screen.queryByRole("dialog", { name: "Review capture" })).toBeNull();
    expect(screen.getByText(/Not sent yet/)).toBeVisible();
    expect(screen.getByRole("textbox")).toHaveFocus();
    expect(uploads()).toHaveLength(0);
    expect(runs()).toHaveLength(0);

    useUi.setState({ snapshotIncludeAccessibility: false });
    useUi.setState({ snapshotIncludeAccessibility: true });
    await user.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(runs()).toHaveLength(1));
    const thread = runs()[0]?.path.split("/")[3];
    expect(created()).toHaveLength(1);
    expect(uploads().map((call) => call.path)).toEqual([`/api/threads/${thread}/attachments?name=${encodeURIComponent("Snap Shot · Safari.png")}`]);
    expect(sources()).toHaveLength(1);
    expect(sources()[0]?.body).toEqual({
      kind: "snap_shot",
      captured_at: "2026-11-22T14:32:08Z",
      app_name: "Safari",
      window_title: "Acme · Sign in",
      app_id: "com.apple.Safari",
    });
    expect(sources()[0]?.method).toBe("PUT");
    const attachmentId = sources()[0]?.path.split("/")[3];
    expect(runs()[0]?.path).toBe(`/api/threads/${thread}/runs`);
    expect((runs()[0]?.body as { attachment_ids?: string[] }).attachment_ids).toEqual([attachmentId]);
  });

  it("retries a lost run acknowledgement in the original thread without uploading again", async () => {
    const start = vi.spyOn(api, "startRun").mockRejectedValueOnce(new Error("lost response")).mockResolvedValue({ id: "ok" } as Run);
    const user = userEvent.setup();
    view();
    await user.click(await screen.findByRole("button", { name: "Point and Chat" }));
    mock.emit("snapshot://ready", { id: useSnapshot.getState().capture!.id });
    await screen.findByText("Point and Chat · Safari");
    await user.click(screen.getByRole("button", { name: "Send" }));
    await user.click(await screen.findByRole("button", { name: "Review draft for retry" }));
    await user.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(start).toHaveBeenCalledTimes(2));
    expect(start.mock.calls[0]?.[4]?.key).toBeTruthy();
    expect(start.mock.calls[1]).toEqual(start.mock.calls[0]);
    expect(created()).toHaveLength(1);
    expect(uploads()).toHaveLength(1);
    expect(sources()).toHaveLength(1);
  });
  it("consumes an accepted capture if text is revoked before acknowledgement", async () => {
    useUi.setState({ snapshotIncludeAccessibility: true });
    mock.setTake(takeOf({ source: sourceOf({ accessible_text: "private" }) }));
    const start = api.startRun;
    vi.spyOn(api, "startRun").mockImplementation(async (...args) => {
      const pending = start(...args);
      useUi.setState({ snapshotIncludeAccessibility: false });
      return pending;
    });
    const user = userEvent.setup();
    view();
    await user.click(await screen.findByRole("button", { name: "Point and Chat" }));
    mock.emit("snapshot://ready", { id: useSnapshot.getState().capture!.id });
    await screen.findByText("Point and Chat · Safari");
    await user.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(useDraftStore.getState().snapShots).toHaveLength(0));
    expect(runs()).toHaveLength(1);
  });

  it("stops a stale upload after removal and keeps the draft for a deliberate retry", async () => {
    let finish!: (attachment: Attachment) => void;
    const pending = new Promise<Attachment>((resolve) => { finish = resolve; });
    const upload = vi.spyOn(api, "uploadAttachment").mockReturnValue(pending);
    const remove = vi.spyOn(api, "removeAttachment").mockResolvedValue();
    const user = userEvent.setup();
    view();
    await user.click(await screen.findByRole("button", { name: "Point and Chat" }));
    mock.emit("snapshot://ready", { id: useSnapshot.getState().capture!.id });
    await screen.findByText("Point and Chat · Safari");
    await user.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(upload).toHaveBeenCalledTimes(1));
    await user.click(screen.getByRole("button", { name: "Remove Point and Chat · Safari" }));
    finish({ id: "partial" } as Attachment);
    await waitFor(() => expect(remove).toHaveBeenCalledWith("partial"));
    expect(runs()).toHaveLength(0);
    expect(sources()).toHaveLength(0);
    expect(screen.getByRole("textbox")).toHaveValue("Send this shot");
    await user.click(await screen.findByRole("button", { name: "Allow a new thread" }));
    await user.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(runs()).toHaveLength(1));
    expect(upload).toHaveBeenCalledTimes(1);
  });

  it("discards a held capture when its chip is removed before sending", async () => {
    const user = userEvent.setup();
    view();
    await user.click(await screen.findByRole("button", { name: "Point and Chat" }));
    mock.emit("snapshot://ready", { id: useSnapshot.getState().capture!.id });
    await screen.findByText("Point and Chat · Safari");
    await user.click(screen.getByRole("button", { name: "Remove Point and Chat · Safari" }));
    await waitFor(() => expect(mock.calls).toContainEqual({ command: "snapshot_discard", args: { id: "snap-1" } }));
    expect(screen.queryByText("Point and Chat · Safari")).toBeNull();
    expect(uploads()).toHaveLength(0);
  });
});

it("adds to the exact unsent workspace draft without creating a thread or uploading", async () => {
  view();
  await waitFor(() => expect(useSnapshot.getState().target?.kind).toBe("draft"));
  const scope = useSnapshot.getState().target!.scopeKey!;
  const file = new File(["local"], "shot.png");
  const shot = { captureId: "panel", source: sourceOf(), file, name: file.name, preview: "blob:panel" };
  await act(async () => transferSnapshots(scope, [shot], "  ", () => true));
  expect(screen.getByRole("textbox")).toHaveValue("Send this shot");
  const stored = useDraftStore.getState().snapShots[0]!;
  expect(stored.file).toBe(file);
  expect(stored.preview).not.toBe(shot.preview);
  expect(created()).toEqual([]);
  expect(uploads()).toEqual([]);
  expect(runs()).toEqual([]);
});
