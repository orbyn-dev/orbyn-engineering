import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { Thread } from "../../../api/types";
import type { SentAttachment } from "../../../product/timeline/types";
import { fileTabId, useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { TimelineThread } from "../timeline/timelineThread";
import { Markdown } from "../../content";
import { useIdeMode } from "../../ide";
import { ChatSourceLinks } from "./ChatSourceLinks";
import { SentFiles, sentPaths } from "./SentFiles";

const thread: Thread = { id: "t", project_id: "p", title: "Thread", engine: "codex", model: null,
  cwd: "/repo", worktree: null, skill_profile: null, scratch: false, active_run: null,
  last_run_state: null, created_at: "", updated_at: "" };

const answer = (body: Blob) => vi.fn(async () => ({ ok: true, status: 200, blob: async () => body }));
const view = (text: string, attachments: readonly SentAttachment[] = [{ id: "a1", name: "notes.txt", mime: "text/plain", size: 5 }]) =>
  render(
    <TimelineThread value="t">
      <SentFiles text={text} attachments={attachments} />
    </TimelineThread>,
  );

beforeEach(() => {
  useWorkspace.setState({ threads: { t: thread } });
  useUi.setState({ panelOpen: false, panelTab: null, panelTabOrder: [] });
});
afterEach(() => vi.restoreAllMocks());

it("reads typed mentions as paths, not email addresses", () => {
  expect(sentPaths("look at @src/lib/a.ts and @README.md, then a@b.com and @plain")).toEqual([
    "src/lib/a.ts",
    "README.md",
  ]);
  expect(sentPaths("@src/lib/a.ts again @src/lib/a.ts")).toEqual(["src/lib/a.ts"]);
});

it("x-chat-attach: shows what the message carried with file-type icons and reveals a typed path", async () => {
  const user = userEvent.setup();
  const open = vi.spyOn(useIdeMode.getState(), "openInIde").mockResolvedValue(undefined);
  view("see @src/lib/a.ts");
  const chip = screen.getByRole("button", { name: "Open notes.txt" });
  expect(chip).toBeInTheDocument();
  expect(chip.querySelector("svg[data-file-kind='text']")).not.toBeNull();
  const pathChip = screen.getByRole("button", { name: "Show src/lib/a.ts" });
  expect(pathChip.querySelector("svg[data-file-kind='script']")).not.toBeNull();
  await user.click(pathChip);
  expect(open).toHaveBeenCalledExactlyOnceWith({
    project_id: "p", path: "src/lib/a.ts", line: null, column: null, switch_to_ide: true, worktreePath: "/repo",
  });
});

it("opens Markdown from the worker checkout with the requested line and column", async () => {
  const open = vi.spyOn(useIdeMode.getState(), "openInIde").mockResolvedValue(undefined);
  useWorkspace.setState({ threads: { t: thread, worker: { ...thread, id: "worker", cwd: "/feature",
    worktree: { path: "/feature", branch: "feature", base: "main" } } } });
  render(<ChatSourceLinks threadId="worker"><Markdown text="[View source](/feature/src/lib.ts#L28C4)" /></ChatSourceLinks>);
  await userEvent.click(screen.getByRole("button", { name: "View source" }));
  expect(open).toHaveBeenCalledExactlyOnceWith({
    project_id: "p", path: "src/lib.ts", line: 28, column: 4, switch_to_ide: true, worktreePath: "/feature",
  });
});

it("neither guesses a missing checkout nor opens an absolute path outside it", async () => {
  const open = vi.spyOn(useIdeMode.getState(), "openInIde").mockResolvedValue(undefined);
  view("see @/other/src/lib.ts and @src/main.ts:2:4");
  await userEvent.click(screen.getByRole("button", { name: "Show /other/src/lib.ts" }));
  useWorkspace.setState({ threads: {} });
  await userEvent.click(screen.getByRole("button", { name: "Show src/main.ts:2:4" }));
  expect(open).not.toHaveBeenCalled();
});

it("opens a non-image attachment in the right-side viewer tab", async () => {
  const user = userEvent.setup();
  view("read it");
  await user.click(screen.getByRole("button", { name: "Open notes.txt" }));
  const expectedTab = fileTabId({ kind: "attachment", id: "a1", name: "notes.txt", mime: "text/plain" });
  expect(useUi.getState().panelOpen).toBe(true);
  expect(useUi.getState().panelTab).toBe(expectedTab);
});

const png = () => answer(new Blob([new Uint8Array([1])], { type: "image/png" }));
const shots = [
  { id: "a2", name: "Phone screen", mime: "image/png", size: 1 },
  { id: "a3", name: "Network list", mime: "image/png", size: 1 },
  { id: "a4", name: "login-error.log", mime: "text/plain", size: 9 },
];

it("x-chat-attach: draws a sent image as a thumbnail in its message's gallery, opens it in the panel, and releases the object URL", async () => {
  const user = userEvent.setup();
  const revoke = vi.fn();
  let n = 0;
  URL.createObjectURL = vi.fn(() => `blob:shot${++n}`);
  URL.revokeObjectURL = revoke;
  vi.stubGlobal("fetch", png());
  const mounted = view("look", shots.slice(0, 1));
  const thumb = await screen.findByRole("button", { name: "Open Phone screen" });
  expect(within(thumb).getByRole("img", { name: "Phone screen" })).toHaveAttribute("src", "blob:shot1");
  await user.click(thumb);
  expect(useUi.getState().panelOpen).toBe(true);
  expect(useUi.getState().panelTab).toBe(fileTabId({ kind: "attachment", id: "a2", name: "Phone screen", mime: "image/png" }));
  mounted.unmount();
  await waitFor(() => expect(revoke).toHaveBeenCalledWith("blob:shot1"));
});

it("says where a sent Snap Shot came from, as text", async () => {
  URL.createObjectURL = vi.fn(() => "blob:snap");
  URL.revokeObjectURL = vi.fn();
  vi.stubGlobal("fetch", png());
  view("look", [{
    id: "a9",
    name: "Snap Shot · Safari.png",
    mime: "image/png",
    size: 1,
    source: { kind: "snap_shot", captured_at: "2026-11-22T14:32:08Z", app_name: "Safari", window_title: "Acme · Sign in" },
  }]);
  expect(await screen.findByText("Snap Shot · Safari · Acme · Sign in")).toBeVisible();
});

it("opens gallery images and file chips in their respective right-panel attachment tabs", async () => {
  const user = userEvent.setup();
  let n = 0;
  URL.createObjectURL = vi.fn(() => `blob:shot${++n}`);
  URL.revokeObjectURL = vi.fn();
  vi.stubGlobal("fetch", png());
  view("look", shots);
  await user.click(await screen.findByRole("button", { name: "Open Network list" }));
  expect(useUi.getState().panelTab).toBe(fileTabId({ kind: "attachment", id: "a3", name: "Network list", mime: "image/png" }));
  await user.click(screen.getByRole("button", { name: "Open login-error.log" }));
  expect(useUi.getState().panelTab).toBe(fileTabId({ kind: "attachment", id: "a4", name: "login-error.log", mime: "text/plain" }));
});

it("says so in the thumbnail when an image cannot be loaded", async () => {
  vi.stubGlobal("fetch", vi.fn(async () => ({ ok: false, status: 404, json: async () => ({ code: "not_found", message: "Gone." }) })));
  view("look", shots.slice(0, 1));
  expect(await screen.findByText("Image unavailable · Phone screen")).toBeInTheDocument();
});
