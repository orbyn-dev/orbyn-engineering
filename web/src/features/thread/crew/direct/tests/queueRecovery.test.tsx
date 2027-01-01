import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { DirectComposer } from "../DirectComposer";
import {
  DIRECT_DRAFT_STORE_KEY,
  clearDirectStoreForTest,
  getDirectDraft,
  reloadDirectStoreForTest,
  setDirectDraft,
  settleEdit,
  writeEdit,
  type ScopedEdit,
} from "../directStore";

const scope = "p1|lead|direct|U2|w2|a2";
const row = {
  id: "m1", thread_id: "lead", project_id: "p1", bot_id: "U2", client_message_id: "c1",
  action: "queue", status: "queued", attachments: [], queued_text: "Original", task_id: "t1",
  created_at: "2026-12-16T10:00:00Z", updated_at: "2026-12-16T10:00:00Z",
};
const row2 = {
  id: "m2", thread_id: "lead", project_id: "p1", bot_id: "U2", client_message_id: "c2",
  action: "queue", status: "queued", attachments: [], queued_text: "Second original", task_id: "t2",
  created_at: "2026-12-16T10:01:00Z", updated_at: "2026-12-16T10:01:00Z",
};
function serve(patch?: Promise<Response> | (() => Promise<Response> | Response), messages = [row]) {
  vi.stubGlobal("fetch", vi.fn(async (_url: string, init?: RequestInit) =>
    init?.method === "PATCH"
      ? (typeof patch === "function" ? patch() : patch)
      : Response.json({ thread_id: "lead", bot_id: "U2", messages })));
}
function composer(attempt = "a2", retired = false) {
  return <DirectComposer projectId="p1" threadId="lead" botId="U2" botName="U2" botState={retired ? "retired" : "dormant"}
    hasSession workerThreadId="w2" attemptId={attempt} attachmentCapability={null} />;
}
async function edit(excerpt?: string) {
  const name = excerpt ? new RegExp(`^Edit queued message: ${excerpt}$`) : /^Edit queued message:/;
  fireEvent.click(await screen.findByRole("button", { name }));
  return screen.getByLabelText("Edit queued message to U2");
}
function persistedEdits(): Record<string, ScopedEdit> {
  const raw = JSON.parse(window.localStorage.getItem(DIRECT_DRAFT_STORE_KEY) ?? "{}") as { e?: Record<string, ScopedEdit> };
  return raw.e ?? {};
}
async function confirmPermanentDiscard() {
  const dialog = screen.getByRole("dialog", { name: "Discard saved edit?" });
  fireEvent.click(within(dialog).getByRole("button", { name: "Discard permanently" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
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

it("keeps a removed row's edit readable on a retired bot until explicitly discarded", async () => {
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
  fireEvent.click(screen.getByRole("button", { name: "Discard saved edit" }));
  const dialog = screen.getByRole("dialog", { name: "Discard saved edit?" });
  expect(dialog).toHaveTextContent("permanently deletes the only saved copy");
  expect(within(dialog).getByLabelText("Saved edit to discard")).toHaveTextContent("Unsent");
  expect(within(dialog).getByRole("button", { name: "Cancel" })).toHaveFocus();
  await confirmPermanentDiscard();
  expect(screen.getByText("View unsent bot draft")).toHaveFocus();
  retired.unmount();
  reloadDirectStoreForTest();
  render(composer("a2", true));
  expect(screen.queryByText("Message locked. View your unsent edit.")).toBeNull();
  expect(getDirectDraft(scope)).toBe("Keep this draft");
});

it("keeps a locked recovery separate even when stale delivery data offers another edit", async () => {
  serve(() => Response.json({ code: "not_found", message: "Removed" }, { status: 404 }));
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
  fireEvent.click(screen.getByRole("button", { name: "Discard saved edit" }));
  await confirmPermanentDiscard();
  expect(screen.queryByText("Message locked. View your unsent edit.")).toBeNull();
  expect(screen.getByLabelText("Edit queued message to U2")).toHaveValue("Later");
  expect(getDirectDraft(scope)).toBe("Existing");
});

it("preserves a locked edit across reload when discard is cancelled via Cancel or Escape and restores focus", async () => {
  serve();
  setDirectDraft(scope, "Keep this draft");
  const view = render(composer());
  fireEvent.change(await edit(), { target: { value: "Keep me safe" } });
  view.unmount();
  reloadDirectStoreForTest();
  vi.stubGlobal("fetch", async () => Response.json({ thread_id: "lead", bot_id: "U2", messages: [] }));
  const retired = render(composer("a2", true));
  fireEvent.click(await screen.findByText("Message locked. View your unsent edit."));
  const trigger = screen.getByRole("button", { name: "Discard saved edit" });

  trigger.focus();
  fireEvent.click(trigger);
  let dialog = screen.getByRole("dialog", { name: "Discard saved edit?" });
  expect(within(dialog).getByRole("button", { name: "Cancel" })).toHaveFocus();
  fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(trigger).toHaveFocus();
  expect(screen.getByRole("textbox", { name: "Unsent bot edit" })).toHaveValue("Keep me safe");

  // Reopening after cancellation still offers recovery and Escape closes back to the trigger.
  fireEvent.click(trigger);
  dialog = screen.getByRole("dialog", { name: "Discard saved edit?" });
  fireEvent(dialog, new Event("cancel", { cancelable: true }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(trigger).toHaveFocus();
  expect(screen.getByRole("textbox", { name: "Unsent bot edit" })).toHaveValue("Keep me safe");

  retired.unmount();
  reloadDirectStoreForTest();
  render(composer("a2", true));
  fireEvent.click(await screen.findByText("Message locked. View your unsent edit."));
  expect(screen.getByRole("textbox", { name: "Unsent bot edit" })).toHaveValue("Keep me safe");
  expect(getDirectDraft(scope)).toBe("Keep this draft");
});

it.each([
  { index: 1, target: "First locked edit", kept: "Second locked edit" },
  { index: 2, target: "Second locked edit", kept: "First locked edit" },
])("removes only locked edit $index of 2 when two locked edits exist and keeps $kept intact", async ({ index, target, kept }) => {
  serve(() => Response.json({ code: "not_found", message: "Removed" }, { status: 404 }), [row, row2]);
  setDirectDraft(scope, "Newer draft");
  const view = render(composer());

  fireEvent.change(await edit("Original"), { target: { value: "First locked edit" } });
  fireEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.getAllByText("Message locked. View your unsent edit.")).toHaveLength(1));

  fireEvent.change(await edit("Second original"), { target: { value: "Second locked edit" } });
  fireEvent.click(screen.getByRole("button", { name: "Save" }));
  const summaries = await waitFor(() => {
    const items = screen.getAllByText("Message locked. View your unsent edit.");
    expect(items).toHaveLength(2);
    return items;
  });

  summaries.forEach((summary) => fireEvent.click(summary));
  expect(screen.getByRole("button", { name: "Discard saved edit 1 of 2: First locked edit" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Discard saved edit 2 of 2: Second locked edit" })).toBeInTheDocument();

  const trigger = screen.getByRole("button", { name: `Discard saved edit ${index} of 2: ${target}` });
  trigger.focus();
  fireEvent.click(trigger);
  const dialog = screen.getByRole("dialog", { name: "Discard saved edit?" });
  expect(dialog).toHaveTextContent(`Saved edit ${index} of 2:`);
  expect(within(dialog).getByLabelText("Saved edit to discard")).toHaveTextContent(target);
  await confirmPermanentDiscard();

  const remainingSummary = screen.getByText("Message locked. View your unsent edit.");
  expect(remainingSummary).toHaveFocus();
  expect(screen.getByRole("textbox", { name: "Unsent bot edit" })).toHaveValue(kept);
  expect(getDirectDraft(scope)).toBe("Newer draft");

  view.unmount();
  reloadDirectStoreForTest();
  render(composer());
  fireEvent.click(await screen.findByText("Message locked. View your unsent edit."));
  expect(screen.getByRole("textbox", { name: "Unsent bot edit" })).toHaveValue(kept);
  expect(getDirectDraft(scope)).toBe("Newer draft");
});

it("closes confirmation cleanly without deleting another edit when the targeted locked edit disappears", async () => {
  serve(undefined, []);
  setDirectDraft(scope, "Keep draft");
  const firstEdit = writeEdit(scope, "m1", "First locked edit");
  settleEdit(firstEdit, true);
  const secondEdit = writeEdit(scope, "m2", "Second locked edit");
  settleEdit(secondEdit, true);

  const otherScope = "p1|lead|direct|U2|w2|a3";
  setDirectDraft(otherScope, "Keep attempt three draft");
  const otherEdit = writeEdit(otherScope, "m3", "Attempt three locked edit");
  settleEdit(otherEdit, true);

  const view = render(composer());
  const summaries = await screen.findAllByText("Message locked. View your unsent edit.");
  summaries.forEach((summary) => fireEvent.click(summary));
  fireEvent.click(screen.getByRole("button", { name: "Discard saved edit 1 of 2: First locked edit" }));
  expect(screen.getByRole("dialog", { name: "Discard saved edit?" })).toBeInTheDocument();

  // Targeted edit disappears externally while confirmation is open: closes without touching the second edit.
  const storedFirst = Object.values(persistedEdits()).find((entry) => entry.text === "First locked edit");
  expect(storedFirst).toBeDefined();
  act(() => { settleEdit(storedFirst); });
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(screen.getByRole("textbox", { name: "Unsent bot edit" })).toHaveValue("Second locked edit");

  // Switching attempt while confirmation is open closes cleanly without touching the new attempt's locked edit.
  fireEvent.click(screen.getByRole("button", { name: "Discard saved edit" }));
  expect(screen.getByRole("dialog", { name: "Discard saved edit?" })).toBeInTheDocument();
  view.rerender(composer("a3"));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  fireEvent.click(await screen.findByText("Message locked. View your unsent edit."));
  expect(screen.getByRole("textbox", { name: "Unsent bot edit" })).toHaveValue("Attempt three locked edit");
  expect(getDirectDraft(scope)).toBe("Keep draft");
  view.rerender(composer("a2"));
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(await screen.findByText("Message locked. View your unsent edit.")).toBeInTheDocument();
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
