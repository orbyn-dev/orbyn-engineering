import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { projects, threads } from "../../../../mock/fixtures";
import { ApiFailure, NETWORK_ERROR } from "../../../api/client";
import { useConnection } from "../../../product/state/connection";
import { navigate } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import type { MessageItem } from "../../../product/timeline/types";
import { installMockFetch } from "../../../test-support";
import { wire, wireWrites } from "../../../wire.test-support";
import { TimelineRow } from "../timeline/items";
import { ThreadScope } from "./MessageActions";
import { PlanCorrectionProvider } from "../plan-review/PlanCorrectionAction";
import { TimelineThread } from "../timeline/timelineThread";

const source = threads().find((thread) => thread.id === "t-done")!;
const project = projects.find((item) => item.id === source.project_id)!;
const action = "Save as memory";
const privateText = "Only this lesson matters.\nPrivate detail to remove.";
const title = "Invoice dates";
const lesson = "Keep the original timezone.";
const why = "Avoid off-by-one dates.";
const draft = "Unsent composer question";
const ready = <T,>(data: T) => ({ data, loading: false, error: null });
const button = (name: string) => screen.getByRole("button", { name });
const field = (name: string) => screen.getByRole("textbox", { name });
const radio = (name: string) => screen.getByRole("radio", { name });

function row(overrides: Partial<MessageItem> = {}) {
  const entry: MessageItem = {
    kind: "message", role: "user", key: "private-message", runId: "private-run", seq: 1,
    ts: "2026-07-10T00:00:00Z", text: privateText, done: true,
    attachments: [{ id: "file-id", name: "private-ledger.csv", size: 200, mime: "text/csv" }],
    ...overrides,
  };
  return <TimelineRow entry={entry} tools={[]} live={!entry.done} />;
}

function timeline(children: ReactNode, id: string | null = source.id) {
  return <TimelineThread value={id}><PlanCorrectionProvider>{children}</PlanCorrectionProvider></TimelineThread>;
}

beforeEach(() => {
  installMockFetch();
  const service = fetch;
  vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
    if (url !== "/api/memory" || init?.method !== "POST") return service(url, init);
    const input = JSON.parse(String(init.body));
    return Response.json({ ...input, id: "memory-1", status: "approved", saved_by: "user",
      checked_at: null, created_at: "2026-07-10T00:00:00Z", updated_at: "2026-07-10T00:00:00Z" });
  }));
  navigate({ name: "thread", id: source.id });
  useConnection.setState({ offline: false, remote: false, serviceDown: false });
  useUi.setState({ drafts: { [source.id]: draft } });
  useWorkspace.setState({
    projects: ready(projects), threadIds: { [project.id]: ready([source.id]) },
    threads: { [source.id]: source },
  });
});

afterEach(() => {
  vi.unstubAllGlobals();
  act(() => useConnection.setState({ offline: false, remote: false, serviceDown: false }));
});

it("only offers finished user and assistant text in the current trusted desktop timeline", () => {
  const hidden = () => expect(screen.queryByRole("button", { name: action })).toBeNull();
  const view = render(timeline(row(), null));
  hidden();
  view.rerender(timeline(row(), "other"));
  hidden();
  view.rerender(timeline(<TimelineThread value="other">{row()}</TimelineThread>));
  hidden();
  view.rerender(timeline(<ThreadScope value="other">{row()}</ThreadScope>));
  hidden();
  for (const role of ["user", "assistant"]) {
    view.rerender(timeline(row({ role, done: false })));
    hidden();
    view.rerender(timeline(row({ role, text: "  " })));
    hidden();
    view.rerender(timeline(row({ role })));
    expect(button(action)).toBeEnabled();
  }
  for (const steer of ["pending", "queued", "failed"] as const) {
    view.rerender(timeline(row({ done: true, steer })));
    hidden();
  }
  view.rerender(timeline(row({ done: true, steer: "delivered" })));
  expect(button(action)).toBeEnabled();
  view.rerender(timeline(row({ role: "system" })));
  hidden();
  view.rerender(timeline(row()));
  act(() => useWorkspace.setState({ threadIds: {} }));
  hidden();
  act(() => useWorkspace.setState({
    threadIds: { [project.id]: ready([source.id]) }, projects: ready([{ ...project, trusted: false }]),
  }));
  hidden();
  act(() => useConnection.setState({ remote: true }));
  act(() => useWorkspace.setState({ projects: ready(projects) }));
  hidden();
  vi.stubGlobal("__ORBYN_PREVIEWS__", false);
  act(() => useConnection.setState({ remote: false }));
  hidden();
  expect(wireWrites()).toEqual([]);
});

async function edit() {
  const user = userEvent.setup();
  await user.click(button(action));
  const dialog = await screen.findByRole("dialog", { name: action });
  expect(field("Title")).toHaveValue("");
  expect(field("Lesson")).toHaveValue(privateText);
  expect(button("Save memory")).toBeDisabled();
  expect(within(dialog).getAllByRole("radio")).toHaveLength(2);
  expect(radio("This project")).toBeChecked();
  expect(dialog).toHaveTextContent("Only available in " + project.name + ".");
  expect(dialog).not.toHaveTextContent("private-ledger.csv");
  await user.type(field("Title"), title + "{Enter}");
  fireEvent.change(field("Lesson"), { target: { value: lesson } });
  await user.type(field("Why (optional)"), why);
  expect(wireWrites()).toEqual([]);
  return user;
}

