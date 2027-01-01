import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Toasts } from "../../../product/ui/Toasts";
import { PageView } from "./PageView";
import { PageBridge } from "./PageBridge";
import { FakePreviewSocket as FakeSocket, makePreviewTab } from "./tests/test-support";

const base = makePreviewTab();
const tabA = makePreviewTab({ id: "a", title: "Tab A", file_chooser: "one" });
const tabB = makePreviewTab({ id: "b", title: "Tab B", file_chooser: "one" });

let calls: { method: string; path: string; body: unknown; aborted: boolean }[] = [];

beforeEach(() => {
  calls = [];
  vi.stubGlobal("WebSocket", FakeSocket);
  vi.stubGlobal("fetch", async (path: string, init?: RequestInit) => {
    const method = init?.method ?? "GET";
    const body = typeof init?.body === "string" ? JSON.parse(init.body) : init?.body;
    calls.push({ method, path, body, aborted: Boolean(init?.signal?.aborted) });
    if (path.includes("/uploads")) return new Response(JSON.stringify({ id: "u1" }), { status: 201 });
    if (path.endsWith("/copy")) return new Response(JSON.stringify({ text: "from the page" }), { status: 200 });
    return new Response(null, { status: 204 });
  });
});

afterEach(() => {
  vi.restoreAllMocks();
});

it("shows nothing while the page asks for nothing", () => {
  const { container } = render(<PageBridge threadId="t" tab={base} onChanged={() => undefined} />);
  expect(container).toBeEmptyDOMElement();
});

it("uploads the chosen file and answers the page's chooser with it", async () => {
  const changed = vi.fn();
  render(<PageBridge threadId="t" tab={{ ...base, file_chooser: "one" }} onChanged={changed} />);
  expect(screen.getByRole("group", { name: "File chooser" })).toHaveTextContent("The page asks for a file.");
  const file = new File(["hello"], "note.txt", { type: "text/plain" });
  await userEvent.setup().upload(screen.getByLabelText("Files for the page"), file);
  await waitFor(() => expect(changed).toHaveBeenCalled());
  expect(calls.map((call) => `${call.method} ${call.path}`)).toEqual([
    "POST /api/threads/t/previews/p/uploads?name=note.txt",
    "POST /api/threads/t/previews/p/chooser",
  ]);
  expect(calls[1]?.body).toEqual({ files: ["u1"] });
});

it("cancels the chooser with no files", async () => {
  render(<PageBridge threadId="t" tab={{ ...base, file_chooser: "many" }} onChanged={() => undefined} />);
  await userEvent.setup().click(screen.getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(calls).toHaveLength(1));
  expect(calls[0]?.body).toEqual({ files: [] });
});

it("lists downloads and offers to save only finished ones", () => {
  const downloads = [
    { id: "a", name: "report.csv", bytes: 2048, state: "done" },
    { id: "b", name: "big.zip", bytes: 10, state: "downloading" },
  ];
  render(<PageBridge threadId="t" tab={{ ...base, downloads }} onChanged={() => undefined} />);
  const list = screen.getByRole("list", { name: "Downloads" });
  expect(list).toHaveTextContent("report.csv");
  expect(list).toHaveTextContent("2 KB");
  expect(list).toHaveTextContent("Downloading...");
  expect(screen.getAllByRole("button", { name: /^Save / })).toHaveLength(1);
  expect(screen.getByRole("button", { name: "Save report.csv" })).toBeEnabled();
});

it("SA-PAN-13: guards Save, Choose, and Cancel against duplicate in-flight actions", async () => {
  let resolveFetch!: (res: Response) => void;
  const fetchSpy = vi.fn(() => new Promise<Response>((resolve) => { resolveFetch = resolve; }));
  vi.stubGlobal("fetch", fetchSpy);
  vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:1");
  vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => undefined);
  const downloads = [{ id: "a", name: "report.csv", bytes: 2048, state: "done" }];
  render(<PageBridge threadId="t" tab={{ ...base, file_chooser: "one", downloads }} onChanged={() => undefined} />);

  const cancel = screen.getByRole("button", { name: "Cancel" });
  const choose = screen.getByRole("button", { name: "Choose file" });
  fireEvent.click(cancel);
  fireEvent.click(cancel);
  expect(cancel).toBeDisabled();
  expect(choose).toBeDisabled();
  await waitFor(() => expect(fetchSpy).toHaveBeenCalledTimes(1));
  await act(async () => { resolveFetch(new Response(null, { status: 204 })); });
  await waitFor(() => expect(cancel).toBeEnabled());

  const save = screen.getByRole("button", { name: "Save report.csv" });
  fireEvent.click(save);
  fireEvent.click(save);
  expect(save).toBeDisabled();
  await waitFor(() => expect(fetchSpy).toHaveBeenCalledTimes(2));
  await act(async () => { resolveFetch(new Response("a,b\n", { status: 200 })); });
  await waitFor(() => expect(save).toBeEnabled());
});

