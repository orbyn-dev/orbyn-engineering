import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it } from "vitest";
import type { ThreadLifecycle } from "../../../generated/ThreadLifecycle";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { useUi } from "../../../product/state/ui";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { Composer } from "../composer/Composer";
import { installComposerTransport, jsonResponse } from "../composer/support/composerTransport";
import { makeThread } from "./support/fakeCrewServer";
import { AskChief } from "./AskChief";

const owner = makeThread({ id: "lead" });
const life = (relation: string, archived_at: string | null = null) =>
  ({ parent_thread_id: "lead", relation, archived_at }) as ThreadLifecycle;
const child = makeThread({ id: "worker", lifecycle: life("crew") });
const ask = () => screen.getByRole("button", {name: "Ask Chief of Staff"});

afterEach(() => {
  useComposerChips.setState({ chips: {} });
  useUi.setState({ drafts: {} });
  useWorkspace.setState({ threads: {} });
  useConnection.setState({ crewPreview: false });
});

it("carries a removable citation into the verified parent without changing either draft", async () => {
  const user = userEvent.setup();
  useUi.setState({ drafts: { lead: "unsent", worker: "old" } });
  useWorkspace.setState({ threads: { lead: owner, worker: child } });
  window.location.hash = "#/threads/worker";
  render(<AskChief threadId="lead" sourceId="worker" label="Reviewer" detail="settings.ts" />);
  await user.click(ask());
  expect(window.location.hash).toBe("#/threads/lead");
  const chips = useComposerChips.getState().chips;
  expect(chips.lead).toEqual([{ id: expect.any(String), kind: "citation", threadId: "worker", text: "Reviewer · settings.ts" }]);
  useComposerChips.getState().remove("lead", chips.lead![0]!.id);
  expect(useComposerChips.getState().chips.lead).toEqual([]);
  expect(useUi.getState().drafts).toMatchObject({ lead: "unsent", worker: "old" });
});

it.each([
  ["missing", undefined],
  ["archived", { ...owner, lifecycle: life("fork", "2026-01-01") }],
  ["project removed", { ...owner, project_removed: true }],
  ["cross-project", { ...owner, project_id: "other" }],
  ["nested worker", { ...owner, lifecycle: life("subagent") }],
] as const)("disables an unverified %s destination", (_, parent) => {
  useWorkspace.setState({ threads: parent ? { lead: parent, worker: child } : { worker: child } });
  render(<AskChief threadId="lead" sourceId="worker" label="Reviewer" />);
  expect(ask()).toBeDisabled();
  expect(useComposerChips.getState().chips.lead).toBeUndefined();
});

it("posts literal worker names for admission and starts one unchanged parent run", async () => {
  const user = userEvent.setup();
  const transport = installComposerTransport({ threads: { lead: owner } });
  useConnection.setState({ crewPreview: true });
  useWorkspace.setState({ threads: { lead: owner } });
  const channel = "/api/crew/threads/lead/channel/post";
  transport.handle("POST", channel, () => jsonResponse({ thread_id: "lead", target: {kind: "cos_direct"}, stale_reasons: [] }));
  const prompt = "@Builder review this with @everyone";
  useUi.setState({ drafts: { lead: prompt } });
  render(<Composer thread={owner} engine={null} showContext />);
  await user.type(screen.getByRole("textbox"), "{Enter}");
  await waitFor(() => expect(transport.requestsFor("POST", "/api/threads/lead/runs")).toHaveLength(1));
  expect(transport.lastRequest("POST", "/api/threads/lead/runs")?.body).toEqual({ prompt });
  const posts = transport.requestsFor("POST", channel);
  expect(posts).toHaveLength(1);
  expect(posts[0]?.body).toMatchObject({ text: prompt, mode: "solo" });
  expect(posts[0]?.body).not.toHaveProperty("target_bot_id");
  expect(posts[0]?.body).not.toHaveProperty("reply_to_task_id");
  expect(transport.requestsFor("POST", /worker|fork/)).toHaveLength(0);
});
