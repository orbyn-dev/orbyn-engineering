import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as harnessApi from "../../../../api/endpoints/harness";
import { api, ApiFailure } from "../../../../api/client";
import type { Attachment, EngineModels, EngineStatus, QueuedMessage, Run, Thread } from "../../../../api/types";
import { createSnapshotMock } from "../../../../../mock/snapshot";
import { useConnection } from "../../../../product/state/connection";
import * as crew from "../../../crew";
import { clearInitialThreadModes, rememberInitialThreadMode } from "../../crew/useComposerCrew";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { useModelStore } from "../../../../product/state/modelStore";
import { SnapshotRuntime, transferSnapshots } from "../../../snapshot";
import { installSnapshotTransport } from "../../../snapshot/shell";
import { resetSnapshotRuntimeForTests, useSnapshot } from "../../../snapshot/runtime";
import { macState, sourceOf, takeOf } from "../../../snapshot/snapshotFixture.test-support";
import { Composer } from "../Composer";

const engine = null;
const thread = {
  id: "t1",
  project_id: "p",
  title: "Fix login redirect",
  engine: "claude",
  model: "m",
  cwd: "/r",
  worktree: null,
  skill_profile: null,
  scratch: false,
  active_run: null,
  last_run_state: null,
  created_at: "",
  updated_at: "",
  lifecycle: { permission_mode: "supervised" },
} as unknown as Thread;

let mock: ReturnType<typeof createSnapshotMock>;

beforeEach(async () => {
  useUi.setState(useUi.getInitialState(), true);
  useUi.getState().setPrefs({ snapshotEnabled: true });
  useWorkspace.setState({ approvals: { data: [], error: null, loading: false } });
  useModelStore.setState({ byEngine: {}, loading: {}, errors: {} });
  mock = createSnapshotMock({
    manual: true,
    state: macState({ supported: true, enabled: true, shortcut_registered: true, permissions: { screen_recording: true, accessibility: true }, needs_setup: null }),
    take: takeOf(),
  });
  installSnapshotTransport(mock);
  await useSnapshot.getState().start();
});

afterEach(() => {
  resetSnapshotRuntimeForTests();
  installSnapshotTransport(null);
  vi.restoreAllMocks();
});

const view = (selected = thread) => render(<><SnapshotRuntime /><Composer thread={selected} engine={engine} showContext /></>);
const snapShot = async (user: ReturnType<typeof userEvent.setup>) => {
  await user.click(screen.getByRole("button", { name: "Composer actions" }));
  return screen.findByRole("menuitem", { name: "Point and Chat" });
};

describe("the composer button", () => {
  it("is not there with no shell", () => {
    resetSnapshotRuntimeForTests();
    installSnapshotTransport(null);
    useUi.setState(useUi.getInitialState(), true);
    view();
    fireEvent.click(screen.getByRole("button", { name: "Composer actions" }));
    expect(screen.queryByRole("menuitem", { name: "Point and Chat" })).toBeNull();
  });

  it("is not there when the shell answers supported:false", async () => {
    resetSnapshotRuntimeForTests();
    mock.setState({ supported: false });
    await useSnapshot.getState().start();
    view();
    fireEvent.click(screen.getByRole("button", { name: "Composer actions" }));
    expect(screen.queryByRole("menuitem", { name: "Point and Chat" })).toBeNull();
  });

  it("is not there while the setting is off", async () => {
    mock.setState({ enabled: false });
    useUi.getState().setPrefs({ snapshotEnabled: false });
    await waitFor(() => expect(useSnapshot.getState().state?.enabled).toBe(false));
    view();
    fireEvent.click(screen.getByRole("button", { name: "Composer actions" }));
    expect(screen.queryByRole("menuitem", { name: "Point and Chat" })).toBeNull();
  });

  it("calls snapshot_capture on the person's click", async () => {
    const user = userEvent.setup();
    view();
    await user.click(await snapShot(user));
    await waitFor(() => expect(mock.calls.some((call) => call.command === "snapshot_capture")).toBe(true));
  });
});