it("types pasted text into a held page, and copies its selection out", async () => {
  const written: string[] = [];
  vi.stubGlobal("navigator", { clipboard: { writeText: async (text: string) => void written.push(text) } });
  vi.stubGlobal("ClipboardItem", undefined);
  render(<PageView threadId="t" tab={base} />);
  act(() => FakeSocket.last?.onmessage?.({ data: "AAAA" }));
  const frame = await screen.findByRole("img", { name: /^Page at/ });
  fireEvent.paste(frame, { clipboardData: { getData: () => "pasted" } });
  fireEvent.keyDown(frame, { key: "c", metaKey: true });
  await waitFor(() => expect(written).toEqual(["from the page"]));
  expect(calls.map((call) => `${call.method} ${call.path}`)).toEqual([
    "POST /api/threads/t/previews/p/input",
    "POST /api/threads/t/previews/p/copy",
  ]);
  expect(calls[0]?.body).toEqual({ kind: "text", text: "pasted" });
});

it("leaves a watched page's clipboard alone", async () => {
  render(<PageView threadId="t" tab={{ ...base, control: "none" }} />);
  act(() => FakeSocket.last?.onmessage?.({ data: "AAAA" }));
  const frame = await screen.findByRole("img", { name: /^Page at/ });
  fireEvent.paste(frame, { clipboardData: { getData: () => "pasted" } });
  fireEvent.keyDown(frame, { key: "c", ctrlKey: true });
  expect(calls).toHaveLength(0);
});

it("drops a pending Tab A file selection if the tab switches to Tab B before change arrives", async () => {
  const clickedInputs: HTMLInputElement[] = [];
  vi.spyOn(HTMLInputElement.prototype, "click").mockImplementation(function (this: HTMLInputElement) {
    clickedInputs.push(this);
  });
  const changed = vi.fn();
  const view = render(<PageBridge threadId="t" tab={tabA} onChanged={changed} />);

  fireEvent.click(screen.getByRole("button", { name: "Choose file" }));
  const clickedInput = clickedInputs.at(-1) ?? null;
  expect(clickedInput).not.toBeNull();

  view.rerender(<PageBridge threadId="t" tab={tabB} onChanged={changed} />);
  const staleFile = new File(["secret-a"], "secret-a.txt", { type: "text/plain" });
  fireEvent.change(clickedInput!, { target: { files: [staleFile] } });

  // Switching back to Tab A must not replay the orphaned picker either.
  view.rerender(<PageBridge threadId="t" tab={tabA} onChanged={changed} />);
  fireEvent.change(clickedInput!, { target: { files: [staleFile] } });

  expect(calls).toHaveLength(0);
  expect(changed).not.toHaveBeenCalled();
  expect(clickedInput!.value).toBe("");

  // A fresh pick on the newly active Tab A still succeeds.
  const freshFile = new File(["fresh-a"], "fresh-a.txt", { type: "text/plain" });
  await userEvent.setup().upload(screen.getByLabelText("Files for the page"), freshFile);
  await waitFor(() => expect(changed).toHaveBeenCalledTimes(1));
  expect(calls.map((call) => `${call.method} ${call.path}`)).toEqual([
    "POST /api/threads/t/previews/a/uploads?name=fresh-a.txt",
    "POST /api/threads/t/previews/a/chooser",
  ]);
});

