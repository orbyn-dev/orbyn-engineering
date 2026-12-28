import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import { PERSON_HEADER } from "../../../api/personKey";
import { createEngineHostMock, storageFixtures } from "../../../../mock/engineHost";
import { KEYCHAIN_ACCESS_DENIED, KEYCHAIN_DENIED, KEYCHAIN_LOCKED, type KeyStorage, type StorageChoice, setEngineHostApi } from "../../enginehost";
import { KeyStorageGroup, KeyStorageRow } from "./KeyStorage";

afterEach(() => { setEngineHostApi(null); vi.unstubAllGlobals(); vi.restoreAllMocks(); });
const rowOf = (name: string) => screen.getByText(name, { selector: ".name" }).closest("[role=row]") as HTMLElement;
const table = () => screen.findByRole("table", { name: "API key storage" });
const KEY = "sk-test-KEY-0123456789";

it("draws nothing while the service does not keep a key for the engine (404), and the one request it makes is a plain read", async () => {
  const fetching = vi.fn(async (_input: RequestInfo | URL, _init?: RequestInit) => new Response(JSON.stringify({ code: "not_found", message: "This engine does not keep a key." }), { status: 404 }));
  vi.stubGlobal("fetch", fetching);
  render(<><KeyStorageGroup /><KeyStorageRow engineId="cursor" /></>);
  await waitFor(() => expect(fetching).toHaveBeenCalled());
  await act(async () => { await Promise.resolve(); });
  expect(screen.queryByText("API key storage")).toBeNull();
  expect(screen.queryByText("API key")).toBeNull();
  for (const [, init] of fetching.mock.calls) expect(init?.method).toBe("GET");
});

it("through the real client: shows the service's state, and Remove… shows how many threads it stopped", async () => {
  const status = { engine: "cursor", opted_in: true, present: true, state: "saved" };
  const sent: string[] = [];
  vi.stubGlobal("fetch", vi.fn(async (url: string, init: RequestInit) => {
    sent.push(`${init.method} ${url}`);
    if (init.method === "DELETE") return new Response(JSON.stringify({ ...status, present: false, state: "not_saved", stopped: 2 }), { status: 200 });
    return new Response(JSON.stringify(status), { status: 200 });
  }));
  const user = userEvent.setup();
  render(<KeyStorageRow engineId="cursor" />);
  await user.click(await screen.findByRole("button", { name: "Remove… Cursor API key" }));
  await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Remove key" }));
  expect(await screen.findByRole("status")).toHaveTextContent("Removed. Stopped: 2 running threads.");
  expect(sent.filter((entry) => entry.startsWith("DELETE"))).toHaveLength(1);
});

it("shows the API key row and keychain caption without the Behind a setting pill", async () => {
  setEngineHostApi(createEngineHostMock());
  render(<KeyStorageRow engineId="cursor" />);
  const title = await screen.findByText("API key", { selector: ".setting-line-title" });
  const heading = title.closest(".setting-line-heading") as HTMLElement;
  expect(heading).not.toBeNull();
  expect(within(heading).queryByText("Behind a setting")).toBeNull();
  expect(screen.queryByText("Behind a setting")).toBeNull();
  expect(screen.queryByText("Built behind a setting, off until you turn it on.")).toBeNull();
  expect(screen.getByText("Saved per engine in your system keychain when enabled.")).toBeVisible();
});

it("enginehost-keychain-list, enginehost-keychain-list-narrow: lists each engine with its state and the one action that fits it", async () => {
  setEngineHostApi(createEngineHostMock());
  render(<KeyStorageGroup />);
  await table();
  expect(screen.getByText("API key storage", { selector: ".set-grp" })).toBeVisible();
  expect(screen.getByText(/Saved per engine in your system keychain and never shown again\./)).toBeVisible();
  expect(screen.queryByText("Behind a setting")).toBeNull();
  expect(within(rowOf("Cursor")).getByText("Saved in your keychain. It goes to Cursor.")).toBeVisible();
  expect(within(rowOf("Cursor")).getByText("Saved")).toBeVisible();
  expect(within(rowOf("Cursor")).getByRole("button", { name: "Replace… Cursor API key" })).toBeVisible();
  expect(within(rowOf("Cursor")).queryByRole("button", { name: /^Remove…/ })).toBeNull();
  expect(within(rowOf("Codex")).getByText("Not saved. Orbyn stores nothing; Codex keeps its own sign-in.")).toBeVisible();
  expect(within(rowOf("Codex")).getByRole("button", { name: "Use keychain… for Codex" })).toBeVisible();
  expect(within(rowOf("Antigravity")).getByText("Not asked yet. Orbyn stores nothing until you choose.")).toBeVisible();
  expect(within(rowOf("Antigravity")).getByRole("button", { name: "Choose… key storage for Antigravity" })).toBeVisible();
});