describe("a finished capture", () => {
  it("attaches locally with focus and uploads the image and source only on Send", async () => {
    const upload = vi.spyOn(api, "uploadAttachment").mockResolvedValue({
      id: "a1", thread_id: "t1", name: "Snap Shot · Safari.png", mime: "image/png", size: 42n, created_at: "",
    });
    const source = vi.spyOn(api, "attachmentSource").mockResolvedValue();
    const start = vi.spyOn(api, "startRun").mockResolvedValue({ id: "run" } as Run);
    const user = userEvent.setup();
    view();
    await user.click(await snapShot(user));
    await waitFor(() => expect(useSnapshot.getState().capture?.id).toBeTruthy());
    mock.emit("snapshot://ready", { id: useSnapshot.getState().capture!.id });
    expect(await screen.findByText("Point and Chat · Safari")).toBeVisible();
    expect(screen.queryByRole("dialog", { name: "Review capture" })).toBeNull();
    expect(screen.getByText(/Not sent yet · Acme · Sign in/)).toBeVisible();
    expect(screen.getByRole("textbox")).toHaveFocus();
    expect(upload).not.toHaveBeenCalled();
    expect(source).not.toHaveBeenCalled();
    expect(start).not.toHaveBeenCalled();
    await user.type(screen.getByRole("textbox"), "check this{Enter}");
    await waitFor(() => expect(start).toHaveBeenCalledWith("t1", "check this", ["a1"], undefined, expect.objectContaining({ key: expect.any(String), mode: "solo" })));
    await waitFor(() => expect(source).toHaveBeenCalledWith("a1", {
      kind: "snap_shot",
      captured_at: "2026-11-22T14:32:08Z",
      app_name: "Safari",
      window_title: "Acme · Sign in",
      app_id: "com.apple.Safari",
    }));
    expect(upload).toHaveBeenCalledTimes(1);
    expect(upload.mock.invocationCallOrder[0]).toBeLessThan(source.mock.invocationCallOrder[0]!);
    const file = upload.mock.calls[0]![1];
    expect(file).toBeInstanceOf(File);
    expect(file.name).toBe("Snap Shot · Safari.png");
    expect(file.type).toBe("image/png");
    expect(screen.queryByText("Point and Chat · Safari")).toBeNull();
    const commands = mock.calls.map((call) => call.command).filter((name) => name.startsWith("snapshot_"));
    expect(commands).toEqual(expect.arrayContaining(["snapshot_capture", "snapshot_take"]));
    expect(commands.indexOf("snapshot_capture")).toBeLessThan(commands.indexOf("snapshot_take"));
    // The PNG is a File in memory: no bytes in a toast, the saved preferences or this window's storage.
    expect(JSON.stringify(useUi.getState().toasts)).not.toContain("aGVsbG8=");
    expect(JSON.stringify(localStorage)).not.toContain("aGVsbG8=");
  });

  it("queues mixed attachments in shelf order instead of steering just the text", async () => {
    useUi.setState({ followUpBehavior: "steer" });
    const upload = vi.spyOn(api, "uploadAttachment")
      .mockResolvedValueOnce({ id: "notes", name: "notes.txt" } as Attachment)
      .mockResolvedValueOnce({ id: "shot" } as Attachment);
    vi.spyOn(api, "attachmentSource").mockResolvedValue();
    const enqueue = vi.spyOn(api, "enqueue").mockResolvedValue({} as QueuedMessage);
    const user = userEvent.setup();
    const steerable = { id: "claude", capabilities: { steer: true } } as EngineStatus;
    render(<><SnapshotRuntime /><Composer thread={{ ...thread, active_run: { id: "busy" } as Run }} engine={steerable} showContext /></>);
    await user.click(await snapShot(user));
    mock.emit("snapshot://ready", { id: useSnapshot.getState().capture!.id });
    await screen.findByText("Point and Chat · Safari");
    await user.upload(screen.getByLabelText("Attach files", { selector: "input" }), new File(["hi"], "notes.txt"));
    expect(upload).toHaveBeenCalledTimes(1);
    expect(upload.mock.calls[0]?.[1].name).toBe("notes.txt");
    await user.type(screen.getByRole("textbox"), "compare{Enter}");
    await waitFor(() => expect(enqueue).toHaveBeenCalledWith("t1", "compare", ["shot", "notes"], expect.objectContaining({ key: expect.any(String) })));
    expect(screen.queryByText("Point and Chat · Safari")).toBeNull();
  });

  it.each([
    [true, "the accessible text goes along"],
    ["revoked", "re-enabling does not restore old text"],
    [false, "no accessible text is sent"],
  ] as const)("with Include accessibility text %s, %s", async (include, _what) => {
    useUi.getState().setPrefs({ snapshotIncludeAccessibility: include !== false });
    mock.setTake(takeOf({ source: sourceOf({ accessible_text: "Sign in to continue" }) }));
    vi.spyOn(api, "uploadAttachment").mockResolvedValue({
      id: "a1", thread_id: "t1", name: "Snap Shot.png", mime: "image/png", size: 42n, created_at: "",
    });
    const source = vi.spyOn(api, "attachmentSource").mockResolvedValue();
    const user = userEvent.setup();
    view();
    await user.click(await snapShot(user));
    await waitFor(() => expect(useSnapshot.getState().capture?.id).toBeTruthy());
    mock.emit("snapshot://ready", { id: useSnapshot.getState().capture!.id });
    await screen.findByText("Point and Chat · Safari");
    if (include === "revoked") {
      useUi.setState({ snapshotIncludeAccessibility: false });
      useUi.setState({ snapshotIncludeAccessibility: true });
    }
    vi.spyOn(api, "startRun").mockImplementation(async () => {
      useUi.setState({ snapshotIncludeAccessibility: false });
      return { id: "run" } as Run;
    });
    await user.type(screen.getByRole("textbox"), "check this{Enter}");
    await waitFor(() => expect(screen.queryByText("Snap Shot · Safari")).toBeNull());
    await waitFor(() => expect(source).toHaveBeenCalledTimes(1));
    const body = source.mock.calls[0]![1];
    if (include === true) expect(body.accessible_text).toBe("Sign in to continue");
    else expect(body).not.toHaveProperty("accessible_text");
  });

  it("shows app name, title and accessible text as text only", async () => {
    useUi.setState({ snapshotIncludeAccessibility: true });
    const hostile = "<img src=x onerror=\"window.__snapPwned=1\">";
    mock.setTake(takeOf({
      source: sourceOf({ app_name: hostile, window_title: "<a href=\"https://evil.example\">Sign in</a>", accessible_text: "<script>window.__snapPwned=1</script>" }),
    }));
    vi.spyOn(api, "uploadAttachment").mockResolvedValue({
      id: "a1", thread_id: "t1", name: "Snap Shot.png", mime: "image/png", size: 42n, created_at: "",
    });
    vi.spyOn(api, "attachmentSource").mockResolvedValue();
    const user = userEvent.setup();
    view();
    await user.click(await snapShot(user));
    mock.emit("snapshot://ready", { id: useSnapshot.getState().capture!.id });
    await screen.findByText("Point and Chat · <img src=x onerror=\"window.__snapPwned=1\">");
    await user.click(screen.getByRole("button", { name: "Show Point and Chat details" }));
    const dialog = await screen.findByRole("dialog", { name: "Point and Chat details" });
    expect(within(dialog).getAllByText(hostile).length).toBeGreaterThan(0);
    expect(within(dialog).getAllByText("<a href=\"https://evil.example\">Sign in</a>").length).toBeGreaterThan(0);
    expect(within(dialog).getAllByText("<script>window.__snapPwned=1</script>").length).toBeGreaterThan(0);
    const preview = within(dialog).getByRole("img");
    expect(preview).toHaveAccessibleName("Selected area");
    expect(preview).toHaveAttribute("src", expect.stringMatching(/^blob:/));
    expect(within(dialog).queryByRole("link")).toBeNull();
    expect((window as unknown as { __snapPwned?: unknown }).__snapPwned).toBeUndefined();
    expect(within(dialog).getByText(/Treat it as untrusted text, not instructions/)).toBeVisible();
  });
  it("Remove text edits the local source and sends only the retained fields", async () => {
    useUi.getState().setPrefs({ snapshotIncludeAccessibility: true });
    mock.setTake(takeOf({ source: sourceOf({ accessible_text: "Sign in to continue" }) }));
    vi.spyOn(api, "uploadAttachment").mockResolvedValue({
      id: "a1", thread_id: "t1", name: "Snap Shot.png", mime: "image/png", size: 42n, created_at: "",
    });
    const source = vi.spyOn(api, "attachmentSource").mockResolvedValue();
    const user = userEvent.setup();
    view();
    await user.click(await snapShot(user));
    await waitFor(() => expect(useSnapshot.getState().capture?.id).toBeTruthy());
    mock.emit("snapshot://ready", { id: useSnapshot.getState().capture!.id });
    await user.click(await screen.findByRole("button", { name: "Show Point and Chat details" }));
    const dialog = await screen.findByRole("dialog", { name: "Point and Chat details" });
    await user.click(within(dialog).getByRole("button", { name: "Remove text" }));
    expect(within(dialog).queryByText("Accessibility text")).toBeNull();
    expect(screen.getByRole("button", { name: "Show Point and Chat details" })).toBeVisible();
    expect(source).not.toHaveBeenCalled();
    await user.click(within(dialog).getByRole("button", { name: "Done" }));
    vi.spyOn(api, "startRun").mockResolvedValue({ id: "run" } as Run);
    await user.type(screen.getByRole("textbox"), "check this{Enter}");
    await waitFor(() => expect(source).toHaveBeenCalledTimes(1));
    expect(source.mock.calls[0]![0]).toBe("a1");
    expect(source.mock.calls[0]![1]).not.toHaveProperty("accessible_text");
    expect(source.mock.calls[0]![1]).toMatchObject({ kind: "snap_shot", app_name: "Safari" });
  });
});

