import { act, createEvent, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import { useIdeMode } from "../../../features/ide";
import { setTranscriptsApi } from "../../../features/thread/composer/transcripts/transcriptDrop";
import { DRAFT_KEY, useDraftStore } from "../../../product/state/draftStore";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import type { Thread } from "../../../api/types";
import "../../routeScreens.test-support";
import { App } from "../../App";
import { FileDrop } from "./FileDrop";

const THREAD = "t-done";

beforeEach(() => {
  installMockFetch();
  useUi.setState({ projectFolders: true });
  useUi.getState().setPrefs({ welcomeDone: true });
  useDraftStore.setState({ files: [], snapShots: [], dropped: {}, launch: null, missingAttachments: false });
});
afterEach(() => { vi.restoreAllMocks(); });

const file = (name: string) => new File(["x"], name);

function held(files: File[], folders: string[] = []) {
  const items = [
    ...files.map((one) => ({ kind: "file", type: one.type, getAsFile: () => one, webkitGetAsEntry: () => ({ isDirectory: false }) })),
    ...folders.map((name) => ({ kind: "file", type: "", getAsFile: () => file(name), webkitGetAsEntry: () => ({ isDirectory: true }) })),
  ];
  return { types: ["Files"], items, files: [...files, ...folders.map(file)], getData: () => "", dropEffect: "none" };
}

const layer = () => document.querySelector<HTMLElement>(".file-drop:not([data-closing])");
const gone = () => waitFor(() => expect(document.querySelector(".file-drop")).toBeNull());
const attachments = () => screen.findByRole("list", { name: "Attachments" });
const over = (dataTransfer: ReturnType<typeof held>, target: Element = document.body) => fireEvent.dragOver(target, { dataTransfer });
const drop = (dataTransfer: ReturnType<typeof held>, target: Element = document.body) => fireEvent.drop(target, { dataTransfer });
const mockUpload = () => vi.spyOn(api, "uploadAttachment").mockImplementation(async (_, one) => ({ id: one.name, name: one.name }) as never);

async function expectFiles(...names: string[]) {
  const list = within(await attachments());
  for (const name of names) expect(list.getByText(name)).toBeInTheDocument();
}

const settled = () => act(async () => {});

async function openThread() {
  window.location.hash = `#/threads/${THREAD}`;
  render(<App />);
  await screen.findByRole("textbox", { name: /^Message / });
  await settled();
  return useWorkspace.getState().threads[THREAD]!.title;
}

async function openSkills() {
  window.location.hash = "#/skills";
  render(<App />);
  await screen.findByRole("heading", { level: 1, name: "Skills" });
  await settled();
}

describe("window drop ownership", () => {
  it.each(["desktop", "code"])("leaves %s drops to the native or IDE handler", async (owner) => {
    await openThread();
    const upload = vi.spyOn(api, "uploadAttachment");
    const previous = useIdeMode.getState();
    try {
      if (owner === "desktop") {
        vi.stubGlobal("__TAURI_INTERNALS__", { invoke: vi.fn().mockResolvedValue(null) });
        act(() => useUi.setState((state) => ({ sidebarCollapsed: !state.sidebarCollapsed })));
      } else {
        act(() => useIdeMode.setState({ localMode: "ide", status: null }));
      }
      const data = held([file("notes.md")], ["src"]);
      over(data);
      expect(layer()).toBeNull();
      drop(data);
      expect(useDraftStore.getState().dropped).toEqual({});
      expect(useDraftStore.getState().files).toEqual([]);
      expect(upload).not.toHaveBeenCalled();
    } finally {
      vi.unstubAllGlobals();
      act(() => useIdeMode.setState(previous, true));
    }
  });
});

describe("on a thread screen", () => {
  it("frames the window, names the thread and the count, and attaches the files to its message box", async () => {
    const upload = mockUpload();
    const title = await openThread();
    const data = held([file("error.log"), file("trace.txt")]);
    over(data);
    expect(layer()).toHaveTextContent(`Attach to ${title}`);
    expect(layer()).toHaveTextContent("2 files");
    expect(data.dropEffect).toBe("copy");

    expect(drop(data)).toBe(false);
    await expectFiles("error.log", "trace.txt");
    await waitFor(() => expect(upload).toHaveBeenCalledTimes(2));
    expect(upload.mock.calls[0]?.[0]).toBe(THREAD);
    await gone();
  });

  it("attaches a transcript as a transcript, as the message box does", async () => {
    const read = vi.fn().mockResolvedValue({ id: "tr1", title: "Redirect loop on logout", message_count: 214 });
    setTranscriptsApi({ read });
    const upload = mockUpload();
    await openThread();
    drop(held([file("loop.orbyn.json")]));
    expect(await screen.findByText("Redirect loop on logout")).toBeInTheDocument();
    expect(read).toHaveBeenCalledTimes(1);
    expect(upload).not.toHaveBeenCalled();
  });
});

describe("on a screen with no thread", () => {
  it.each(["", "unfinished"])("resolves the project before attaching to a draft containing '%s'", (text) => {
    useDraftStore.setState({ reuseWorktree: "old-worktree" });
    useUi.setState({ draftProject: "A", drafts: { [DRAFT_KEY]: text } });
    render(<FileDrop route={{ name: "project", projectId: "B" }} draftShown={false} />);
    drop(held([file("B.txt")]));
    expect(useDraftStore.getState().reuseWorktree).toBe(text ? "old-worktree" : null);
    expect(useUi.getState().draftProject).toBe(text ? "A" : "B");
    expect(useDraftStore.getState().files.map((item) => item.name)).toEqual(text ? [] : ["B.txt"]);
    expect(useUi.getState().drafts[DRAFT_KEY]).toBe(text);
  });

  it("starts a new thread draft with the file attached", async () => {
    const upload = vi.spyOn(api, "uploadAttachment");
    await openSkills();
    const data = held([file("brief.pdf")]);
    over(data);
    expect(layer()).toHaveTextContent("Start a new thread");
    expect(layer()).toHaveTextContent("1 file");
    drop(data);
    await waitFor(() => expect(window.location.hash).toBe("#/new"));
    await expectFiles("brief.pdf");
    expect(upload).not.toHaveBeenCalled();
  });

  it("stays on the draft at home and adds to what is already attached", async () => {
    render(<App />);
    await screen.findByRole("textbox", { name: "Message" });
    await settled();
    drop(held([file("one.txt")]));
    drop(held([file("two.txt")]));
    await expectFiles("one.txt", "two.txt");
    expect(window.location.hash).toBe("");
  });
});

it.each([
  ["composer", ".composer-box", "error.log"],
  ["sidebar", `[data-thread-item="${THREAD}"]`, "error.log"],
  ["project", ".folder-head", "loop.orbyn.json"],
])("leaves the drop to the %s target", async (target, selector, name) => {
  const upload = mockUpload();
  if (target === "composer") await openThread();
  else await openSkills();
  const row = await waitFor(() => {
    const element = document.querySelector<HTMLElement>(selector);
    expect(element).not.toBeNull();
    return element!;
  });
  const data = held([file(name)]);
  over(data);
  expect(layer()).not.toBeNull();
  over(data, row);
  await waitFor(() => expect(layer()).toBeNull());
  if (target === "project") return;
  drop(data, row);
  await gone();
  await waitFor(() => expect(upload).toHaveBeenCalledTimes(1));
  await waitFor(() => expect(window.location.hash).toBe(`#/threads/${THREAD}`));
  expect(within(await attachments()).getAllByText(name)).toHaveLength(1);
  expect(useDraftStore.getState().files).toEqual([]);
});

describe("drags that must not attach", () => {
  it("never frames a drag that carries no files, or one started inside the page", async () => {
    await openSkills();
    fireEvent.dragOver(document.body, { dataTransfer: { types: ["application/x-orbyn-file"], files: [] } });
    expect(document.querySelector(".file-drop")).toBeNull();

    const picture = document.body.appendChild(document.createElement("img"));
    fireEvent.dragStart(picture);
    const data = held([file("picture.png")]);
    expect(over(data)).toBe(false);
    expect(document.querySelector(".file-drop")).toBeNull();
    drop(data);
    expect(useDraftStore.getState().files).toEqual([]);
    fireEvent.dragEnd(picture);
    over(data);
    expect(layer()).not.toBeNull();
    picture.remove();
  });

  it.each([[], ["notes.md"]].map((names) => ({ names })))("refuses a folder while preserving $names", async ({ names }) => {
    await openSkills();
    drop(held(names.map(file), ["src"]));
    expect(await screen.findByText("Folders can’t be attached.")).toBeInTheDocument();
    expect(useDraftStore.getState().files.map((one) => one.name)).toEqual(names);
    if (!names.length) expect(window.location.hash).toBe("#/skills");
  });

  it("ignores a modal retained in a hidden workspace", () => {
    render(<><div hidden><div aria-modal="true" /></div><FileDrop route={{ name: "home" }} draftShown /></>);
    drop(held([file("note.txt")]));
    expect(useDraftStore.getState().files).toHaveLength(1);
  });

  it("is ignored while a dialog is open, without letting the browser open the file", async () => {
    await openSkills();
    act(() => useUi.getState().setPalette("search"));
    await screen.findByRole("dialog");
    const data = held([file("error.log")]);
    expect(over(data)).toBe(false);
    expect(data.dropEffect).toBe("none");
    expect(document.querySelector(".file-drop")).toBeNull();
    expect(drop(data)).toBe(false);
    expect(useDraftStore.getState().files).toEqual([]);
  });

  it.each(["side", "crew", "loading"] as const)("refuses a drop on a %s record with no message box", (relation) => {
    const threads = useWorkspace.getState().threads;
    const record = { id: "record-1", title: "Record", lifecycle: { relation, archived_at: null } } as Thread;
    if (relation !== "loading") useWorkspace.setState({ threads: { ...threads, [record.id]: record } });
    try {
      render(<FileDrop route={{ name: "thread", id: record.id }} draftShown={false} />);
      drop(held([file("error.log")]));
      expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("This thread can’t take files.");
      expect(useDraftStore.getState().dropped).toEqual({});
    } finally {
      useWorkspace.setState({ threads });
    }
  });
});

it.each(["leave", "escape", "silence"])("clears the frame on %s", async (reason) => {
  await openSkills();
  over(held([file("a.txt")]));
  expect(layer()).not.toBeNull();
  if (reason === "leave") {
    const inside = createEvent.dragLeave(document.body, { dataTransfer: held([]) });
    Object.defineProperty(inside, "relatedTarget", { value: document.querySelector("main") });
    fireEvent(document.body, inside);
    expect(layer()).not.toBeNull();
    fireEvent.dragLeave(document.body, { dataTransfer: held([]) });
  }
  if (reason === "escape") fireEvent.keyDown(document.body, { key: "Escape" });
  await gone();
});

describe("native chat drops", () => {
  afterEach(() => vi.unstubAllGlobals());
  const sendDrop = () => fireEvent(window, new CustomEvent("orbyn:native-file-drop", {
    detail: { paths: ["/private/ignored"], dropId: "issued" },
  }));
  const drag = (count: number) => fireEvent(window, new CustomEvent("orbyn:chat-drag", { detail: { count } }));
  const image = [{ name: "sample.PNG", data: "eA==" }];
  const desktop = (invoke: ReturnType<typeof vi.fn>) => {
    vi.stubGlobal("__TAURI_INTERNALS__", { invoke });
    act(() => useUi.setState((state) => ({ sidebarCollapsed: !state.sidebarCollapsed })));
  };

  it("uses the native grant once and sends only the decoded file to the current composer", async () => {
    const upload = mockUpload();
    await openThread();
    const invoke = vi.fn(async (name: string) => name === "take_chat_drop" ? image : null);
    desktop(invoke);
    drag(1);
    expect(layer()).toHaveTextContent("1 file");
    drag(0);
    await gone();
    sendDrop();
    await expectFiles("sample.PNG");
    expect(invoke.mock.calls.filter(([name]) => name === "take_chat_drop")).toEqual([["take_chat_drop", { dropId: "issued" }]]);
    expect(upload).toHaveBeenCalledTimes(1);
    expect(upload.mock.calls[0]?.[1]).toMatchObject({ type: "image/png", size: 1 });
  });

  it.each([["folder", "Folders can’t be attached."], ["too_large", "Drop up to 16 MB of files at a time."]])(
    "keeps the draft unchanged for %s", async (reason, message) => {
      const push = vi.spyOn(useUi.getState(), "pushToast");
      vi.stubGlobal("__TAURI_INTERNALS__", { invoke: vi.fn().mockRejectedValue(reason) });
      render(<><div data-chat-drop="solo" /><FileDrop route={{ name: "home" }} draftShown desktop /></>);
      sendDrop();
      await waitFor(() => expect(push).toHaveBeenCalledWith(message, "failed"));
      expect(useDraftStore.getState().files).toEqual([]);
    },
  );

  it("ignores path-only events, dialogs and side chats, and rechecks the destination after reading", async () => {
    let finish!: (value: typeof image) => void;
    const invoke = vi.fn(() => new Promise<typeof image>((resolve) => { finish = resolve; }));
    vi.stubGlobal("__TAURI_INTERNALS__", { invoke });
    const view = (mode: string, modal = false, side = false) => <>
      <div data-chat-drop={mode} />
      {modal && <dialog open />}
      {side && <div data-side-chat />}
      <FileDrop route={{ name: "new", projectId: null }} draftShown desktop />
    </>;
    const { rerender } = render(view("solo", true));
    sendDrop();
    rerender(view("solo", false, true));
    sendDrop();
    rerender(view("solo"));
    fireEvent(window, new CustomEvent("orbyn:native-file-drop", { detail: { paths: ["/private/ignored"] } }));
    expect(invoke).not.toHaveBeenCalled();
    for (const changed of [view("team"), view("solo", false, true)]) {
      rerender(view("solo"));
      sendDrop();
      rerender(changed);
      await act(async () => finish(image));
      expect(useDraftStore.getState().files).toEqual([]);
    }
    rerender(view("team"));
    invoke.mockResolvedValueOnce(image);
    sendDrop();
    await waitFor(() => expect(useDraftStore.getState().files[0]?.name).toBe("sample.PNG"));
  });
});
