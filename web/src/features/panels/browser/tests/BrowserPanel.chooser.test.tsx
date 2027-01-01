import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { PreviewTab } from "../../../../api/types";
import { BrowserPanel } from "../BrowserPanel";
import { useBrowserPanels } from "../browserPanels";
import { FakePreviewSocket, makePreviewTab } from "./test-support";

type FetchCall = { method: string; path: string; body: unknown };

function installChooserServer(initialTabs: PreviewTab[]) {
  let tabs = initialTabs;
  const calls: FetchCall[] = [];
  let deferredUpload: ((res: Response) => void) | null = null;
  let holdNextUpload = false;

  vi.stubGlobal("fetch", (path: string, init?: RequestInit) => {
    const method = init?.method ?? "GET";
    const body = typeof init?.body === "string" ? JSON.parse(init.body) : init?.body;
    calls.push({ method, path, body });

    if (path === "/api/shell") {
      return Promise.resolve(new Response(JSON.stringify({ attached: false, windows: 1, facts: {} }), { status: 200 }));
    }
    if (path.endsWith("/previews")) {
      return Promise.resolve(new Response(JSON.stringify(tabs), { status: 200 }));
    }
    if (method === "DELETE" && path.includes("/previews/")) {
      const closedId = path.split("/").pop();
      tabs = tabs.filter((tab) => tab.id !== closedId);
      return Promise.resolve(new Response(null, { status: 204 }));
    }
    if (path.includes("/uploads")) {
      if (holdNextUpload) {
        holdNextUpload = false;
        return new Promise<Response>((resolve) => {
          deferredUpload = resolve;
        });
      }
      return Promise.resolve(new Response(JSON.stringify({ id: "u1" }), { status: 201 }));
    }
    return Promise.resolve(new Response(null, { status: 204 }));
  });

  return {
    calls,
    holdUpload() {
      holdNextUpload = true;
    },
    resolveHeldUpload(id = "u1") {
      const resolve = deferredUpload;
      deferredUpload = null;
      resolve?.(new Response(JSON.stringify({ id }), { status: 201 }));
    },
  };
}

const chooserUploadsAndAnswers = (calls: FetchCall[]) =>
  calls.filter((call) => call.path.includes("/uploads") || call.path.endsWith("/chooser"));

beforeEach(() => {
  useBrowserPanels.setState({ moved: {} });
  FakePreviewSocket.last = null;
  vi.stubGlobal("WebSocket", FakePreviewSocket);
});

afterEach(() => {
  vi.restoreAllMocks();
});

it("uploads and answers the originating tab for a normal same-tab file pick", async () => {
  const tabA = makePreviewTab({ id: "a", title: "Alpha", file_chooser: "one" });
  const server = installChooserServer([tabA]);

  render(<BrowserPanel threadId="t" />);
  const input = await screen.findByLabelText("Files for the page");
  const file = new File(["alpha"], "alpha.txt", { type: "text/plain" });
  await userEvent.setup().upload(input, file);

  await waitFor(() => expect(chooserUploadsAndAnswers(server.calls)).toHaveLength(2));
  expect(chooserUploadsAndAnswers(server.calls).map((call) => `${call.method} ${call.path}`)).toEqual([
    "POST /api/threads/t/previews/a/uploads?name=alpha.txt",
    "POST /api/threads/t/previews/a/chooser",
  ]);
  expect(chooserUploadsAndAnswers(server.calls)[1]?.body).toEqual({ files: ["u1"] });
});

it("sends zero bytes or answers to Tab B when switching tabs while Tab A's chooser is open", async () => {
  const tabA = makePreviewTab({ id: "a", title: "Alpha", file_chooser: "one" });
  const tabB = makePreviewTab({ id: "b", title: "Beta", file_chooser: "one" });
  const server = installChooserServer([tabA, tabB]);

  const capturedInputs: HTMLInputElement[] = [];
  vi.spyOn(HTMLInputElement.prototype, "click").mockImplementation(function (this: HTMLInputElement) {
    capturedInputs.push(this);
  });

  render(<BrowserPanel threadId="t" />);
  fireEvent.click(await screen.findByRole("button", { name: "Choose file" }));
  const capturedInput = capturedInputs.at(-1) ?? null;
  expect(capturedInput).not.toBeNull();

  // Switch to Tab B while the picker is open for Tab A.
  fireEvent.click(screen.getByRole("tab", { name: "Beta" }));
  expect(screen.getByRole("tab", { name: "Beta" })).toHaveAttribute("aria-selected", "true");

  const file = new File(["tab-a-secret"], "secret.txt", { type: "text/plain" });
  fireEvent.change(capturedInput!, { target: { files: [file] } });

  // Switching back to Tab A must not replay the orphaned chooser.
  fireEvent.click(screen.getByRole("tab", { name: "Alpha" }));
  fireEvent.change(capturedInput!, { target: { files: [file] } });

  expect(chooserUploadsAndAnswers(server.calls)).toEqual([]);
  expect(capturedInput!.value).toBe("");
});

it("sends zero bytes or answers anywhere when Tab A closes while its chooser is open", async () => {
  const tabA = makePreviewTab({ id: "a", title: "Alpha", file_chooser: "one" });
  const tabB = makePreviewTab({ id: "b", title: "Beta", file_chooser: "one" });
  const server = installChooserServer([tabA, tabB]);

  const capturedInputs: HTMLInputElement[] = [];
  vi.spyOn(HTMLInputElement.prototype, "click").mockImplementation(function (this: HTMLInputElement) {
    capturedInputs.push(this);
  });

  render(<BrowserPanel threadId="t" />);
  fireEvent.click(await screen.findByRole("button", { name: "Choose file" }));
  const capturedInput = capturedInputs.at(-1) ?? null;
  expect(capturedInput).not.toBeNull();

  // Closing Tab A replaces the active tab with Tab B.
  fireEvent.click(screen.getByRole("button", { name: "Close Alpha" }));
  await waitFor(() => expect(screen.queryByRole("tab", { name: "Alpha" })).toBeNull());
  expect(screen.getByRole("tab", { name: "Beta" })).toHaveAttribute("aria-selected", "true");

  fireEvent.change(capturedInput!, { target: { files: [new File(["closed"], "closed.txt", { type: "text/plain" })] } });
  expect(chooserUploadsAndAnswers(server.calls)).toEqual([]);
  expect(capturedInput!.value).toBe("");
});

it("does not answer Tab B when an in-flight upload on Tab A resolves after a tab switch", async () => {
  const tabA = makePreviewTab({ id: "a", title: "Alpha", file_chooser: "one" });
  const tabB = makePreviewTab({ id: "b", title: "Beta", file_chooser: "one" });
  const server = installChooserServer([tabA, tabB]);
  server.holdUpload();

  render(<BrowserPanel threadId="t" />);
  const inputA = await screen.findByLabelText("Files for the page");
  fireEvent.change(inputA, { target: { files: [new File(["slow"], "slow.txt", { type: "text/plain" })] } });

  await waitFor(() => expect(chooserUploadsAndAnswers(server.calls)).toHaveLength(1));

  // Switch to Tab B while Tab A's upload is still in flight, then settle the upload.
  fireEvent.click(screen.getByRole("tab", { name: "Beta" }));
  expect(screen.getByRole("button", { name: "Choose file" })).toBeEnabled();

  await act(async () => {
    server.resolveHeldUpload("u-stale");
    await Promise.resolve();
  });

  expect(chooserUploadsAndAnswers(server.calls).map((call) => `${call.method} ${call.path}`)).toEqual([
    "POST /api/threads/t/previews/a/uploads?name=slow.txt",
  ]);
});
