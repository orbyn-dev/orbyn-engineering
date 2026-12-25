import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { DirectComposer } from "../DirectComposer";
import { DIRECT_DRAFT_STORE_KEY, clearDirectStoreForTest, getDirectDraft, reloadDirectStoreForTest, setDirectDraft } from "../directStore";

const scope = "p1|lead|direct|U2|w2|a2";
const row = {
  id: "m1", thread_id: "lead", project_id: "p1", bot_id: "U2", client_message_id: "c1",
  action: "queue", status: "queued", attachments: [], queued_text: "Original", task_id: "t1",
  created_at: "2026-12-16T10:00:00Z", updated_at: "2026-12-16T10:00:00Z",
};
function serve(patch?: Promise<Response>) {
  vi.stubGlobal("fetch", vi.fn(async (_url: string, init?: RequestInit) =>
    init?.method === "PATCH" ? patch : Response.json({ thread_id: "lead", bot_id: "U2", messages: [row] })));
}
function composer(attempt = "a2", retired = false) {
  return <DirectComposer projectId="p1" threadId="lead" botId="U2" botName="U2" botState={retired ? "retired" : "dormant"}
    hasSession workerThreadId="w2" attemptId={attempt} attachmentCapability={null} />;
}
async function edit() {
  fireEvent.click(await screen.findByRole("button", { name: /^Edit queued message:/ }));
  return screen.getByLabelText("Edit queued message to U2");
}
afterEach(() => {
  vi.unstubAllGlobals();
  clearDirectStoreForTest();
});

it("never assigns legacy text or another attempt's edit to the active queue row", async () => {
  serve();
  window.localStorage.setItem(DIRECT_DRAFT_STORE_KEY, JSON.stringify({ v: 1, d: {}, f: {}, e: { m1: "Legacy" } }));
  reloadDirectStoreForTest();
  const view = render(composer());
  const editor = await edit();
  expect(editor).toHaveValue("Original");
  fireEvent.change(editor, { target: { value: "Attempt two" } });
  view.rerender(composer("a3"));
  expect(editor).not.toBeInTheDocument();
  expect(await edit()).toHaveValue("Original");
  view.unmount();
  reloadDirectStoreForTest();
  const next = render(composer("a3"));
  expect(await edit()).toHaveValue("Original");
  next.rerender(composer());
  expect(await edit()).toHaveValue("Attempt two");
  const persisted = JSON.parse(window.localStorage.getItem(DIRECT_DRAFT_STORE_KEY) ?? "{}") as { e?: Record<string, unknown> };
  expect(persisted.e?.m1).toBe("Legacy");
});

it.each([200, 409])("ignores a late %s after a newer edit, even when text changes back", async (status) => {
  let resolve!: (response: Response) => void;
  serve(new Promise((done) => { resolve = done; }));
  const first = render(composer());
  fireEvent.change(await edit(), { target: { value: "Pending" } });
  fireEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(fetch).toHaveBeenCalledWith(expect.stringContaining("/messages/m1"), expect.objectContaining({ method: "PATCH" })));
  first.unmount();
  const second = render(composer());
  const editor = await edit();
  fireEvent.change(editor, { target: { value: "Newer" } });
  fireEvent.change(editor, { target: { value: "Pending" } });
  await act(async () => {
    resolve(Response.json(status === 200 ? { message: row } : { code: "task_busy", message: "Taken" }, { status }));
  });
  second.unmount();
  reloadDirectStoreForTest();
  render(composer());
  expect(await edit()).toHaveValue("Pending");
  expect(getDirectDraft(scope)).toBe("");
});

it("keeps a removed row's edit readable on a retired bot until explicitly dismissed", async () => {
  serve();
  setDirectDraft(scope, "Keep this draft");
  const view = render(composer());
  fireEvent.change(await edit(), { target: { value: "Unsent" } });
  view.unmount();
  reloadDirectStoreForTest();
  vi.stubGlobal("fetch", async () => Response.json({ thread_id: "lead", bot_id: "U2", messages: [] }));
  const retired = render(composer("a2", true));
  fireEvent.click(await screen.findByText("Message locked. View your unsent edit."));
  expect(screen.getByRole("textbox", { name: "Unsent bot edit" })).toHaveValue("Unsent");
  fireEvent.click(screen.getByRole("button", { name: "Dismiss edit" }));
  retired.unmount();
  reloadDirectStoreForTest();
  render(composer("a2", true));
  expect(screen.queryByText("Message locked. View your unsent edit.")).toBeNull();
  expect(getDirectDraft(scope)).toBe("Keep this draft");
});

it("keeps a locked recovery separate even when stale delivery data offers another edit", async () => {
  serve(Promise.resolve(Response.json({ code: "not_found", message: "Removed" }, { status: 404 })));
  setDirectDraft(scope, "Existing");
  const first = render(composer());
  fireEvent.change(await edit(), { target: { value: "Earlier" } });
  fireEvent.click(screen.getByRole("button", { name: "Save" }));
  await screen.findByText("Message locked. View your unsent edit.");
  fireEvent.change(await edit(), { target: { value: "Later" } });
  first.unmount();
  reloadDirectStoreForTest();
  render(composer());
  expect(await edit()).toHaveValue("Later");
  fireEvent.click(screen.getByText("Message locked. View your unsent edit."));
  expect(screen.getByRole("textbox", { name: "Unsent bot edit" })).toHaveValue("Earlier");
  fireEvent.click(screen.getByRole("button", { name: "Dismiss edit" }));
  expect(screen.getByLabelText("Edit queued message to U2")).toHaveValue("Later");
  expect(getDirectDraft(scope)).toBe("Existing");
});

it.each(["pickup", "pending Save"])("shows the restored draft on retirement after %s and reload", async (reason) => {
  let release!: (response: Response) => void;
  serve(new Promise((done) => { release = done; }));
  const view = render(composer());
  fireEvent.change(await edit(), { target: { value: "Recover me" } });
  if (reason === "pending Save") {
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(fetch).toHaveBeenCalledWith(expect.stringContaining("/messages/m1"), expect.objectContaining({ method: "PATCH" })));
  }
  vi.stubGlobal("fetch", async () => Response.json({ thread_id: "lead", bot_id: "U2", messages: [] }));
  view.rerender(composer("a2", true));
  if (reason === "pending Save") release(Response.json({ code: "task_busy", message: "Taken" }, { status: 409 }));
  await waitFor(() => expect(getDirectDraft(scope)).toBe("Recover me"));
  for (const reload of [false, true]) {
    if (reload) {
      view.unmount();
      reloadDirectStoreForTest();
      render(composer("a2", true));
    }
    fireEvent.click(screen.getByText("View unsent bot draft"));
    const restored = screen.getByLabelText("Unsent bot draft");
    expect(restored).toHaveTextContent("Recover me");
    expect(screen.queryByRole("textbox")).toBeNull();
  }
});

it("rejects unsupported edits visibly and restores the last valid text on pickup", async () => {
  serve();
  const view = render(composer());
  const editor = await edit();
  fireEvent.change(editor, { target: { value: "Recoverable" } });
  for (const value of ["a".repeat(100001), "Control\u0001"]) {
    fireEvent.change(editor, { target: { value } });
    expect(screen.getByRole("alert")).toHaveTextContent("Edit not applied");
    expect(editor).toHaveValue("Recoverable");
  }
  vi.stubGlobal("fetch", async () => Response.json({ thread_id: "lead", bot_id: "U2", messages: [] }));
  view.rerender(composer("a2", true));
  await waitFor(() => expect(getDirectDraft(scope)).toBe("Recoverable"));
});
