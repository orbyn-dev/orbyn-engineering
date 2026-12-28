import { act, render, renderHook, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { Project } from "../../../../api/types";
import { QueueScope, useQueuePlace } from "../../../../lib/useQueueReturn";
import { useRoute } from "../../../../product/state/route";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { useAttachmentShelf } from "../../../thread/composer/attachments/useAttachmentShelf";
import { makeThread } from "../../../thread/crew/support/fakeCrewServer";
import { flowApi } from "../../flow/live/api";
import { PROOF_HEAD, runPage, taskDetail } from "../fixture";
import { RunProofDetail } from "./RunProofDetail";

const thread = makeThread({ id: "source", project_id: "p" });
const run = runPage({ follow_up: { project_id: "p", thread_id: "source" } });
const detail = taskDetail();
for (const item of detail.findings) Object.assign(item, { commit: PROOF_HEAD, evidence: "private excerpt" });
const createFilter = () => ({ query: "" });

function Proof() {
  const filter = useQueuePlace(createFilter);
  return <main>
    <input aria-label="Filter" defaultValue={filter.query} onChange={(event) => { filter.query = event.target.value; }} />
    <RunProofDetail run={run} detail={detail} taskId={run.task} />
  </main>;
}

function Routes() {
  const route = useRoute();
  return route.name === "thread" ? <p>Chat {route.id}</p> : <QueueScope><Proof /></QueueScope>;
}

const workspace = useWorkspace.getState();
const ui = useUi.getState();
beforeEach(() => {
  window.history.replaceState({ orbynTrail: 3 }, "", "#/pulls/p/142");
  useWorkspace.setState({
    threads: { source: thread },
    projects: { data: [{ id: "p", trusted: true } as Project], loading: false, error: null },
  });
  useUi.setState({ drafts: { source: "Existing  ", other: "Unrelated" } });
  vi.spyOn(flowApi, "run").mockResolvedValue(run);
  vi.spyOn(flowApi, "task").mockResolvedValue(detail);
  vi.stubGlobal("fetch", vi.fn());
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  useWorkspace.setState(workspace);
  useUi.setState(ui);
  window.history.replaceState(null, "", "#/");
});

it("adds just the reference once to the original chat and returns to the same check with filters and focus", async () => {
  const user = userEvent.setup();
  const useShelf = () => useAttachmentShelf(JSON.stringify(["p", "source"]));
  const initial = renderHook(useShelf);
  const file = new File(["content"], "note.txt");
  act(() => initial.result.current[1]([{ key: "file", id: "a", file, name: file.name, preview: null, failure: null }]));
  initial.unmount();
  render(<Routes />);
  await user.type(screen.getByLabelText("Filter"), "review");
  await user.click(screen.getByText("Next"));
  await user.click(screen.getByText("Open check"));
  screen.getByRole("main").scrollTop = 478;
  await user.click(screen.getByText("Draft follow-up"));
  await screen.findByText("Chat source");
  const expected = "Existing  \n\nPlease review finding f2 from code round 1 on task task-redirect at " + PROOF_HEAD + ".";
  expect(useUi.getState().drafts).toEqual({ source: expected, other: "Unrelated" });
  const restored = renderHook(useShelf);
  expect(restored.result.current[0][0]?.file).toBe(file);
  act(() => restored.result.current[1]([]));
  act(() => window.history.back());
  await waitFor(() => expect(screen.getByText("Draft follow-up")).toHaveFocus());
  expect(window.location.hash).toBe("#/pulls/p/142?run=1");
  expect(window.history.state).toEqual({ orbynTrail: 3, orbynQueueReturn: expect.any(String) });
  expect(screen.getByText("Finding f2")).toBeVisible();
  expect(screen.getByLabelText("Filter")).toHaveValue("review");
  expect(screen.getByRole("main").scrollTop).toBe(478);
  await user.click(screen.getByText("Draft follow-up"));
  await screen.findByText("Chat source");
  expect(useUi.getState().drafts.source).toBe(expected);
  expect(fetch).not.toHaveBeenCalled();
});

it("refuses a chat moved to another project while the run is being read", async () => {
  let resolve!: (value: typeof run) => void;
  vi.mocked(flowApi.run).mockReturnValueOnce(new Promise((done) => { resolve = done; }));
  render(<Routes />);
  await userEvent.click(screen.getByText("Draft follow-up"));
  act(() => useWorkspace.setState({ threads: { source: { ...thread, project_id: "other" } } }));
  await act(async () => resolve(run));
  expect(screen.getByText("Draft follow-up")).toBeDisabled();
  expect(useUi.getState().drafts.source).toBe("Existing  ");
  expect(window.location.hash).toBe("#/pulls/p/142");
});

it("UX-544: restores focus to Draft follow-up on changed-chat rejection while preserving both drafts", async () => {
  const user = userEvent.setup();
  vi.mocked(flowApi.run).mockResolvedValueOnce({ ...run, follow_up: { project_id: "p", thread_id: "other" } });
  render(<Routes />);
  const action = screen.getByRole("button", { name: "Draft follow-up" });
  action.focus();
  await user.keyboard("{Enter}");
  expect(await screen.findByText(/Follow-up unavailable/)).toBeVisible();
  expect(action).toBeEnabled();
  expect(action).toHaveFocus();
  expect(useUi.getState().drafts).toEqual({ source: "Existing  ", other: "Unrelated" });
  expect(window.location.hash).toBe("#/pulls/p/142");
});
