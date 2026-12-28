import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { EngineStatus, Project } from "../../../../api/types";
import { installMockFetch } from "../../../../test-support";
import { wire, wireWrites } from "../../../../wire.test-support";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { DRAFT_KEY, useDraftStore } from "../../../../product/state/draftStore";
import { sourceOf } from "../../../snapshot/snapshotFixture.test-support";
import { DraftView } from "../index";

const created = () => wireWrites().filter((call) => call.method === "POST" && call.path === "/api/threads");
const uploads = () => wire().filter((call) => /^\/api\/threads\/[^/]+\/attachments\?/.test(call.path));
const runs = () => wireWrites().filter((call) => /^\/api\/threads\/[^/]+\/runs$/.test(call.path));

beforeEach(() => {
  const service = installMockFetch();
  service.handle("PUT", "/api/projects/p-app/preferences", { values: { default_engine: "codex", default_model: "m", disabled_engines: [] } });
  useWorkspace.setState({
    projects: { data: [{ id: "p-app", name: "Fixture", trusted: true, is_git: true, path: "/fixture/a" } as Project], loading: false, error: null },
    engines: { data: [{ id: "codex", name: "Codex", auth: "logged_in", installed: true, capabilities: { managed: true } } as EngineStatus], loading: false, error: null },
  });
  useUi.setState({
    lastModel: { engine: "codex", model: "m", effort: null },
    drafts: { [DRAFT_KEY]: "Send this shot" },
  });
  useDraftStore.setState(useDraftStore.getInitialState(), true);
});

afterEach(() => {
  vi.restoreAllMocks();
  useDraftStore.setState(useDraftStore.getInitialState(), true);
});

describe("clipboard attachments in the new-thread composer", () => {
  it("stages a pasted screenshot once alongside picked files and uploads only on send", async () => {
    const user = userEvent.setup();
    render(<DraftView projectId="p-app" />);
    const field = screen.getByRole("textbox", { name: "Message" });
    const notes = new File(["notes"], "notes.txt");
    const shot = new File(["png"], "shot.png", { type: "image/png" });
    fireEvent.change(screen.getByLabelText("Attach files", { selector: "input" }), { target: { files: [notes] } });
    const item = { kind: "file", type: shot.type, getAsFile: () => shot };
    expect(fireEvent.paste(field, { clipboardData: { files: [shot], items: [item] } })).toBe(false);
    expect(screen.getByText("shot.png")).toBeVisible();
    expect(useDraftStore.getState().files).toEqual([notes, shot]);
    expect(field).toHaveValue("Send this shot");
    expect(created()).toHaveLength(0);
    expect(uploads()).toHaveLength(0);
    const send = screen.getByRole("button", { name: "Send" });
    await waitFor(() => expect(send).toBeEnabled());
    await user.click(send);
    await waitFor(() => expect(runs()).toHaveLength(1));
    expect(uploads().map((call) => call.path.split("?name=")[1])).toEqual(["notes.txt", "shot.png"]);
  });

  it("leaves text paste alone and reports an unreadable image until the next successful paste", () => {
    const revoke = vi.spyOn(URL, "revokeObjectURL");
    render(<DraftView projectId="p-app" />);
    const field = screen.getByRole("textbox", { name: "Message" });
    const paste = (items: unknown[]) => fireEvent.paste(field, { clipboardData: { files: [], items } });
    expect(paste([{ kind: "string", type: "text/plain" }])).toBe(true);
    const image = { kind: "file", type: "image/png", getAsFile: () => null };
    expect(paste([image])).toBe(true);
    expect(screen.getByText(/couldn’t read the pasted image/i)).toBeVisible();
    expect(useDraftStore.getState().files).toHaveLength(0);
    const shot = new File(["png"], "shot.png", { type: image.type });
    expect(paste([{ ...image, getAsFile: () => shot }])).toBe(false);
    expect(screen.queryByText(/couldn’t read the pasted image/i)).toBeNull();
    expect(screen.getByText("shot.png")).toBeVisible();
    const shelf = screen.getByRole("list", { name: "Attachments" });
    const preview = within(shelf).getByRole("presentation").getAttribute("src");
    expect(preview).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Remove shot.png" }));
    expect(revoke).toHaveBeenCalledWith(preview);
    expect(useDraftStore.getState().files).toHaveLength(0);
  });

  it("draws no thumbnail for an image the browser cannot display", () => {
    render(<DraftView projectId="p-app" />);
    const field = screen.getByRole("textbox", { name: "Message" });
    const heic = new File(["heic"], "IMG_4021.HEIC", { type: "image/heic" });
    fireEvent.paste(field, { clipboardData: { files: [heic] } });
    const shelf = screen.getByRole("list", { name: "Attachments" });
    expect(within(shelf).getByText("IMG_4021.HEIC")).toBeVisible();
    expect(within(shelf).queryByRole("presentation")).toBeNull();
    expect(within(shelf).getByRole("listitem")).not.toHaveAttribute("data-photo");
  });

  it("UX-505: restores focus to Message with caret preserved on last Point and Chat chip removal, moves to neighbor chip, and preserves deliberate focus", async () => {
    const user = userEvent.setup();
    const makeShot = (id: string, app: string) => ({
      key: id,
      captureId: id,
      file: new File(["png"], `${app}.png`, { type: "image/png" }),
      name: `${app}.png`,
      preview: `blob:${id}`,
      source: sourceOf({ app_name: app }),
    });
    useDraftStore.setState({ snapShots: [makeShot("s1", "Safari")] });
    render(<DraftView projectId="p-app" />);
    const field = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Message" });
    field.focus();
    field.setSelectionRange(5, 5);
    const removeOnly = screen.getByRole("button", { name: "Remove Point and Chat · Safari" });
    removeOnly.focus();
    await user.keyboard("{Enter}");
    expect(screen.queryByText("Point and Chat · Safari")).toBeNull();
    expect(field).toHaveFocus();
    expect(field).toHaveValue("Send this shot");
    expect([field.selectionStart, field.selectionEnd]).toEqual([5, 5]);

    useDraftStore.setState({ snapShots: [makeShot("s1", "Safari"), makeShot("s2", "Finder")] });
    const removeFirst = await screen.findByRole("button", { name: "Remove Point and Chat · Safari" });
    removeFirst.focus();
    await user.keyboard("{Enter}");
    expect(screen.queryByText("Point and Chat · Safari")).toBeNull();
    expect(screen.getByRole("button", { name: "Show Point and Chat details" })).toHaveFocus();

    const attachBtn = screen.getByRole("button", { name: "Attach files" });
    attachBtn.focus();
    fireEvent.click(screen.getByRole("button", { name: "Remove Point and Chat · Finder" }));
    expect(screen.queryByText("Point and Chat · Finder")).toBeNull();
    expect(attachBtn).toHaveFocus();
  });
});