it("enginehost-keychain-ask: asks first, and Not now writes nothing", async () => {
  const mock = createEngineHostMock();
  setEngineHostApi(mock);
  const user = userEvent.setup();
  render(<KeyStorageGroup />);
  await user.click(await within(await table()).findByRole("button", { name: "Choose… key storage for Antigravity" }));
  const dialog = await screen.findByRole("dialog", { name: "Let Orbyn keep Antigravity’s API key in your keychain?" });
  expect(within(dialog).getByText(/Saved in your system keychain for Antigravity and never shown again\./)).toBeVisible();
  expect(within(dialog).getByText(/If declined, Antigravity uses its own sign-in\. Removable anytime\./)).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Don’t store" })).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Continue" })).toBeVisible();
  await user.click(within(dialog).getByRole("button", { name: "Not now" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(mock.writes).toEqual([]);
});

it("Don’t store is one decline write, however fast the clicks", async () => {
  const mock = createEngineHostMock();
  const decline = mock.decline;
  let finishWrite!: () => void;
  const pendingWrite = new Promise<void>((resolve) => { finishWrite = resolve; });
  const seen = vi.spyOn(mock, "decline").mockImplementation(async (id) => { await pendingWrite; return decline(id); });
  setEngineHostApi(mock);
  const user = userEvent.setup();
  render(<KeyStorageGroup />);
  await user.click(await within(await table()).findByRole("button", { name: "Choose… key storage for Antigravity" }));
  const button = within(await screen.findByRole("dialog")).getByRole("button", { name: "Don’t store" });
  // Both clicks land before React re-renders the button as disabled, so the in-flight guard is the only thing that can stop a second write.
  await act(async () => { fireEvent.click(button); fireEvent.click(button); });
  expect(seen).toHaveBeenCalledTimes(1);
  await act(async () => { finishWrite(); });
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(mock.writes).toEqual(["decline:antigravity"]);
  expect(seen).toHaveBeenCalledTimes(1);
  expect(within(rowOf("Antigravity")).getByText("Declined")).toBeVisible();
});

it("enginehost-keychain-enter: Continue writes nothing and opens one hidden field; Save key stays dimmed while it is empty", async () => {
  const mock = createEngineHostMock();
  setEngineHostApi(mock);
  const user = userEvent.setup();
  render(<KeyStorageGroup />);
  await user.click(await within(await table()).findByRole("button", { name: "Choose… key storage for Antigravity" }));
  await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Continue" }));
  const dialog = await screen.findByRole("dialog", { name: "Antigravity API key" });
  expect(within(dialog).getByText("Paste the key. Saved in your keychain and never shown again.")).toBeVisible();
  expect(within(dialog).getByText("Hidden while you type. Never written to a file or a log.")).toBeVisible();
  const field = within(dialog).getByLabelText("API key") as HTMLInputElement;
  expect(field.type).toBe("password");
  expect(within(dialog).queryByRole("button", { name: /show|copy/i })).toBeNull();
  expect(within(dialog).getByRole("button", { name: "Cancel" })).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Save key" })).toBeDisabled();
  expect(mock.writes).toEqual([]);
  await user.type(field, "x");
  expect(within(dialog).getByRole("button", { name: "Save key" })).toBeEnabled();
});

it("Save key is one write, empties the field first and leaves the key nowhere in the page", async () => {
  const mock = createEngineHostMock({ delayMs: 30 });
  const seen = vi.spyOn(mock, "saveKey");
  setEngineHostApi(mock);
  const user = userEvent.setup();
  const { baseElement } = render(<KeyStorageGroup />);
  await user.click(await within(await table()).findByRole("button", { name: "Choose… key storage for Antigravity" }));
  await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Continue" }));
  const field = within(await screen.findByRole("dialog")).getByLabelText("API key") as HTMLInputElement;
  await user.type(field, KEY);
  // The page holds no value attribute, so the key is in no markup even while it is typed.
  expect(baseElement.innerHTML).not.toContain(KEY);
  await user.dblClick(screen.getByRole("button", { name: "Save key" }));
  expect(field.value).toBe("");
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(mock.writes).toEqual(["save:antigravity"]);
  expect(seen).toHaveBeenCalledTimes(1);
  expect(seen).toHaveBeenCalledWith("antigravity", KEY);
  expect(within(rowOf("Antigravity")).getByText("Saved in your keychain. It goes to Antigravity.")).toBeVisible();
  expect(baseElement.innerHTML).not.toContain(KEY);
  expect(location.href).not.toContain(KEY);
});

it("Enter in the field saves once, and Escape is blocked while the write runs", async () => {
  const mock = createEngineHostMock();
  const saveKey = mock.saveKey;
  let finishWrite!: () => void;
  const pendingWrite = new Promise<void>((resolve) => { finishWrite = resolve; });
  const seen = vi.spyOn(mock, "saveKey").mockImplementation(async (id, key) => {
    await pendingWrite;
    return saveKey(id, key);
  });
  setEngineHostApi(mock);
  const user = userEvent.setup();
  render(<KeyStorageGroup />);
  await user.click(await within(await table()).findByRole("button", { name: "Choose… key storage for Antigravity" }));
  await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Continue" }));
  const field = within(await screen.findByRole("dialog")).getByLabelText("API key") as HTMLInputElement;
  await user.type(field, KEY);
  // Two Enters in one batch: React has not re-rendered yet, so the read-once field and the in-flight guard are the only things that can stop a second write.
  await act(async () => { fireEvent.submit(field.closest("form") as HTMLFormElement); fireEvent.submit(field.closest("form") as HTMLFormElement); });
  expect(seen).toHaveBeenCalledTimes(1);
  expect(seen).toHaveBeenCalledWith("antigravity", KEY);
  await user.keyboard("{Escape}");
  expect(screen.getByRole("dialog")).toBeVisible();
  await act(async () => { finishWrite(); });
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(mock.writes).toEqual(["save:antigravity"]);
  expect(seen).toHaveBeenCalledTimes(1);
});

it("Cancel on the key dialog writes nothing and keeps no key", async () => {
  const mock = createEngineHostMock();
  const seen = vi.spyOn(mock, "saveKey");
  setEngineHostApi(mock);
  const user = userEvent.setup();
  const { baseElement } = render(<KeyStorageGroup />);
  await user.click(await within(await table()).findByRole("button", { name: "Choose… key storage for Antigravity" }));
  await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Continue" }));
  await user.type(within(await screen.findByRole("dialog")).getByLabelText("API key"), KEY);
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(seen).not.toHaveBeenCalled();
  expect(baseElement.innerHTML).not.toContain(KEY);
});

it("enginehost-keychain-replace: Replace… opens the same field with its own sentence, and saving swaps the key", async () => {
  const mock = createEngineHostMock();
  setEngineHostApi(mock);
  const user = userEvent.setup();
  render(<KeyStorageGroup />);
  await user.click(await within(await table()).findByRole("button", { name: "Replace… Cursor API key" }));
  const dialog = await screen.findByRole("dialog", { name: "Replace Cursor’s API key" });
  expect(within(dialog).getByText("Paste the new key. Replaces the saved key once stored.")).toBeVisible();
  const field = within(dialog).getByLabelText("New API key") as HTMLInputElement;
  expect(field.value).toBe("");
  expect(within(dialog).getByText("Hidden while you type. Never written to a file or a log.")).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Cancel" })).toBeVisible();
  await user.type(field, KEY);
  await user.click(within(dialog).getByRole("button", { name: "Save key" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(mock.writes).toEqual(["save:cursor"]);
});

it("says a locked keychain and a denied one apart, and a retry asks for the key again", async () => {
  const mock = createEngineHostMock();
  const seen = vi.spyOn(mock, "saveKey");
  setEngineHostApi(mock);
  const user = userEvent.setup();
  render(<KeyStorageGroup />);
  const enter = async (lock: typeof KEYCHAIN_LOCKED | typeof KEYCHAIN_DENIED) => {
    mock.failNext(lock);
    await user.type(within(await screen.findByRole("dialog")).getByLabelText("API key"), KEY); await user.click(screen.getByRole("button", { name: "Save key" }));
  };
  await user.click(await within(await table()).findByRole("button", { name: "Choose… key storage for Antigravity" }));
  await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Continue" }));
  await enter(KEYCHAIN_LOCKED);
  const row = () => rowOf("Antigravity");
  expect(await within(row()).findByText("Locked")).toBeVisible();
  expect(screen.getByRole("alert")).toHaveTextContent("The keychain is locked. Unlock it, then try again.");
  expect(within(row()).getByText("Not saved. Orbyn stores nothing.")).toBeVisible();
  // Try again opens the field again, empty: no copy of the key was kept to send a second time.
  await user.click(screen.getByRole("button", { name: "Try again for Antigravity" }));
  expect((within(await screen.findByRole("dialog")).getByLabelText("API key") as HTMLInputElement).value).toBe("");
  await enter(KEYCHAIN_DENIED);
  expect(await within(row()).findByText("Denied")).toBeVisible();
  expect(screen.getByRole("alert")).toHaveTextContent("The system didn’t let Orbyn use the keychain. Allow it in the system’s keychain settings, then try again.");
  await user.click(screen.getByRole("button", { name: "Try again for Antigravity" }));
  seen.mockRejectedValueOnce(new ApiFailure(KEYCHAIN_ACCESS_DENIED, `denied ${KEY}`, 409));
  await user.type(within(await screen.findByRole("dialog")).getByLabelText("API key"), KEY); await user.click(screen.getByRole("button", { name: "Save key" }));
  expect(await within(row()).findByText("Access denied")).toBeVisible();
  expect(screen.getByRole("alert")).toHaveTextContent("macOS refused this build access to the saved keychain item.");
  expect(document.body.textContent).not.toContain(KEY);
  expect(mock.writes).toEqual(["save:antigravity", "save:antigravity"]); expect(seen).toHaveBeenCalledTimes(3);
});

it("enginehost-keychain-revoke: Remove… asks first with a red button, deletes what Orbyn saved and warns that running threads stop", async () => {
  const mock = createEngineHostMock();
  const removeKey = mock.removeKey;
  let finishWrite!: () => void;
  const pendingWrite = new Promise<void>((resolve) => { finishWrite = resolve; });
  const seen = vi.spyOn(mock, "removeKey").mockImplementation(async (id) => { await pendingWrite; return removeKey(id); });
  setEngineHostApi(mock);
  const user = userEvent.setup();
  render(<KeyStorageRow engineId="cursor" />);
  expect(await screen.findByText("Saved in your keychain")).toBeVisible();
  expect(screen.queryByText(/Built behind a setting, off until you turn it on\./)).toBeNull();
  expect(screen.getByText("Saved per engine in your system keychain when enabled.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Replace… Cursor API key" })).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Remove… Cursor API key" }));
  const dialog = await screen.findByRole("dialog", { name: "Remove Cursor’s API key from the keychain?" });
  expect(within(dialog).getByText("Deletes the saved key and stops running Cursor threads, including named accounts.")).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Remove key" })).toHaveClass("btn-danger");
  await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
  expect(mock.writes).toEqual([]);
  await user.click(screen.getByRole("button", { name: "Remove… Cursor API key" }));
  const confirm = within(await screen.findByRole("dialog")).getByRole("button", { name: "Remove key" });
  // Both clicks land before React re-renders the button as disabled, so the in-flight guard is the only thing that can stop a second delete.
  await act(async () => { fireEvent.click(confirm); fireEvent.click(confirm); });
  expect(seen).toHaveBeenCalledTimes(1);
  await act(async () => { finishWrite(); });
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(mock.writes).toEqual(["remove:cursor"]);
  expect(seen).toHaveBeenCalledTimes(1);
  expect(await screen.findByText("Orbyn stores nothing; Cursor keeps its own sign-in.")).toBeVisible();
});

it("a failed removal says the key is still saved and offers Try again", async () => {
  const mock = createEngineHostMock();
  mock.failRemoveNext(true);
  setEngineHostApi(mock);
  const user = userEvent.setup();
  render(<KeyStorageRow engineId="cursor" />);
  await user.click(await screen.findByRole("button", { name: "Remove… Cursor API key" }));
  await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Remove key" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Orbyn couldn’t remove the key from the keychain. Try again.");
  expect(screen.getByText("Still saved in your keychain")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Try again for Cursor" }));
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  expect(mock.writes).toEqual(["remove:cursor", "remove:cursor"]);
});

it("enginehost-keychain-rejected: shows a rejected key with Replace… and Remove… and never the key", async () => {
  const rejected: KeyStorage[] = [{ ...storageFixtures()[0]!, choice: "rejected" }];
  setEngineHostApi(createEngineHostMock({ storage: rejected }));
  render(<KeyStorageRow engineId="cursor" />);
  expect(await screen.findByRole("alert")).toHaveTextContent("Cursor didn’t accept the saved key. Replace it or remove it.");
  expect(screen.getByText("Saved in your keychain. Cursor rejected it.")).toBeVisible();
  expect(screen.getByText("Rejected")).toBeVisible();
  expect(screen.getByRole("button", { name: "Replace… Cursor API key" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Remove… Cursor API key" })).toBeVisible();
  expect(screen.queryByRole("button", { name: /^Try again/ })).toBeNull();
});

it("shows Saving and Removing while the write runs", async () => {
  const mock = createEngineHostMock({ delayMs: 80 });
  setEngineHostApi(mock);
  const user = userEvent.setup();
  render(<KeyStorageRow engineId="cursor" />);
  await user.click(await screen.findByRole("button", { name: "Remove… Cursor API key" }));
  await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Remove key" }));
  expect(await screen.findByText("Removing it from the keychain…")).toBeVisible();
});

it("never renders a credential, even if the service sent one by mistake", async () => {
  const leaky = [{ ...storageFixtures()[0]!, token: "sk-LEAK-123", secret: "hunter2", key: "sk-LEAK-456" }];
  setEngineHostApi(createEngineHostMock({ storage: leaky as never }));
  const user = userEvent.setup();
  const { baseElement } = render(<KeyStorageGroup />);
  await user.click(await screen.findByRole("button", { name: "Replace… Cursor API key" }));
  expect(baseElement.innerHTML).not.toMatch(/LEAK|hunter2/);
  expect(location.href).not.toMatch(/LEAK|hunter2/);
});

it("cuts an engine name or error the service chose, and shows it as text", async () => {
  const long = `<img src=x onerror=alert(1)>${"x".repeat(200)}`;
  setEngineHostApi(createEngineHostMock({ storage: [{ engine_id: "e", name: long, choice: "not_asked" }] }));
  const { baseElement } = render(<KeyStorageGroup />);
  await table();
  expect(baseElement.querySelector("img")).toBeNull();
  expect(screen.getByText(/^<img src=x onerror=alert\(1\)>x*…$/, { selector: ".name" }).textContent!.length).toBeLessThanOrEqual(81);
});

it("puts no key, engine name or choice into a URL or the console", async () => {
  const log = vi.spyOn(console, "log").mockImplementation(() => undefined);
  const warn = vi.spyOn(console, "warn").mockImplementation(() => undefined);
  const error = vi.spyOn(console, "error").mockImplementation(() => undefined);
  const mock = createEngineHostMock();
  setEngineHostApi(mock);
  const user = userEvent.setup();
  render(<KeyStorageGroup />);
  await user.click(await within(await table()).findByRole("button", { name: "Choose… key storage for Antigravity" }));
  await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Continue" }));
  await user.type(within(await screen.findByRole("dialog")).getByLabelText("API key"), KEY);
  await user.click(screen.getByRole("button", { name: "Save key" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(location.hash + location.search).toBe("");
  for (const spy of [log, warn, error]) expect(spy).not.toHaveBeenCalled();
});

it("a refused replace keeps the saved state, says the old key is still there and keeps Remove…", async () => {
  const mock = createEngineHostMock();
  setEngineHostApi(mock);
  const user = userEvent.setup();
  render(<KeyStorageRow engineId="cursor" />);
  await user.click(await screen.findByRole("button", { name: "Replace… Cursor API key" }));
  mock.failNext(KEYCHAIN_LOCKED);
  await user.type(within(await screen.findByRole("dialog")).getByLabelText("New API key"), KEY);
  await user.click(screen.getByRole("button", { name: "Save key" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("The new key wasn’t saved; the old key is still in your keychain.");
  expect(screen.getByText("Saved in your keychain")).toBeVisible();
  expect(screen.getByText("Saved")).toBeVisible();
  expect(screen.queryByText(/stores nothing/)).toBeNull();
  expect(screen.getByRole("button", { name: "Remove… Cursor API key" })).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Try again for Cursor" }));
  expect(await screen.findByRole("dialog", { name: "Replace Cursor’s API key" })).toBeVisible();
});

it("two answers that land before a render each keep their own row", async () => {
  const mock = createEngineHostMock({ delayMs: 10 });
  setEngineHostApi(mock);
  const user = userEvent.setup();
  render(<KeyStorageGroup />);
  const t = await table();
  await user.click(within(t).getByRole("button", { name: "Choose… key storage for Antigravity" }));
  await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Don’t store" }));
  await user.click(within(t).getByRole("button", { name: "Replace… Cursor API key" }));
  await user.type(within(await screen.findByRole("dialog")).getByLabelText("New API key"), KEY);
  await user.click(screen.getByRole("button", { name: "Save key" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(within(rowOf("Antigravity")).getByText("Declined")).toBeVisible();
  expect(within(rowOf("Cursor")).getByText("Saved")).toBeVisible();
});

it("shows a state or choice the service made up as Unknown, and never throws on a prototype name", async () => {
  setEngineHostApi(createEngineHostMock({ storage: [
    { engine_id: "a", name: "A", choice: "toString" as never }, { engine_id: "b", name: "B", choice: "constructor" as never }] }));
  render(<KeyStorageGroup />);
  await table();
  expect(screen.getAllByText("Unknown")).toHaveLength(2);
});

it("keeps the key field away from password managers and out of the markup", async () => {
  setEngineHostApi(createEngineHostMock());
  const user = userEvent.setup();
  render(<KeyStorageGroup />);
  await user.click(await within(await table()).findByRole("button", { name: "Choose… key storage for Antigravity" }));
  await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Continue" }));
  const field = within(await screen.findByRole("dialog")).getByLabelText("API key");
  expect(field).toHaveAttribute("autocomplete", "new-password");
  expect(field).toHaveAttribute("type", "password");
  expect(field).not.toHaveAttribute("value");
});

it("documents that the real routes are Person-class, carry the key in the body and never echo it", () => {
  const source = readFileSync(join(process.cwd(), "src/features/enginehost/contract.ts"), "utf8");
  for (const operation of ["saveKey", "removeKey", "decline", "stop", "retry"]) {
    const at = source.indexOf(`${operation}(`);
    expect(at).toBeGreaterThan(0);
    expect(source.slice(Math.max(0, at - 700), at)).toContain("Person-class (ENFORCED");
  }
  expect(source).toMatch(/JSON body and never in the path or query/);
  expect(source).toMatch(/must not\s+\* echo the key/);
});

/** Through the real client: a service that answers like the one after a failed key write, and records every request. */
function stubService(start: Record<string, unknown>, keyAnswer: () => Response) {
  let current = start;
  const sent: { method: string; url: string; body?: string; person: boolean }[] = [];
  vi.stubGlobal("fetch", vi.fn(async (url: string, init: RequestInit) => {
    if (!url.includes("/engine-credentials/cursor")) {
      return new Response(JSON.stringify({ code: "not_found", message: "This engine does not keep a key." }), { status: 404 });
    }
    const headers = new Headers(init.headers);
    sent.push({ method: init.method ?? "GET", url, body: init.body as string | undefined, person: headers.has(PERSON_HEADER) });
    if (init.method === "PUT" && url.endsWith("/key")) return keyAnswer();
    if (init.method === "PUT") { current = { engine: "cursor", opted_in: JSON.parse(init.body as string).opted_in, present: false, state: JSON.parse(init.body as string).opted_in ? "not_saved" : "off" }; }
    return new Response(JSON.stringify(current), { status: 200 });
  }));
  return sent;
}
const NO_KEY = { engine: "cursor", opted_in: true, present: false, state: "not_saved" };
const writes = <T extends { method: string }>(sent: T[]) => sent.filter((entry) => entry.method !== "GET");

it("enginehost-keychain-nokey-detail: opted in with no key: the state comes from the service, so a reload shows it, with Retry and Remove opt-in", async () => {
  stubService(NO_KEY, () => new Response("{}", { status: 200 }));
  render(<KeyStorageRow engineId="cursor" />);
  expect(await screen.findByText("Opted in, no key saved. Orbyn stores nothing yet.")).toBeVisible();
  expect(screen.getByText("Opted in, no key")).toBeVisible();
  expect(screen.getByRole("button", { name: "Retry for Cursor" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Remove opt-in for Cursor" })).toBeVisible();
  expect(screen.getByRole("alert")).toHaveTextContent("The key wasn’t saved. Retype it to try again, or remove the opt-in.");
  expect(screen.queryByText("Built behind a setting, off until you turn it on.")).toBeNull();
  expect(screen.getByText("Saved per engine in your system keychain when enabled.")).toBeVisible();
  // The opt-in is on and there is no key: nothing to replace or remove, and Choose… is not offered.
  for (const name of [/^Replace…/, /^Remove…/, /^Choose…/]) expect(screen.queryByRole("button", { name })).toBeNull();
});

it("a key write that fails after the opt-in succeeded leaves the opted-in state; Retry asks for the key again and sends only the key PUT", async () => {
  let answer = () => new Response(JSON.stringify({ code: "keychain_failed", message: "The keychain failed." }), { status: 500 });
  const sent = stubService({ engine: "cursor", opted_in: false, present: false, state: "off" }, () => answer());
  const user = userEvent.setup();
  render(<KeyStorageGroup />);
  await user.click(await screen.findByRole("button", { name: "Choose… key storage for Cursor" }));
  await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Continue" }));
  const dialog = await screen.findByRole("dialog");
  const field = within(dialog).getByLabelText("API key") as HTMLInputElement;
  await user.type(field, KEY);
  await user.click(within(dialog).getByRole("button", { name: "Save key" }));
  expect(await within(dialog).findByRole("alert")).toHaveTextContent("The keychain failed.");
  expect(field.value).toBe("");
  expect(writes(sent).map((entry) => `${entry.method} ${entry.url}`)).toEqual([
    "PUT /api/settings/engine-credentials/cursor", "PUT /api/settings/engine-credentials/cursor/key",
  ]);
  await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
  expect(await screen.findByText("Opted in, no key saved. Orbyn stores nothing yet.")).toBeVisible();
  // Retry: the key is typed again, and only the key PUT is sent.
  answer = () => new Response(JSON.stringify({ ...NO_KEY, present: true, state: "saved" }), { status: 200 });
  const before = writes(sent).length;
  await user.click(screen.getByRole("button", { name: "Retry for Cursor" }));
  const again = await screen.findByRole("dialog");
  await user.type(within(again).getByLabelText("API key"), KEY);
  await user.click(within(again).getByRole("button", { name: "Save key" }));
  expect(await screen.findByText("Saved")).toBeVisible();
  const after = writes(sent).slice(before);
  expect(after.map((entry) => `${entry.method} ${entry.url}`)).toEqual(["PUT /api/settings/engine-credentials/cursor/key"]);
  expect(after[0]?.body).toBe(JSON.stringify({ key: KEY }));
  expect(writes(sent).every((entry) => entry.person)).toBe(true);
});

it("Remove opt-in sends one PUT with opted_in false and returns the row to not asked, even on a double click", async () => {
  const sent = stubService(NO_KEY, () => new Response("{}", { status: 200 }));
  const user = userEvent.setup();
  render(<KeyStorageRow engineId="cursor" />);
  const button = await screen.findByRole("button", { name: "Remove opt-in for Cursor" });
  await user.dblClick(button);
  expect(await screen.findByText("Orbyn stores nothing until you choose.")).toBeVisible();
  const out = writes(sent);
  expect(out).toHaveLength(1);
  expect(out[0]?.person).toBe(true);
  expect(out[0]).toMatchObject({ method: "PUT", url: "/api/settings/engine-credentials/cursor", body: JSON.stringify({ opted_in: false }) });
});

it("enginehost-keychain-nokey-remove-failed: a refused Remove opt-in changes nothing, says so, and Retry sends the same request and never asks for a key", async () => {
  let fail = true;
  const sent: { method: string; url: string; body?: string }[] = [];
  vi.stubGlobal("fetch", vi.fn(async (url: string, init: RequestInit) => {
    sent.push({ method: init.method ?? "GET", url, body: init.body as string | undefined });
    if (init.method === "PUT") {
      if (fail) return new Response(JSON.stringify({ code: "keychain_failed", message: "no" }), { status: 500 });
      return new Response(JSON.stringify({ engine: "cursor", opted_in: false, present: false, state: "off" }), { status: 200 });
    }
    return new Response(JSON.stringify(NO_KEY), { status: 200 });
  }));
  const user = userEvent.setup();
  render(<KeyStorageRow engineId="cursor" />);
  await user.click(await screen.findByRole("button", { name: "Remove opt-in for Cursor" }));
  expect(await screen.findByText("Orbyn couldn’t remove the opt-in. Try again.")).toBeVisible();
  expect(screen.getByText("Opted in, no key saved. Orbyn stores nothing yet.")).toBeVisible();
  expect(screen.getByText("Opted in, no key")).toBeVisible();
  expect(screen.getByRole("button", { name: "Remove opt-in for Cursor" })).toBeVisible();
  fail = false;
  await user.click(screen.getByRole("button", { name: "Try again for Cursor" }));
  expect(await screen.findByText("Orbyn stores nothing until you choose.")).toBeVisible();
  expect(screen.queryByRole("dialog")).toBeNull();
  const puts = sent.filter((entry) => entry.method === "PUT");
  expect(puts.map((entry) => `${entry.url} ${entry.body}`)).toEqual([`/api/settings/engine-credentials/cursor ${JSON.stringify({ opted_in: false })}`, `/api/settings/engine-credentials/cursor ${JSON.stringify({ opted_in: false })}`]);
});

it("enginehost-keychain-saved: the saved row says only Saved in your keychain, with Replace… and Remove…, and shows no part of the key", async () => {
  setEngineHostApi(createEngineHostMock());
  const { container } = render(<KeyStorageRow engineId="cursor" />);
  expect(await screen.findByText("API key", { selector: ".setting-line-title" })).toBeVisible();
  expect(screen.queryByText("Behind a setting")).toBeNull();
  expect(screen.getByText("Saved in your keychain")).toBeVisible();
  expect(screen.getByText("Saved")).toBeVisible();
  expect(screen.queryByText("Built behind a setting, off until you turn it on.")).toBeNull();
  expect(screen.getByText("Saved per engine in your system keychain when enabled.")).toBeVisible();
  expect(screen.getAllByRole("button").map((button) => button.textContent)).toEqual(["Replace…", "Remove…"]);
  expect(screen.queryByRole("alert")).toBeNull();
  // No key, no part of it, no last four characters, no date and no last-used time.
  expect(container.textContent).not.toMatch(/sk-|•|\*\*\*|2026|last used|last four/i);
});

const keyRow = (choice: StorageChoice): KeyStorage[] => [{ engine_id: "cursor", name: "Cursor", choice }];
const ROW_STATES: { choice: StorageChoice; line: string | null; chip: string; banner: string | null; buttons: string[]; spins?: boolean }[] = [
  { choice: "not_asked", line: "Orbyn stores nothing until you choose.", chip: "Not asked", banner: null, buttons: ["Choose…"] },
  { choice: "saving", line: "Saving it in your keychain…", chip: "Saving", banner: null, buttons: [], spins: true },
  { choice: "saved", line: "Saved in your keychain", chip: "Saved", banner: null, buttons: ["Replace…", "Remove…"] },
  { choice: "declined", line: "Orbyn stores nothing; Cursor keeps its own sign-in.", chip: "Declined", banner: null, buttons: ["Use keychain…"] },
  { choice: "removing", line: "Removing it from the keychain…", chip: "Removing", banner: null, buttons: [], spins: true },
  { choice: "locked", line: "Not saved. Orbyn stores nothing.", chip: "Locked", banner: "The keychain is locked. Unlock it, then try again.", buttons: ["Try again"] },
  { choice: "denied", line: "Not saved. Orbyn stores nothing.", chip: "Denied", banner: "The system didn’t let Orbyn use the keychain. Allow it in the system’s keychain settings, then try again.", buttons: ["Try again"] },
  { choice: "access_denied", line: "Not saved. Orbyn stores nothing.", chip: "Access denied", banner: "macOS refused this build access to the saved keychain item. Re-enter and save the key, or allow Orbyn in Keychain Access, then try again.", buttons: ["Try again"] },
  { choice: "rejected", line: "Saved in your keychain. Cursor rejected it.", chip: "Rejected", banner: "Cursor didn’t accept the saved key. Replace it or remove it.", buttons: ["Replace…", "Remove…"] },
  { choice: "remove_failed", line: "Still saved in your keychain", chip: "Saved", banner: "Orbyn couldn’t remove the key from the keychain. Try again.", buttons: ["Try again", "Replace…", "Remove…"] },
  { choice: "opted_in_no_key", line: "Opted in, no key saved. Orbyn stores nothing yet.", chip: "Opted in, no key", banner: "The key wasn’t saved. Retype it to try again, or remove the opt-in.", buttons: ["Retry", "Remove opt-in"] },
  // A choice the service sends that the app does not know reads Unknown, in a plain chip, with no line and no action.
  { choice: "mystery" as StorageChoice, line: null, chip: "Unknown", banner: null, buttons: [] },
];

it("enginehost-keychain-card-states, enginehost-keychain-row-states: the API key row reads right in every state: line, chip, banner and the actions that fit", async () => {
  for (const state of ROW_STATES) {
    setEngineHostApi(createEngineHostMock({ storage: keyRow(state.choice) }));
    const { container, unmount } = render(<KeyStorageRow engineId="cursor" />);
    const where = `state ${state.choice}`;
    expect(await screen.findByText("API key", { selector: ".setting-line-title" }), where).toBeVisible();
    expect(screen.queryByText("Behind a setting"), where).toBeNull();
    expect(screen.getByText(state.chip, { selector: ".native-status-pill-label" }), where).toBeVisible();
    if (state.line === null) expect(container.querySelectorAll(".setting-line-text > .setting-line-desc"), where).toHaveLength(0);
    else expect(screen.getByText(state.line, { selector: ".setting-line-desc" }), where).toBeVisible();
    if (state.banner === null) expect(screen.queryByRole("alert"), where).toBeNull();
    else expect(screen.getByRole("alert"), where).toHaveTextContent(state.banner);
    const buttons = screen.queryAllByRole("button");
    expect(buttons.map((button) => button.textContent), where).toEqual(state.buttons);
    for (const b of buttons) expect(b.getAttribute("aria-label") ?? "", where).toMatch(new RegExp(`^${(b.textContent ?? "").replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}.*Cursor`));
    expect(container.querySelector('.native-status-pill[data-tone="working"]') !== null, where).toBe(state.spins === true);
    unmount();
  }
});

it("enginehost-keychain-nokey, enginehost-keychain-nokey-narrow: an opted-in engine with no key says so with Remove opt-in, and its banner's Retry asks for the key again", async () => {
  const mock = createEngineHostMock({ storage: [{ engine_id: "cursor", name: "Cursor", choice: "opted_in_no_key" }, { engine_id: "codex", name: "Codex", choice: "saved" }, { engine_id: "antigravity", name: "Antigravity", choice: "not_asked" }] });
  setEngineHostApi(mock);
  const user = userEvent.setup();
  render(<KeyStorageGroup />);
  await table();
  expect(screen.getByText("API key storage", { selector: ".set-grp" })).toBeVisible();
  expect(screen.queryByText("Behind a setting")).toBeNull();
  expect(screen.getByText(/Saved per engine in your system keychain and never shown again\./)).toBeVisible();
  const cursor = within(rowOf("Cursor"));
  expect(cursor.getByText("Opted in, no key saved. Orbyn stores nothing yet.")).toBeVisible();
  expect(cursor.getByText("Opted in, no key")).toBeVisible();
  expect(cursor.getAllByRole("button").map((button) => button.textContent)).toEqual(["Remove opt-in"]);
  const banner = screen.getByRole("alert");
  expect(banner).toHaveTextContent("The key wasn’t saved. Retype it to try again, or remove the opt-in.");
  expect(within(banner).getByRole("button", { name: "Retry for Cursor" })).toBeVisible();
  expect(within(rowOf("Codex")).getByText("Saved in your keychain. It goes to Codex.")).toBeVisible();
  expect(within(rowOf("Codex")).getByText("Saved")).toBeVisible();
  expect(within(rowOf("Codex")).getByRole("button", { name: "Replace… Codex API key" })).toBeVisible();
  expect(within(rowOf("Antigravity")).getByText("Not asked yet. Orbyn stores nothing until you choose.")).toBeVisible();
  expect(within(rowOf("Antigravity")).getByText("Not asked")).toBeVisible();
  expect(within(rowOf("Antigravity")).getByRole("button", { name: "Choose… key storage for Antigravity" })).toBeVisible();
  await user.click(within(banner).getByRole("button", { name: "Retry for Cursor" }));
  expect(await screen.findByRole("dialog", { name: "Cursor API key" })).toBeVisible();
  expect(mock.writes).toEqual([]);
});
