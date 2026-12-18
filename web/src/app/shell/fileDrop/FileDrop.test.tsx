/**
 * A file dragged from the computer can be dropped anywhere in the window. Rendered app, real drag events:
 * what a person sees over the window, and where the file ends up.
 */
import { act, createEvent, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import { setTranscriptsApi } from "../../../features/thread/composer/transcripts/transcriptDrop";
import { useDraftStore } from "../../../product/state/draftStore";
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
afterEach(() => {
  vi.restoreAllMocks();
});

const file = (name: string) => new File(["x"], name);

/** What the browser hands over while files are held: types and item kinds, and on the drop the files themselves. */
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

/** The screen can be seen a moment before the window is listening: React runs the effects after it paints. */
const settled = () => act(async () => {});

async function openThread(id = THREAD) {
  window.location.hash = `#/threads/${id}`;
  render(<App />);
  await screen.findByRole("textbox", { name: /^Message / });
  await settled();
  return useWorkspace.getState().threads[id]!.title;
}

async function openSkills() {
  window.location.hash = "#/skills";
  render(<App />);
  await screen.findByRole("heading", { level: 1, name: "Skills" });
  await settled();
}

describe("on a thread screen", () => {
  it("frames the window, names the thread and the count, and attaches the files to its message box", async () => {
    const upload = vi.spyOn(api, "uploadAttachment").mockImplementation(async (_thread, one) => ({ id: one.name, name: one.name }) as never);
    const title = await openThread();
    const data = held([file("error.log"), file("trace.txt")]);
    fireEvent.dragOver(document.body, { dataTransfer: data });
    expect(layer()).toHaveTextContent(`Attach to ${title}`);
    expect(layer()).toHaveTextContent("2 files");
    expect(data.dropEffect).toBe("copy");

    // Not prevented would mean the browser opens the file instead.
    expect(fireEvent.drop(document.body, { dataTransfer: data })).toBe(false);
    const list = await attachments();
    expect(within(list).getByText("error.log")).toBeInTheDocument();
    expect(within(list).getByText("trace.txt")).toBeInTheDocument();
    await waitFor(() => expect(upload).toHaveBeenCalledTimes(2));
    expect(upload.mock.calls[0]?.[0]).toBe(THREAD);
    await gone();
  });

  it("attaches a transcript as a transcript, as the message box does", async () => {
    const read = vi.fn().mockResolvedValue({ id: "tr1", title: "Redirect loop on logout", message_count: 214 });
    setTranscriptsApi({ read });
    const upload = vi.spyOn(api, "uploadAttachment").mockResolvedValue({ id: "a1", name: "error.log" } as never);
    await openThread();
    fireEvent.drop(document.body, { dataTransfer: held([file("loop.orbyn.json")]) });
    expect(await screen.findByText("Redirect loop on logout")).toBeInTheDocument();
    expect(read).toHaveBeenCalledTimes(1);
    expect(upload).not.toHaveBeenCalled();
  });
});

describe("on a screen with no thread", () => {
  it("starts a new thread draft with the file attached", async () => {
    const upload = vi.spyOn(api, "uploadAttachment");
    await openSkills();
    const data = held([file("brief.pdf")]);
    fireEvent.dragOver(document.body, { dataTransfer: data });
    expect(layer()).toHaveTextContent("Start a new thread");
    expect(layer()).toHaveTextContent("1 file");
    fireEvent.drop(document.body, { dataTransfer: data });
    await waitFor(() => expect(window.location.hash).toBe("#/new"));
    expect(within(await attachments()).getByText("brief.pdf")).toBeInTheDocument();
    expect(upload).not.toHaveBeenCalled();
  });

  it("stays on the draft at home and adds to what is already attached", async () => {
    render(<App />);
    await screen.findByRole("textbox", { name: "Message" });
    await settled();
    fireEvent.drop(document.body, { dataTransfer: held([file("one.txt")]) });
    fireEvent.drop(document.body, { dataTransfer: held([file("two.txt")]) });
    const list = await attachments();
    expect(within(list).getByText("one.txt")).toBeInTheDocument();
    expect(within(list).getByText("two.txt")).toBeInTheDocument();
    expect(window.location.hash).toBe("");
  });
});

describe("over a target that already takes files", () => {
  it("hands the message box its own drag and drop, attaching once", async () => {
    const upload = vi.spyOn(api, "uploadAttachment").mockResolvedValue({ id: "a1", name: "error.log" } as never);
    await openThread();
    const box = document.querySelector<HTMLElement>(".composer-box")!;
    const data = held([file("error.log")]);
    fireEvent.dragOver(document.body, { dataTransfer: data });
    expect(layer()).not.toBeNull();
    fireEvent.dragOver(box, { dataTransfer: data });
    expect(layer()).toBeNull();
    fireEvent.drop(box, { dataTransfer: data });
    await gone();
    await waitFor(() => expect(upload).toHaveBeenCalledTimes(1));
    expect(within(await attachments()).getAllByText("error.log")).toHaveLength(1);
  });

  it("leaves a sidebar thread row's drop to that row", async () => {
    vi.spyOn(api, "uploadAttachment").mockResolvedValue({ id: "a1", name: "error.log" } as never);
    await openSkills();
    const row = await waitFor(() => {
      const found = document.querySelector<HTMLElement>(`[data-thread-item="${THREAD}"]`);
      expect(found).not.toBeNull();
      return found!;
    });
    const data = held([file("error.log")]);
    fireEvent.dragOver(document.body, { dataTransfer: data });
    fireEvent.dragOver(row, { dataTransfer: data });
    expect(layer()).toBeNull();
    fireEvent.drop(row, { dataTransfer: data });
    await waitFor(() => expect(window.location.hash).toBe(`#/threads/${THREAD}`));
    expect(within(await attachments()).getByText("error.log")).toBeInTheDocument();
    expect(useDraftStore.getState().files).toEqual([]);
  });

  it("drops its frame over a project row that takes a transcript", async () => {
    await openSkills();
    const row = await waitFor(() => {
      const found = document.querySelector<HTMLElement>(".folder-head");
      expect(found).not.toBeNull();
      return found!;
    });
    const data = held([file("loop.orbyn.json")]);
    fireEvent.dragOver(document.body, { dataTransfer: data });
    expect(layer()).not.toBeNull();
    // The row keeps the event to itself, so the window only learns from not hearing of it.
    fireEvent.dragOver(row, { dataTransfer: data });
    await waitFor(() => expect(layer()).toBeNull());
  });
});

describe("drags that must not attach", () => {
  it("never frames a drag that carries no files, or one started inside the page", async () => {
    await openSkills();
    fireEvent.dragOver(document.body, { dataTransfer: { types: ["application/x-orbyn-file"], files: [] } });
    expect(document.querySelector(".file-drop")).toBeNull();

    // A picture dragged from the page says "Files" too.
    const picture = document.body.appendChild(document.createElement("img"));
    fireEvent.dragStart(picture);
    const data = held([file("picture.png")]);
    expect(fireEvent.dragOver(document.body, { dataTransfer: data })).toBe(false);
    expect(document.querySelector(".file-drop")).toBeNull();
    fireEvent.drop(document.body, { dataTransfer: data });
    expect(useDraftStore.getState().files).toEqual([]);
    fireEvent.dragEnd(picture);
    fireEvent.dragOver(document.body, { dataTransfer: data });
    expect(layer()).not.toBeNull();
    picture.remove();
  });

  it("refuses a folder with a short message and attaches nothing from it", async () => {
    await openSkills();
    fireEvent.drop(document.body, { dataTransfer: held([], ["src"]) });
    expect(await screen.findByText("Folders can’t be attached.")).toBeInTheDocument();
    expect(useDraftStore.getState().files).toEqual([]);
    expect(window.location.hash).toBe("#/skills");
  });

  it("attaches the files dropped beside a folder", async () => {
    await openSkills();
    fireEvent.drop(document.body, { dataTransfer: held([file("notes.md")], ["src"]) });
    expect(await screen.findByText("Folders can’t be attached.")).toBeInTheDocument();
    expect(useDraftStore.getState().files.map((one) => one.name)).toEqual(["notes.md"]);
  });

  it("is ignored while a dialog is open, without letting the browser open the file", async () => {
    await openSkills();
    act(() => useUi.getState().setPalette("search"));
    await screen.findByRole("dialog");
    const data = held([file("error.log")]);
    expect(fireEvent.dragOver(document.body, { dataTransfer: data })).toBe(false);
    expect(data.dropEffect).toBe("none");
    expect(document.querySelector(".file-drop")).toBeNull();
    expect(fireEvent.drop(document.body, { dataTransfer: data })).toBe(false);
    expect(useDraftStore.getState().files).toEqual([]);
  });

  it.each(["side", "crew"] as const)("refuses a drop on a %s record with no message box", (relation) => {
    const threads = useWorkspace.getState().threads;
    const record = { id: "record-1", title: "Record", lifecycle: { relation, archived_at: null } } as Thread;
    useWorkspace.setState({ threads: { ...threads, [record.id]: record } });
    try {
      render(<FileDrop route={{ name: "thread", id: record.id }} draftShown={false} />);
      fireEvent.drop(document.body, { dataTransfer: held([file("error.log")]) });
      expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("This thread can’t take files.");
      expect(useDraftStore.getState().dropped).toEqual({});
    } finally {
      useWorkspace.setState({ threads });
    }
  });
});

describe("the frame does not stay behind", () => {
  it("goes when the drag leaves the window, but not when it moves between parts of it", async () => {
    await openSkills();
    fireEvent.dragOver(document.body, { dataTransfer: held([file("a.txt")]) });
    const inside = createEvent.dragLeave(document.body, { dataTransfer: held([]) });
    Object.defineProperty(inside, "relatedTarget", { value: document.querySelector("main") });
    fireEvent(document.body, inside);
    expect(layer()).not.toBeNull();
    fireEvent.dragLeave(document.body, { dataTransfer: held([]) });
    await gone();
  });

  it("goes on Escape", async () => {
    await openSkills();
    fireEvent.dragOver(document.body, { dataTransfer: held([file("a.txt")]) });
    fireEvent.keyDown(document.body, { key: "Escape" });
    await gone();
  });

  it("goes when the drag falls silent", async () => {
    await openSkills();
    fireEvent.dragOver(document.body, { dataTransfer: held([file("a.txt")]) });
    expect(layer()).not.toBeNull();
    await gone();
  });
});