it("keeps the draft above evicted rows and saves only reviewed text in this project", async () => {
  const view = render(timeline(row()));
  expect(screen.getByText("private-ledger.csv")).toBeVisible();
  const user = await edit();
  view.rerender(timeline(null));
  expect(field("Lesson")).toHaveValue(lesson);
  expect(field("Title")).toHaveValue(title);
  expect(wire().some(({ path }) => /attachments|memory/.test(path))).toBe(false);
  await user.click(button("Save memory"));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(wireWrites()).toEqual([{ method: "POST", path: "/api/memory",
    body: { title, lesson, why, scope: "project", project_id: project.id } }]);
  expect(useUi.getState().drafts[source.id]).toBe(draft);
});

it("retains Personal edits after failure, hides service details and requires explicit retry", async () => {
  render(timeline(row({ role: "assistant" })));
  const user = await edit();
  await user.click(radio("Personal"));
  expect(screen.getByText("Personal memory is available across projects.")).toBeVisible();
  vi.mocked(fetch).mockResolvedValueOnce(Response.json({ code: "internal", message: "Private backend detail" }, { status: 500 }));
  await user.click(button("Save memory"));
  expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t save memory. Check the details and try again.");
  expect(document.body).not.toHaveTextContent("Private backend detail");
  expect(radio("Personal")).toBeChecked();
  expect(field("Title")).toHaveValue(title);
  expect(field("Why (optional)")).toHaveValue(why);
  expect(field("Lesson")).toHaveValue(lesson);
  const request = { method: "POST", path: "/api/memory", body: { title, lesson, why, scope: "personal", project_id: null } };
  expect(wireWrites()).toEqual([request]);
  await user.click(button("Save memory"));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(wireWrites()).toEqual([request, request]);
  expect(useUi.getState().drafts[source.id]).toBe(draft);
});

it.each(["route", "timeline", "project", "trust", "remote"])("discards the private preview on %s change", async (change) => {
  const view = render(timeline(row()));
  await edit();
  view.rerender(timeline(null));
  expect(field("Lesson")).toHaveValue(lesson);
  if (change === "route") {
    await act(async () => {
      const routed = new Promise<void>((resolve) => window.addEventListener("hashchange", () => resolve(), { once: true }));
      navigate({ name: "thread", id: "other" });
      await routed;
    });
  }
  if (change === "timeline") view.rerender(timeline(null, "other"));
  if (change === "remote") act(() => useConnection.setState({ remote: true }));
  if (change === "trust") act(() => useWorkspace.setState({ projects: ready([{ ...project, trusted: false }]) }));
  if (change === "project") act(() => useWorkspace.setState({
    threads: { [source.id]: { ...source, project_id: "moved" } },
    projects: ready([{ ...project, id: "moved", path: "/moved" }]),
    threadIds: { moved: ready([source.id]) },
  }));
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.queryByDisplayValue(lesson)).toBeNull();
  expect(wireWrites()).toEqual([]);
});

it("preserves oversized text for editing, counts code points and resets the preview on cancel", async () => {
  const long = "📅".repeat(2001);
  render(timeline(row({ text: long })));
  const user = userEvent.setup();
  await user.click(button(action));
  await user.type(field("Title"), title);
  expect(field("Lesson")).toHaveValue(long);
  expect(screen.getByText("Keep the lesson within 2,000 characters.")).toBeVisible();
  expect(button("Save memory")).toBeDisabled();
  fireEvent.change(field("Lesson"), { target: { value: "📅".repeat(2000) } });
  expect(button("Save memory")).toBeEnabled();
  await user.click(radio("Personal"));
  await user.click(button("Cancel"));
  await user.click(button(action));
  expect(field("Title")).toHaveValue("");
  expect(field("Lesson")).toHaveValue(long);
  expect(radio("This project")).toBeChecked();
  expect(wireWrites()).toEqual([]);
});

it("keeps edits during a local outage and never retries on reconnect or echoes a refused secret", async () => {
  render(timeline(row()));
  const user = await edit();
  act(() => useConnection.setState({ serviceDown: true }));
  expect(field("Lesson")).toHaveValue(lesson);
  expect(button("Save memory")).toBeDisabled();
  await user.click(button("Save memory"));
  expect(wireWrites()).toEqual([]);
  act(() => useConnection.setState({ serviceDown: false }));
  expect(button("Save memory")).toBeEnabled();
  expect(field("Title")).toHaveValue(title);
  expect(wireWrites()).toEqual([]);
  vi.mocked(fetch).mockResolvedValueOnce(Response.json({
    code: "secret_refused", message: "Sensitive service detail",
  }, { status: 400 }));
  await user.click(button("Save memory"));
  await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("this looks like it holds a secret"));
  expect(document.body).not.toHaveTextContent("Sensitive service detail");
  expect(field("Lesson")).toHaveValue(lesson);
  expect(wireWrites()).toHaveLength(1);
  await user.click(button("Cancel"));
  expect(wireWrites()).toHaveLength(1);
});

it("retains a draft through transient catalog errors but clears it when access is refused", async () => {
  render(timeline(row()));
  await edit();
  const error = new ApiFailure(NETWORK_ERROR, "Disconnected", 0);
  act(() => useWorkspace.setState({
    projects: { ...ready(projects), error },
    threadIds: { [project.id]: { ...ready([source.id]), error } },
  }));
  expect(field("Lesson")).toHaveValue(lesson);
  expect(button("Save memory")).toBeDisabled();
  act(() => useWorkspace.setState({ projects: ready(projects) }));
  expect(button("Save memory")).toBeDisabled();
  act(() => useWorkspace.setState({ threadIds: { [project.id]: ready([source.id]) } }));
  expect(field("Lesson")).toHaveValue(lesson);
  expect(button("Save memory")).toBeEnabled();
  act(() => useWorkspace.setState({
    projects: { ...ready(projects), error: new ApiFailure("forbidden", "Access revoked", 403) },
  }));
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(wireWrites()).toEqual([]);
});
