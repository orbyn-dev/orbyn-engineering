import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { PreviewTab } from "../../../api/types";
import { Toasts } from "../../../product/ui/Toasts";
import { PageBridge } from "./PageBridge";
import { PageView } from "./PageView";

/**
 * What the page and its bridge say when something goes wrong (pb-h16-refused-input, browser-float-connecting, x-browser-bridge-failed):
 * a refused key press, the connecting and refused notes, a crashed page, and the three bridge toasts. Each toast is the app's line
 * and then the service's own words.
 */

class FakeSocket {
  static last: FakeSocket | null = null;
  onmessage: ((event: { data: string }) => void) | null = null;
  onclose: (() => void) | null = null;
  constructor() { FakeSocket.last = this; }
  close() {}
}

const tab = {
  id: "p", thread_id: "t", url: "https://example.com/", title: "Example",
  control: "human", recording: false, viewers: 1, width: 1280, height: 800,
  can_go_back: false, can_go_forward: false, zoom: 1, appearance: "system",
  mobile: false, private: false, profile: null, opened_by: "person", crashed: false,
} satisfies PreviewTab;

const refusal = (message: string, status = 400) => new Response(JSON.stringify({ code: "refused", message }), { status });

beforeEach(() => { vi.stubGlobal("WebSocket", FakeSocket); });
afterEach(() => { vi.unstubAllGlobals(); FakeSocket.last = null; });

it("says Connecting... until the first picture, then Browser connection was refused. when the socket closes, and the picture takes both away", async () => {
  vi.stubGlobal("fetch", async () => new Response(null, { status: 204 }));
  render(<PageView threadId="t" tab={tab} />);
  expect(screen.getByText("Connecting...")).toBeVisible();
  act(() => FakeSocket.last?.onclose?.());
  expect(screen.getByText("Browser connection was refused.")).toBeVisible();
  expect(screen.queryByText("Connecting...")).toBeNull();
  act(() => FakeSocket.last?.onmessage?.({ data: "AAAA" }));
  expect(await screen.findByRole("img", { name: /^Page at/ })).toBeVisible();
  expect(screen.queryByText("Browser connection was refused.")).toBeNull();
});

it("a page that keeps crashing says to close the tab and open it again, as an alert", () => {
  vi.stubGlobal("fetch", async () => new Response(null, { status: 204 }));
  render(<PageView threadId="t" tab={{ ...tab, crashed: true }} />);
  expect(screen.getByRole("alert")).toHaveTextContent("This page keeps crashing. Close the tab and open it again.");
});

it("a key refused because the page is no longer yours toasts the app's line and the service's sentence", async () => {
  vi.stubGlobal("fetch", async () => refusal("Take control of this page first."));
  render(<><PageView threadId="t" tab={tab} /><Toasts /></>);
  act(() => FakeSocket.last?.onmessage?.({ data: "AAAA" }));
  const frame = await screen.findByRole("img", { name: /^Page at/ });
  fireEvent.keyDown(frame, { key: "a" });
  expect(await screen.findByText("Couldn’t reach the page. Take control of this page first.")).toBeVisible();
});

it("a watcher who never took control sends nothing and sees no message", async () => {
  const calls: string[] = [];
  vi.stubGlobal("fetch", async (path: string) => { calls.push(path); return new Response(null, { status: 204 }); });
  render(<><PageView threadId="t" tab={{ ...tab, control: "none" }} /><Toasts /></>);
  act(() => FakeSocket.last?.onmessage?.({ data: "AAAA" }));
  const frame = await screen.findByRole("img", { name: /^Page at/ });
  fireEvent.keyDown(frame, { key: "a" });
  fireEvent.click(frame, { clientX: 5, clientY: 5 });
  expect(calls).toEqual([]);
  expect(screen.queryByText(/Couldn.t reach the page/)).toBeNull();
});

