import { afterEach, expect, it, vi } from "vitest";
import type { Thread } from "../../../../api/types";
import { useWorkspace } from "../../../../product/state/workspace";
import { useUi } from "../../../../product/state/ui";
import * as service from "../../api";
import { terminalBrowser } from "./terminalBrowser";

const url = "http://localhost:4173/app";
const frame = (threadId: string, address = url, terminalId = "main") =>
  JSON.stringify({ type: "browser.open", threadId, terminalId, url: address });
const previous = window.location.hash;
const original = useUi.getState();

function select(id: string) {
  window.history.replaceState(null, "", `#/threads/${id}`);
  useWorkspace.setState({ threads: { [id]: { id, project_id: "project" } as Thread } });
}

afterEach(() => {
  vi.restoreAllMocks();
  window.history.replaceState(null, "", previous || "#/");
  useWorkspace.setState({ threads: {} });
  useUi.setState(original);
});

it("binds the same local address to its originating service and chat and ignores late replies", async () => {
  select("a");
  useUi.setState({ linkTarget: "in-app", previewRequest: null });
  const origin = vi.spyOn(service, "serviceSocketUrl").mockReturnValue("wss://one/");
  const open = vi.spyOn(service, "openPreview").mockResolvedValue({ id: "tab-a" } as never);
  const first = terminalBrowser("a", undefined, () => true);
  first(frame("a"));
  expect(open).toHaveBeenCalledWith("a", expect.objectContaining({ url }));
  origin.mockReturnValue("wss://two/");
  first(frame("a"));
  await Promise.resolve();
  expect(open).toHaveBeenCalledOnce();
  expect(useUi.getState().previewRequest).toBeNull();
  select("b");
  open.mockResolvedValue({ id: "tab-b" } as never);
  terminalBrowser("b", "pty", () => true)(frame("b", url, "pty"));
  await Promise.resolve();
  expect(open).toHaveBeenLastCalledWith("b", expect.objectContaining({ url }));
  expect(useUi.getState().previewRequest).toEqual({ tabId: "tab-b" });
});

it("honors external links only for the active terminal and live thread", () => {
  select("a");
  useUi.setState({ linkTarget: "system", toasts: [] });
  const external = vi.spyOn(window, "open").mockReturnValue(null);
  let live = true;
  const handle = terminalBrowser("a", undefined, () => live);
  for (const bad of ["javascript:alert(1)", "file:///tmp", "https://user:pass@example.org", "//example.org", "http://a\n.com"]) {
    handle(frame("a", bad));
  }
  handle(frame("other"));
  handle(frame("a", url, "other"));
  live = false;
  handle(frame("a"));
  live = true;
  select("b");
  handle(frame("a"));
  select("a");
  useWorkspace.setState({ threads: {} });
  handle(frame("a"));
  expect(useUi.getState().toasts).toHaveLength(0);
  select("a");
  handle(frame("a"));
  const action = useUi.getState().toasts[0]!.action!;
  select("b");
  action.run();
  expect(external).not.toHaveBeenCalled();
  select("a");
  handle(frame("a"));
  useUi.getState().toasts.at(-1)!.action!.run();
  expect(external).toHaveBeenCalledExactlyOnceWith(url, "_blank", "noopener,noreferrer");
});

it("hands native launches to the desktop once without a duplicate toast", () => {
  select("a");
  useUi.setState({ linkTarget: "system", toasts: [] });
  vi.spyOn(service, "inDesktopApp").mockReturnValue(true);
  const external = vi.spyOn(window, "open").mockReturnValue(null);
  terminalBrowser("a", undefined, () => true)(frame("a"));
  expect(useUi.getState().toasts).toHaveLength(0);
  expect(external).toHaveBeenCalledExactlyOnceWith(url, "_blank", "noopener,noreferrer");
});