it("drops a pending Tab A file selection when Tab B has no chooser or after Cancel", async () => {
  const clickedInputs: HTMLInputElement[] = [];
  vi.spyOn(HTMLInputElement.prototype, "click").mockImplementation(function (this: HTMLInputElement) {
    clickedInputs.push(this);
  });
  const changed = vi.fn();
  const view = render(<PageBridge threadId="t" tab={tabA} onChanged={changed} />);

  fireEvent.click(screen.getByRole("button", { name: "Choose file" }));
  const inputBeforeCancel = clickedInputs.at(-1)!;

  // Cancel invalidates the input from before Cancel; a failed cancel keeps the UI open without replaying it.
  fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(calls).toHaveLength(1));
  expect(calls[0]).toMatchObject({ method: "POST", path: "/api/threads/t/previews/a/chooser", body: { files: [] } });

  const file = new File(["a"], "a.txt", { type: "text/plain" });
  fireEvent.change(inputBeforeCancel, { target: { files: [file] } });
  expect(calls).toHaveLength(1);

  // Opening again and switching to a tab with no chooser also drops the selection.
  fireEvent.click(screen.getByRole("button", { name: "Choose file" }));
  const inputBeforeLeave = clickedInputs.at(-1)!;
  view.rerender(<PageBridge threadId="t" tab={makePreviewTab({ id: "b" })} onChanged={changed} />);
  fireEvent.change(inputBeforeLeave, { target: { files: [file] } });
  expect(calls).toHaveLength(1);
  expect(changed).toHaveBeenCalledTimes(1);
});

it("aborts an in-flight upload on tab switch so stale resolution never answers Tab B or Tab A", async () => {
  let resolveUpload!: (res: Response) => void;
  let capturedSignal: AbortSignal | undefined;
  const dispatched: { method: string; path: string }[] = [];
  vi.stubGlobal("fetch", (path: string, init?: RequestInit) => {
    const method = init?.method ?? "GET";
    dispatched.push({ method, path });
    if (path.includes("/uploads")) {
      capturedSignal = init?.signal ?? undefined;
      return new Promise<Response>((resolve) => { resolveUpload = resolve; });
    }
    return Promise.resolve(new Response(null, { status: 204 }));
  });

  const changed = vi.fn();
  const view = render(<><PageBridge threadId="t" tab={{ ...tabA, file_chooser: "many" }} onChanged={changed} /><Toasts /></>);
  const files = [
    new File(["one"], "one.txt", { type: "text/plain" }),
    new File(["two"], "two.txt", { type: "text/plain" }),
  ];
  fireEvent.change(screen.getByLabelText("Files for the page"), { target: { files } });
  await waitFor(() => expect(dispatched).toHaveLength(1));
  expect(capturedSignal?.aborted).toBe(false);

  view.rerender(<><PageBridge threadId="t" tab={tabB} onChanged={changed} /><Toasts /></>);
  expect(capturedSignal?.aborted).toBe(true);
  expect(screen.getByRole("button", { name: "Choose file" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Cancel" })).toBeEnabled();

  await act(async () => {
    resolveUpload(new Response(JSON.stringify({ id: "u1" }), { status: 201 }));
    await Promise.resolve();
  });

  expect(dispatched).toEqual([{ method: "POST", path: "/api/threads/t/previews/a/uploads?name=one.txt" }]);
  expect(changed).not.toHaveBeenCalled();
  expect(screen.queryByText(/Couldn't give the page that file/)).toBeNull();
});

it("ignores a stale async Cancel resolution after switching to Tab B", async () => {
  let resolveCancel!: (res: Response) => void;
  const dispatched: { method: string; path: string }[] = [];
  vi.stubGlobal("fetch", (path: string, init?: RequestInit) => {
    dispatched.push({ method: init?.method ?? "GET", path });
    return new Promise<Response>((resolve) => { resolveCancel = resolve; });
  });

  const changed = vi.fn();
  const view = render(<PageBridge threadId="t" tab={tabA} onChanged={changed} />);
  fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(dispatched).toHaveLength(1));

  view.rerender(<PageBridge threadId="t" tab={tabB} onChanged={changed} />);
  expect(screen.getByRole("button", { name: "Choose file" })).toBeEnabled();

  await act(async () => {
    resolveCancel(new Response(null, { status: 204 }));
    await Promise.resolve();
  });

  expect(dispatched).toEqual([{ method: "POST", path: "/api/threads/t/previews/a/chooser" }]);
  expect(changed).not.toHaveBeenCalled();
});