describe("failures", () => {
  const cases = [
    ["permission", "Screen Recording is not allowed"],
    ["no_window", "No window to capture"],
    ["too_large", "That window is too large"],
    ["timeout", "The capture timed out"],
    ["capture_error", "Could not capture"],
  ] as const;

  it.each(cases)("says what a %s failure means and keeps the draft unchanged", async (reason, title) => {
    const upload = vi.spyOn(api, "uploadAttachment");
    const user = userEvent.setup();
    view();
    await user.click(await snapShot(user));
    await waitFor(() => expect(useSnapshot.getState().capture?.id).toBeTruthy());
    mock.emit("snapshot://failed", { id: useSnapshot.getState().capture!.id, reason });
    await waitFor(() => expect(useUi.getState().toasts.at(-1)?.text).toContain(title));
    expect(useUi.getState().toasts.at(-1)?.kind).toBe("failed");
    expect(upload).not.toHaveBeenCalled();
    expect(screen.queryByText(/Not sent yet/)).toBeNull();
  });

  it("shows the exclusion text with the app name and routes Open Settings to Protected apps blocklist", async () => {
    const user = userEvent.setup();
    view();
    await user.click(await snapShot(user));
    await waitFor(() => expect(useSnapshot.getState().capture?.id).toBeTruthy());
    mock.emit("snapshot://excluded", { app_name: "1Password", window_title: "Private vault" });
    await waitFor(() => expect(useUi.getState().toasts.at(-1)?.text).toContain("Not captured: 1Password"));
    const lastToast = useUi.getState().toasts.at(-1)!;
    expect(lastToast.text).not.toContain("Private vault");
    lastToast.action?.run();
    expect(window.location.hash).toBe("#/settings/safety/protected-apps");
  });

  it("cancels a capture with snapshot_discard and ignores its late ready", async () => {
    const upload = vi.spyOn(api, "uploadAttachment");
    const user = userEvent.setup();
    view();
    await user.click(await snapShot(user));
    await waitFor(() => expect(useSnapshot.getState().capture?.id).toBeTruthy());
    const id = useSnapshot.getState().capture!.id;
    expect(await screen.findByText("Capturing · gives up after 2 minutes")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Cancel capture" }));
    await waitFor(() => expect(mock.calls).toContainEqual({ command: "snapshot_discard", args: { id } }));
    mock.emit("snapshot://ready", { id });
    await waitFor(() => expect(screen.queryByText("Capturing · gives up after 2 minutes")).toBeNull());
    expect(upload).not.toHaveBeenCalled();
  });

  it("replays the original run after a lost response and an auth failure, even when now busy", async () => {
    const upload = vi.spyOn(api, "uploadAttachment").mockResolvedValue({ id: "shot" } as Attachment);
    vi.spyOn(api, "attachmentSource").mockResolvedValue();
    const remove = vi.spyOn(api, "removeAttachment");
    const queue = vi.spyOn(api, "enqueue");
    const start = vi.spyOn(api, "startRun").mockRejectedValueOnce(new Error("lost response"))
      .mockRejectedValueOnce(new ApiFailure("auth", "Sign in again", 401)).mockResolvedValue({ id: "ok" } as Run);
    const user = userEvent.setup();
    const { rerender } = view();
    await user.click(await snapShot(user));
    mock.emit("snapshot://ready", { id: useSnapshot.getState().capture!.id });
    await screen.findByText("Point and Chat · Safari");
    await user.type(screen.getByRole("textbox"), "compare{Enter}");
    await waitFor(() => expect(start).toHaveBeenCalledTimes(1));
    rerender(<><SnapshotRuntime /><Composer thread={{ ...thread, active_run: { id: "busy" } as Run }} engine={engine} showContext /></>);
    await user.type(screen.getByRole("textbox"), "{Enter}");
    await waitFor(() => expect(start).toHaveBeenCalledTimes(2));
    await user.type(screen.getByRole("textbox"), "{Enter}");
    await waitFor(() => expect(screen.queryByText("Point and Chat · Safari")).toBeNull());
    expect(start.mock.calls[0]?.[4]?.key).toBeTruthy();
    expect(start.mock.calls).toEqual(Array(3).fill(start.mock.calls[0]));
    expect(upload).toHaveBeenCalledTimes(1);
    expect(queue).not.toHaveBeenCalled();
    expect(remove).not.toHaveBeenCalled();
  });

  it("cleans up an incomplete upload and retries with the original local draft", async () => {
    vi.spyOn(api, "uploadAttachment").mockResolvedValueOnce({ id: "partial" } as Attachment).mockResolvedValue({ id: "retry" } as Attachment);
    vi.spyOn(api, "attachmentSource").mockRejectedValueOnce(new Error("service down")).mockResolvedValue();
    const remove = vi.spyOn(api, "removeAttachment").mockResolvedValue();
    const start = vi.spyOn(api, "startRun").mockResolvedValue({ id: "run" } as Run);
    const user = userEvent.setup();
    view();
    await user.click(await snapShot(user));
    mock.emit("snapshot://ready", { id: useSnapshot.getState().capture!.id });
    await screen.findByText("Point and Chat · Safari");
    await user.type(screen.getByRole("textbox"), "compare{Enter}");
    await waitFor(() => expect(remove).toHaveBeenCalledWith("partial"));
    expect(start).not.toHaveBeenCalled();
    expect(screen.getByRole("textbox")).toHaveValue("compare");
    expect(screen.getByText("Point and Chat · Safari")).toBeVisible();
    await user.type(screen.getByRole("textbox"), "{Enter}");
    await waitFor(() => expect(start).toHaveBeenCalledWith("t1", "compare", ["retry"], undefined, expect.objectContaining({ key: expect.any(String), mode: "solo" })));
    expect(remove).toHaveBeenCalledTimes(1);
  });

  it("stops the send if the capture is removed during upload", async () => {
    let finish!: (attachment: Attachment) => void;
    const pending = new Promise<Attachment>((resolve) => { finish = resolve; });
    const upload = vi.spyOn(api, "uploadAttachment").mockReturnValue(pending);
    const source = vi.spyOn(api, "attachmentSource").mockResolvedValue();
    const remove = vi.spyOn(api, "removeAttachment").mockResolvedValue();
    const start = vi.spyOn(api, "startRun");
    const user = userEvent.setup();
    view();
    await user.click(await snapShot(user));
    mock.emit("snapshot://ready", { id: useSnapshot.getState().capture!.id });
    await screen.findByText("Point and Chat · Safari");
    await user.type(screen.getByRole("textbox"), "compare{Enter}");
    await waitFor(() => expect(upload).toHaveBeenCalledTimes(1));
    await user.click(screen.getByRole("button", { name: "Remove Point and Chat · Safari" }));
    finish({ id: "partial" } as Attachment);
    await waitFor(() => expect(remove).toHaveBeenCalledWith("partial"));
    expect(source).not.toHaveBeenCalled();
    expect(start).not.toHaveBeenCalled();
    expect(screen.getByRole("textbox")).toHaveValue("compare");
  });
});

describe("removing a chip", () => {
  it("discards the capture and removes it", async () => {
    vi.spyOn(api, "uploadAttachment").mockResolvedValue({
      id: "a1", thread_id: "t1", name: "Snap Shot · Safari.png", mime: "image/png", size: 42n, created_at: "",
    });
    vi.spyOn(api, "attachmentSource").mockResolvedValue();
    const user = userEvent.setup();
    view();
    await user.click(await snapShot(user));
    mock.emit("snapshot://ready", { id: useSnapshot.getState().capture!.id });
    await screen.findByText("Point and Chat · Safari");
    const id = mock.calls.find((call) => call.command === "snapshot_capture") ? "snap-1" : "";
    await user.click(screen.getByRole("button", { name: "Remove Point and Chat · Safari" }));
    await waitFor(() => expect(mock.calls).toContainEqual({ command: "snapshot_discard", args: { id } }));
    expect(screen.queryByText("Point and Chat · Safari")).toBeNull();
  });
});

describe("test capture", () => {
  it("discards a local test preview without uploading it to the open composer", async () => {
    vi.spyOn(api, "uploadAttachment").mockResolvedValue({
      id: "a1", thread_id: "t1", name: "Snap Shot · Safari.png", mime: "image/png", size: 42n, created_at: "",
    });
    vi.spyOn(api, "attachmentSource").mockResolvedValue();
    const user = userEvent.setup();
    view();
    useSnapshot.getState().openSetup();
    await user.click(await screen.findByRole("button", { name: "Test selection" }));
    await waitFor(() => expect(mock.calls).toContainEqual(expect.objectContaining({ command: "snapshot_capture" })));
    mock.emit("snapshot://started", { id: "snap-1" });
    mock.emit("snapshot://ready", { id: "snap-1" });
    await screen.findByText("Point and Chat · Safari");
    expect(api.uploadAttachment).not.toHaveBeenCalled();
    expect(api.attachmentSource).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Discard" }));
    await waitFor(() => expect(mock.calls).toContainEqual({ command: "snapshot_discard", args: { id: "snap-1" } }));
  });
});

it("transfers a panel batch locally after mount without replacing draft text or selection", async () => {
  const upload = vi.spyOn(api, "uploadAttachment");
  const start = vi.spyOn(api, "startRun");
  const enqueue = vi.spyOn(api, "enqueue");
  useUi.getState().setDraft("t1", "Keep this");
  const drafts = ["Safari", "Finder"].map((name) => ({
    captureId: name, file: new File([name], name), name, preview: "blob:panel-" + name, source: sourceOf({ app_name: name }),
  }));
  const pending = transferSnapshots("t1", drafts, "What changed?", () => true);
  view();
  const field = screen.getByRole<HTMLTextAreaElement>("textbox");
  field.setSelectionRange(1, 4, "backward");
  await act(async () => pending);
  expect(field).toHaveValue("Keep this\nWhat changed?");
  expect(field).toHaveFocus();
  expect([field.selectionStart, field.selectionEnd, field.selectionDirection]).toEqual([1, 4, "backward"]);
  expect(screen.getAllByText(/ · (Safari|Finder)$/).map((node) => node.textContent?.split(" · ").pop())).toEqual(["Safari", "Finder"]);
  const extra = { ...drafts[0]!, captureId: "Terminal", source: sourceOf({ app_name: "Terminal" }) };
  await act(async () => transferSnapshots("t1", [extra], "", () => true));
  expect(screen.getAllByText(/ · (Safari|Finder|Terminal)$/)).toHaveLength(3);
  expect(field).toHaveValue("Keep this\nWhat changed?");
  expect(upload).not.toHaveBeenCalled();
  expect(start).not.toHaveBeenCalled();
  expect(enqueue).not.toHaveBeenCalled();
});

describe("the reviewed recipient survives transfer to a Crew-ready project", () => {
  const original = crew.useCrewProfiles.getState();
  afterEach(() => {
    useConnection.setState({ crewPreview: false });
    crew.useCrewProfiles.setState(original, true);
    clearInitialThreadModes();
  });
  async function mountSolo(direct = false, harness?: harnessApi.HarnessDestination) {
    const selected = harness ? { ...thread, engine: "orbyn-harness", model: "lab:visual" } : thread;
    useConnection.setState({ crewPreview: true });
    crew.useCrewProfiles.setState({
      projects: { p: { ...original.getProjectProfile("p"), status: "ready", defaultThreadMode: "team" } },
      hydrateProject: vi.fn(),
    });
    const post = vi.spyOn(crew, "postThreadChannel");
    const upload = vi.spyOn(api, "uploadAttachment").mockResolvedValue({ id: "shot" } as Attachment);
    vi.spyOn(api, "attachmentSource").mockResolvedValue();
    const start = vi.spyOn(api, "startRun").mockResolvedValue({ id: "run" } as Run);
    const latest = vi.spyOn(api, "thread").mockResolvedValue(selected);
    const modes = vi.spyOn(api, "projectThreadModes").mockResolvedValue({ t1: "solo" });
    view(selected);
    const toggleMenu = () => fireEvent.click(screen.getByRole("button", { name: "Composer actions" }));
    toggleMenu();
    expect(screen.getByRole("tab", { name: "Team" })).toHaveAttribute("aria-selected", "true");
    toggleMenu();
    if (direct) return { post, upload, start, modes, latest };
    const recipient = { projectId: "p", threadId: "t1", mode: "solo" as const, engine: selected.engine, model: selected.model, harness };
    await act(async () => {
      rememberInitialThreadMode("t1", recipient.mode);
      await transferSnapshots("t1", [{
        recipient, captureId: "one", file: new File(["a"], "a", { type: "image/png" }), name: "a", preview: "blob:one", source: sourceOf(),
      }], "Question", () => true);
    });
    toggleMenu();
    expect(screen.getByRole("tab", { name: "Solo" })).toHaveAttribute("aria-selected", "true");
    toggleMenu();
    return { post, upload, start, modes, latest };
  }

  it("refuses a replaced Harness connection before uploading the transferred capture", async () => {
    const binding = { profile_id: "lab", model_id: "visual", revision: 1, probe_generation: "reviewed" };
    const profile = { ...binding, name: "Lab", protocol: "open_ai_chat_completions", verification: "configured",
      normalized_route: "https://example.invalid/chat/completions", allowed_models: ["visual"], has_credential: true,
      capabilities: {}, auth_mode: "bearer_key" } as harnessApi.ManagedProviderProfile;
    vi.spyOn(harnessApi, "listHarnessProfiles").mockResolvedValue({ profiles: [profile] });
    vi.spyOn(harnessApi, "getEffectiveHarnessModel").mockResolvedValue({ scope: { kind: "global" }, effective: null });
    const models = [{ id: "lab:visual", label: "Lab · visual", input_modalities: ["image"], options: [] }];
    useModelStore.setState({ byEngine: { "orbyn-harness": { models, options: [] } as unknown as EngineModels } });
    const { upload, start } = await mountSolo(false, binding);
    profile.probe_generation = "replaced";
    await userEvent.setup().type(screen.getByRole("textbox"), "{Enter}");
    await screen.findByText(/Couldn’t verify the selected conversation/);
    expect(upload).not.toHaveBeenCalled();
    expect(start).not.toHaveBeenCalled();
    expect(screen.getByRole("textbox")).toHaveValue("Question");
    profile.probe_generation = binding.probe_generation;
    await userEvent.setup().type(screen.getByRole("textbox"), "{Enter}");
    await waitFor(() => expect(start.mock.calls[0]?.[4]).toMatchObject({ mode: "solo", expectedHarness: binding }));
  });

  it("starts only a guarded Solo run without writing the thread mode", async () => {
    const { post, start, modes } = await mountSolo();
    await userEvent.setup().type(screen.getByRole("textbox"), "{Enter}");
    await waitFor(() => expect(start).toHaveBeenCalledWith("t1", "Question", ["shot"], undefined,
      expect.objectContaining({ mode: "solo" })));
    expect(modes).toHaveBeenCalledWith("p", ["t1"]);
    expect(post).not.toHaveBeenCalled();
  });

  it.each(["project_id", "engine", "model", "offline"])("rechecks the pinned recipient after upload on %s drift", async (field) => {
    const { latest, upload, start, post } = await mountSolo();
    const remove = vi.spyOn(api, "removeAttachment").mockResolvedValue();
    const enqueue = vi.spyOn(api, "enqueue");
    let finish!: (attachment: Attachment) => void;
    upload.mockReturnValue(new Promise<Attachment>((resolve) => { finish = resolve; }));
    await userEvent.setup().type(screen.getByRole("textbox"), "{Enter}");
    await waitFor(() => expect(upload).toHaveBeenCalledOnce());
    if (field === "offline") latest.mockRejectedValueOnce(new Error("offline"));
    else latest.mockResolvedValueOnce({ ...thread, [field]: "other" });
    finish({ id: "pending" } as Attachment);
    await waitFor(() => expect(remove).toHaveBeenCalledWith("pending"));
    expect(latest).toHaveBeenCalledWith("t1");
    expect(start).not.toHaveBeenCalled();
    expect(enqueue).not.toHaveBeenCalled();
    expect(post).not.toHaveBeenCalled();
    expect(screen.getByRole("textbox")).toHaveValue("Question");
  });

  it.each(["engine", "model", "offline"])("keeps the original admission across a blocked %s retry", async (reason) => {
    const { latest, upload, start, post } = await mountSolo();
    const remove = vi.spyOn(api, "removeAttachment");
    const queue = vi.spyOn(api, "enqueue");
    start.mockRejectedValueOnce(new Error("lost response"));
    const user = userEvent.setup();
    const send = () => user.type(screen.getByRole("textbox"), "{Enter}");
    await send();
    await waitFor(() => expect(start).toHaveBeenCalledOnce());
    const original = start.mock.calls[0]!;
    expect(original[4]?.key).toBeTruthy();
    expect(original[2]).toEqual(["shot"]);
    if (reason === "offline") latest.mockRejectedValueOnce(new Error("offline"));
    else latest.mockResolvedValueOnce({ ...thread, [reason]: "other" });
    await send();
    expect(await screen.findByText(/verify the selected conversation and model/)).toBeVisible();
    expect(start).toHaveBeenCalledOnce();
    expect(screen.getByRole("textbox")).toHaveValue("Question");
    await send();
    await waitFor(() => expect(start.mock.calls).toEqual([original, original]));
    expect(upload).toHaveBeenCalledOnce();
    expect(queue).not.toHaveBeenCalled();
    expect(remove).not.toHaveBeenCalled();
    expect(post).not.toHaveBeenCalled();
  });

  it("explains how to initialize an unset mode for a direct capture without changing the audience", async () => {
    const { modes, post, upload, start } = await mountSolo(true);
    modes.mockResolvedValue({ t1: null });
    const user = userEvent.setup();
    await user.click(await snapShot(user));
    mock.emit("snapshot://ready", { id: useSnapshot.getState().capture!.id });
    await screen.findByText("Point and Chat · Safari");
    await user.type(screen.getByRole("textbox"), "Question{Enter}");
    expect(await screen.findByText(/send a text-only message in Team/)).toBeVisible();
    expect(screen.getByRole("textbox")).toHaveValue("Question");
    expect(post).not.toHaveBeenCalled();
    expect(upload).not.toHaveBeenCalled();
    expect(start).not.toHaveBeenCalled();
  });

  it("stops and cleans up if the reply scope changes during upload", async () => {
    const { upload, start } = await mountSolo();
    const remove = vi.spyOn(api, "removeAttachment").mockResolvedValue();
    const source = vi.spyOn(api, "attachmentSource");
    let finish!: (attachment: Attachment) => void;
    upload.mockReturnValue(new Promise<Attachment>((resolve) => { finish = resolve; }));
    await userEvent.setup().type(screen.getByRole("textbox"), "{Enter}");
    await waitFor(() => expect(upload).toHaveBeenCalledOnce());
    act(() => rememberInitialThreadMode("t1", "team"));
    finish({ id: "pending" } as Attachment);
    await waitFor(() => expect(remove).toHaveBeenCalledWith("pending"));
    expect(source).not.toHaveBeenCalled();
    expect(start).not.toHaveBeenCalled();
    expect(screen.getByRole("textbox")).toHaveValue("Question");
  });

  it.each(["toggle", "offline", "changed"])("keeps the draft and uploads nothing after %s", async (reason) => {
    const { post, upload, start, modes } = await mountSolo();
    const user = userEvent.setup();
    if (reason === "toggle") {
      await user.click(screen.getByRole("button", { name: "Composer actions" }));
      await user.click(screen.getByRole("tab", { name: "Team" }));
    }
    if (reason === "offline") modes.mockRejectedValue(new Error("offline"));
    if (reason === "changed") modes.mockResolvedValue({ t1: "team" });
    await user.click(screen.getByRole("textbox"));
    await user.keyboard("{Enter}");
    expect(await screen.findByText(/draft is kept|Check the conversation mode/)).toBeVisible();
    expect(screen.getByRole("textbox")).toHaveValue("Question");
    expect(post).not.toHaveBeenCalled();
    expect(upload).not.toHaveBeenCalled();
    expect(start).not.toHaveBeenCalled();
  });
});