it("copying from a held page that cannot be read toasts Couldn't copy from the page. and the reason", async () => {
  vi.stubGlobal("navigator", { clipboard: { writeText: async () => undefined } });
  vi.stubGlobal("ClipboardItem", undefined);
  vi.stubGlobal("fetch", async (path: string) => (path.endsWith("/copy") ? refusal("The page has no selection.", 409) : new Response(null, { status: 204 })));
  render(<><PageView threadId="t" tab={tab} /><Toasts /></>);
  act(() => FakeSocket.last?.onmessage?.({ data: "AAAA" }));
  fireEvent.keyDown(await screen.findByRole("img", { name: /^Page at/ }), { key: "c", metaKey: true });
  expect(await screen.findByText("Couldn't copy from the page. The page has no selection.")).toBeVisible();
});

it("copying in a window with no clipboard toasts the reason, This window has no clipboard.", async () => {
  vi.stubGlobal("navigator", {});
  vi.stubGlobal("fetch", async () => new Response(JSON.stringify({ text: "x" }), { status: 200 }));
  render(<><PageView threadId="t" tab={tab} /><Toasts /></>);
  act(() => FakeSocket.last?.onmessage?.({ data: "AAAA" }));
  fireEvent.keyDown(await screen.findByRole("img", { name: /^Page at/ }), { key: "c", ctrlKey: true });
  expect(await screen.findByText("Couldn't copy from the page. This window has no clipboard.")).toBeVisible();
});

it("a file the service refuses toasts Couldn't give the page that file. and the reason", async () => {
  vi.stubGlobal("fetch", async () => refusal("That file is too large.", 413));
  render(<><PageBridge threadId="t" tab={{ ...tab, file_chooser: "one" }} onChanged={() => undefined} /><Toasts /></>);
  await userEvent.setup().upload(screen.getByLabelText("Files for the page"), new File(["hello"], "note.txt", { type: "text/plain" }));
  expect(await screen.findByText("Couldn't give the page that file. That file is too large.")).toBeVisible();
});

it("a download that cannot be saved toasts Couldn't save the download. and the reason", async () => {
  vi.stubGlobal("fetch", async () => refusal("The download is gone.", 404));
  render(<><PageBridge threadId="t" tab={{ ...tab, downloads: [{ id: "a", name: "report.csv", bytes: 2048, state: "done" }] }} onChanged={() => undefined} /><Toasts /></>);
  await userEvent.setup().click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByText("Couldn't save the download. The download is gone.")).toBeVisible();
  await waitFor(() => expect(screen.getByRole("list", { name: "Downloads" })).toBeVisible());
});

const localTab = { ...tab, url: "http://localhost:5173/login" } satisfies PreviewTab;

it("a lost localhost page says nothing is listening on its port and offers npm run dev (frame x-browser-error)", () => {
  vi.stubGlobal("fetch", async () => new Response(null, { status: 204 }));
  render(<PageView threadId="t" tab={localTab} />);
  act(() => FakeSocket.last?.onclose?.());
  const alert = screen.getByRole("alert");
  expect(alert).toHaveTextContent("Can’t reach localhost:5173");
  expect(alert).toHaveTextContent("Nothing is listening on this port. The dev server may have stopped.");
  expect(screen.getByText("npm run dev")).toBeVisible();
  expect(screen.queryByText("Browser connection was refused.")).toBeNull();
});

it("a lost page off this machine keeps the general refused note, not the dev-server wording (frame x-browser-error)", () => {
  vi.stubGlobal("fetch", async () => new Response(null, { status: 204 }));
  render(<PageView threadId="t" tab={tab} />);
  act(() => FakeSocket.last?.onclose?.());
  expect(screen.getByText("Browser connection was refused.")).toBeVisible();
  expect(screen.queryByText(/Nothing is listening on this port/)).toBeNull();
});

it("Reload on the dev-server-down note loads the page again (frame x-browser-error)", () => {
  vi.stubGlobal("fetch", async () => new Response(null, { status: 204 }));
  const onReload = vi.fn();
  render(<PageView threadId="t" tab={localTab} onReload={onReload} />);
  act(() => FakeSocket.last?.onclose?.());
  fireEvent.click(screen.getByRole("button", { name: "Reload" }));
  expect(onReload).toHaveBeenCalledTimes(1);
});
