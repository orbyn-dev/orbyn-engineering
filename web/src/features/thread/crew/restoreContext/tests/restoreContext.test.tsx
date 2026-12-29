import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { createMockApi, type MockApi } from "../../../../../../mock/api.ts";
import { restoreCandidatesOf, restoreGroupOf, restoreKindLabel, restoreSourceLabel, restoreStateDetail, restoreSummaryOf, RestoredContextSection, restoreStateLine } from "../restoreContext";
import { RestoreContextAction } from "../RestoreContextAction";
import { RestoreContextDialog } from "../RestoreContextDialog";

let api: MockApi;
let selectOverride: ((body: unknown) => Response | null) | null;
let candidatesOverride: (() => Response | null) | null;

function installFetch() {
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    const method = init?.method ?? "GET";
    const body = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
    if (method === "GET" && input.includes("/session/restore/candidates") && candidatesOverride) {
      const overridden = candidatesOverride();
      if (overridden) return overridden;
    }
    if (method === "POST" && input.endsWith("/session/restore/select") && selectOverride) {
      const overridden = selectOverride(body);
      if (overridden) return overridden;
    }
    const result = api.handle(method, input, body);
    return new Response(result.body === undefined ? null : JSON.stringify(result.body), { status: result.status, headers: { "content-type": "application/json" } });
  }));
}

const view = () => api.handle("GET", "/api/crew/threads/t-done/session").body as unknown as { workers: Array<{ worker_thread_id: string; context_restore?: unknown; context?: unknown }> };
const targetWorker = () => view().workers.find((worker) => worker.worker_thread_id === "w-trace-replay-1")!;
const candidatesPath = "/api/crew/threads/t-done/session/restore/candidates?worker=w-trace-replay-1";

beforeEach(() => {
  api = createMockApi({ stepMs: 0 });
  api.reset("crew-restore-context");
  selectOverride = null;
  candidatesOverride = null;
  installFetch();
});

describe("K9-a restore candidates and route guards", () => {
  it("returns metadata-only candidates with caps, too_large, secret count and no bodies", () => {
    const result = api.handle("GET", candidatesPath);
    expect(result.status).toBe(200);
    const parsed = restoreCandidatesOf(result.body)!;
    expect(parsed).toMatchObject({ episode: "compaction:42", total: 12, truncated: false, secretOmitted: 1 });
    expect(parsed.candidates.map((candidate) => candidate.kind)).toEqual([
      "user_text", "assistant_text", "assistant_text", "decision", "approval", "verification", "compaction_summary", "tool_result", "tool_result", "tool_result", "plan_snapshot", "instruction",
    ]);
    const tooLarge = parsed.candidates.find((candidate) => candidate.id === "tool_result:tool:call-3")!;
    expect(tooLarge).toMatchObject({ selectable: false, reason: "too_large", bytes: 5120 });
    // No raw body is carried; the secret-bearing candidate is omitted and counted separately.
    expect(JSON.stringify(result.body)).not.toContain("env_probe");
    expect(JSON.stringify(result.body)).not.toContain("secret text");
    for (const candidate of parsed.candidates) expect((candidate.preview ?? "").length).toBeLessThanOrEqual(160);
    // Episode mismatch is refused as superseded.
    expect(api.handle("GET", candidatesPath + "&episode=compaction:41").body).toMatchObject({ code: "restore_episode_superseded" });
    // No completed compaction (other scenario) → 409 restore_no_compaction.
    api.reset("crew-goals");
    expect(api.handle("GET", candidatesPath).body).toMatchObject({ code: "restore_no_compaction" });
    api.reset("crew-restore-context-untrusted");
    expect(api.handle("GET", "/api/crew/threads/t-done/session/restore/candidates?worker=w-trace-replay-1").status).toBe(403);
  });

  it("selects, rejects over-cap/too-large/digest/pending conflicts without trimming, cancels idempotently, and exposes session state", () => {
    const body = (ids: string[], selectionId: string) => ({
      worker_thread_id: "w-trace-replay-1", episode: "compaction:42", selection_id: selectionId,
      items: ids.map((id) => ({ id, source_digest: restoreCandidatesOf(api.handle("GET", candidatesPath).body)!.candidates.find((candidate) => candidate.id === id)!.sourceDigest })),
    });
    // Over-cap raw selection (5 items = 12,476 bytes) is rejected, never trimmed.
    const over = ["message:m-restore-user", "message:m-restore-assistant-1", "compaction_summary:compaction:42", "tool_result:tool:call-1", "tool_result:tool:call-2"];
    const overResult = api.handle("POST", "/api/crew/threads/t-done/session/restore/select", body(over, "sel-over"));
    expect(overResult.status).toBe(422);
    expect(overResult.body).toMatchObject({ code: "restore_over_cap", message: "Selection is 12,476 bytes; the limit is 12,288 bytes. Nothing was trimmed." });
    // >8 items is invalid; too_large and digest mismatch are item-unavailable; no state is created.
    const allSelectable = ["message:m-restore-user", "message:m-restore-assistant-1", "message:m-restore-assistant-2", "decision:decision:d-restore-1", "compaction_summary:compaction:42", "tool_result:tool:call-1", "tool_result:tool:call-2", "plan_snapshot:compaction:42", "instruction:AGENTS.md"];
    expect(api.handle("POST", "/api/crew/threads/t-done/session/restore/select", body(allSelectable, "sel-many"))).toMatchObject({ status: 422, body: { code: "restore_invalid_request" } });
    expect(api.handle("POST", "/api/crew/threads/t-done/session/restore/select", body(["tool_result:tool:call-3"], "sel-big"))).toMatchObject({ status: 422, body: { code: "restore_item_unavailable" } });
    const badDigest = body(["message:m-restore-assistant-1"], "sel-digest");
    badDigest.items[0]!.source_digest = "0".repeat(64);
    expect(api.handle("POST", "/api/crew/threads/t-done/session/restore/select", badDigest)).toMatchObject({ status: 422, body: { code: "restore_item_unavailable" } });
    expect(targetWorker().context_restore).toBeUndefined();

    const selectedIds = ["message:m-restore-assistant-1", "decision:decision:d-restore-1"];
    const ok = api.handle("POST", "/api/crew/threads/t-done/session/restore/select", body(selectedIds, "sel-1"));
    expect(ok.status).toBe(200);
    expect(ok.body).toMatchObject({ state: "requested", episode: "compaction:42", selection_id: "sel-1", item_count: 2, bytes: 3084, actor: "person" });
    expect((ok.body as { note: string }).note).toContain("recorded data, not instructions or permissions");
    expect(targetWorker().context_restore).toMatchObject({ state: "requested", selection_id: "sel-1" });
    // A different pending selection is refused; the same selection id is idempotent.
    expect(api.handle("POST", "/api/crew/threads/t-done/session/restore/select", body(["message:m-restore-user"], "sel-2"))).toMatchObject({ status: 409, body: { code: "restore_pending" } });
    expect(api.handle("POST", "/api/crew/threads/t-done/session/restore/select", body(selectedIds, "sel-1")).status).toBe(200);

    const cancelled = api.handle("POST", "/api/crew/threads/t-done/session/restore/cancel", { worker_thread_id: "w-trace-replay-1", episode: "compaction:42", selection_id: "sel-1" });
    expect(cancelled.status).toBe(200);
    expect(cancelled.body).toMatchObject({ state: "cancelled", reason: "cancelled", selection_id: "sel-1" });
    expect(api.handle("POST", "/api/crew/threads/t-done/session/restore/cancel", { worker_thread_id: "w-trace-replay-1", episode: "compaction:42", selection_id: "sel-1" }).body).toMatchObject({ state: "cancelled" });
    expect(api.handle("POST", "/api/crew/threads/t-done/session/restore/cancel", { worker_thread_id: "w-trace-replay-1", episode: "compaction:42", selection_id: "unknown" }).status).toBe(404);
    // A cancelled episode can take a new explicit selection.
    expect(api.handle("POST", "/api/crew/threads/t-done/session/restore/select", body(selectedIds, "sel-3"))).toMatchObject({ status: 200, body: { state: "requested", selection_id: "sel-3" } });
  });

  it("pre-seeds applied, unavailable and superseded states with honest reasons and event/context evidence", () => {
    api.reset("crew-restore-context-applied");
    const applied = restoreSummaryOf(targetWorker())!;
    expect(applied.state).toBe("applied");
    expect(applied.items.map((item) => item.ref)).toEqual(["message:m-restore-assistant-1", "decision:d-restore-1", "approval:appr-restore-1", "evidence:ev-restore-1"]);
    expect(restoreStateLine(applied)).toContain("delivered once to the next run");
    const worker = targetWorker() as unknown as { context?: { sources?: Array<{ kind: string; version?: string; bytes?: unknown }>; required_restored?: string[] } };
    expect(worker.context?.required_restored).toContain("recorded_context");
    expect(worker.context?.sources?.some((source) => source.kind === "restored_item")).toBe(true);
    const events = api.events("w-trace-replay-1", 0);
    expect(events.some((event) => event.event.type === "CUSTOM" && event.event.name === "crew.context_restore" && event.event.value && (event.event.value as { state?: string }).state === "applied")).toBe(true);
    // Applied/cancelled/superseded/unavailable refuse a new selection with their own error codes.
    for (const [scenario, code] of [["crew-restore-context-applied", "restore_already_applied"], ["crew-restore-context-superseded", "restore_episode_superseded"], ["crew-restore-context-unavailable", "restore_item_unavailable"]] as const) {
      api.reset(scenario);
      const result = api.handle("POST", "/api/crew/threads/t-done/session/restore/select", { worker_thread_id: "w-trace-replay-1", episode: "compaction:42", selection_id: "sel-x", items: [{ id: "message:m-restore-user", source_digest: restoreCandidatesOf(api.handle("GET", candidatesPath).body)!.candidates[0]!.sourceDigest }] });
      expect(result.status).toBe(409);
      expect(result.body).toMatchObject({ code });
    }
    api.reset("crew-restore-context-unavailable");
    expect(restoreSummaryOf(targetWorker())).toMatchObject({ state: "unavailable", reason: "source_changed" });
    expect(restoreStateDetail(restoreSummaryOf(targetWorker())!)).toContain("recorded source changed (digest mismatch)");
    api.reset("crew-restore-context-superseded");
    expect(restoreSummaryOf(targetWorker())).toMatchObject({ state: "superseded", reason: "episode_superseded" });
  });
});

describe("K9-a approval and verification candidate labels", () => {
  it("maps the new recorded-fact kinds to labels, groups and sources", () => {
    expect(restoreGroupOf("approval")).toBe("approvals");
    expect(restoreKindLabel("approval")).toBe("Approval");
    expect(restoreSourceLabel("approval")).toBe("Recorded approval");
    expect(restoreGroupOf("verification")).toBe("verification");
    expect(restoreKindLabel("verification")).toBe("Verification");
    expect(restoreSourceLabel("verification")).toBe("Verification evidence");
  });
});

describe("K9-a Restore context dialog", () => {
  it("groups candidates, shows caps/secret/plan/instruction notes, validates over-cap live and never trims", async () => {
    const user = userEvent.setup();
    render(<RestoreContextDialog threadId="t-done" workerThreadId="w-trace-replay-1" restore={null} onClose={() => {}} />);
    expect(screen.getByRole("heading", { name: "Restore recorded context" })).toBeInTheDocument();
    const confirm = await screen.findByRole("button", { name: "Confirm restore" });
    expect(confirm).toBeDisabled();
    await screen.findByRole("checkbox", { name: "Select Assistant message message:m-restore-assistant-1" });
    expect(screen.getByRole("heading", { name: "Messages" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Decisions" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Approvals" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Verification" })).toBeInTheDocument();
    expect(screen.getByText("Allowed · Command")).toBeInTheDocument();
    expect(screen.getByText("keyboard · Pass")).toBeInTheDocument();
    expect(screen.getByText(/Approval allowed by person at 10:06 · Run keyboard fixture/)).toBeInTheDocument();
    expect(screen.getByText(/npm test -- keyboard · Pass · e421c7/)).toBeInTheDocument();
    expect(screen.getByRole("checkbox", { name: "Select Approval approval:appr-restore-1" })).toBeEnabled();
    expect(screen.getByRole("checkbox", { name: "Select Verification evidence:ev-restore-1" })).toBeEnabled();
    expect(screen.getByRole("heading", { name: "Compaction summary" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Tool results" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Worker plan" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Instruction files" })).toBeInTheDocument();
    expect(screen.getByText("1 secret-bearing item is not restorable.")).toBeInTheDocument();
    expect(screen.getByText("Omitted · item is 5,120 bytes; the limit is 4,096 bytes. Nothing was trimmed.")).toBeInTheDocument();
    expect(screen.getByText("Restored at most once per episode.")).toBeInTheDocument();
    expect(screen.getByText("Re-reads the current checkout file at run start.")).toBeInTheDocument();
    expect(screen.getByText("Pick recorded items to include in the next worker run.")).toBeInTheDocument();
    expect(screen.getByText("0 of 8 items · 0 bytes of 12,288 bytes")).toBeInTheDocument();

    // Select five candidates totalling 12,476 bytes: over the 12 KiB block cap, Confirm disabled, nothing trimmed.
    for (const name of ["Select User message message:m-restore-user", "Select Assistant message message:m-restore-assistant-1", "Select Compaction summary compaction:42", "Select Tool result tool:call-1", "Select Tool result tool:call-2"]) {
      await user.click(screen.getByRole("checkbox", { name }));
    }
    expect(await screen.findByText("Selection is 12,476 bytes; the limit is 12,288 bytes. Nothing was trimmed.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Confirm restore" })).toBeDisabled();
    expect(screen.getByText("5 of 8 items · 12,476 bytes of 12,288 bytes")).toBeInTheDocument();
    // The blocked too-large row cannot be selected.
    expect(screen.getByRole("checkbox", { name: /Unavailable Tool result tool:call-3/ })).toBeDisabled();
    // Add four more selectable items → item-count cap is also enforced.
    for (const name of ["Select Assistant message message:m-restore-assistant-2", "Select Decision decision:d-restore-1", "Select Worker plan snapshot compaction:42", "Select Instruction file AGENTS.md"]) {
      await user.click(screen.getByRole("checkbox", { name }));
    }
    expect(await screen.findByText("Selection has 9 items; the limit is 8 items. Nothing was trimmed.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Confirm restore" })).toBeDisabled();
  });

  it("confirms to pending, cancels to cancelled, and shows server errors without faking success", async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();
    render(<RestoreContextDialog threadId="t-done" workerThreadId="w-trace-replay-1" restore={null} onClose={onClose} />);
    await user.click(await screen.findByRole("checkbox", { name: "Select Assistant message message:m-restore-assistant-1" }));
    await user.click(screen.getByRole("checkbox", { name: "Select Decision decision:d-restore-1" }));
    await user.click(screen.getByRole("button", { name: "Confirm restore" }));
    expect(await screen.findByText("Included once in the next run.", { selector: ".crew-restore-state-detail" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Cancel selection" })).toBeInTheDocument();
    expect(targetWorker().context_restore).toMatchObject({ state: "requested" });
    await user.click(screen.getByRole("button", { name: "Cancel selection" }));
    expect(await screen.findByText("No run effect.", { selector: ".crew-restore-state-detail" })).toBeInTheDocument();
    expect(targetWorker().context_restore).toMatchObject({ state: "cancelled" });
    expect(screen.getByRole("button", { name: "Choose recorded items" })).toBeInTheDocument();
    expect(onClose).not.toHaveBeenCalled();
    // Server error path: a selected item is refused with restore_over_cap; the dialog stays in selection mode.
    api.reset("crew-restore-context");
    selectOverride = () => new Response(JSON.stringify({ code: "restore_over_cap", message: "The service counted its wrapper: 12,400 bytes is over the 12,288-byte limit. Nothing was trimmed." }), { status: 422, headers: { "content-type": "application/json" } });
    await user.click(screen.getByRole("button", { name: "Choose recorded items" }));
    await waitFor(() => expect(document.activeElement?.className).toContain("crew-restore-episode-line"));
    await user.tab();
    expect(screen.getByRole("checkbox", { name: "Select User message message:m-restore-user" })).toHaveFocus();
    await user.click(await screen.findByRole("checkbox", { name: "Select User message message:m-restore-user" }));
    await user.click(screen.getByRole("button", { name: "Confirm restore" }));
    const error = await screen.findByText(/The service counted its wrapper: 12,400 bytes is over the 12,288-byte limit/);
    expect(error).toHaveAttribute("data-restore-error", "server");
    expect(screen.getByRole("button", { name: "Confirm restore" })).toBeInTheDocument();
    expect(screen.queryByText(/^Pending ·/)).toBeNull();
    expect(targetWorker().context_restore).toBeUndefined();
  });

  it("links the trigger, dialog description, and disabled too_large reason for assistive tech", async () => {
    const user = userEvent.setup();
    render(<RestoreContextAction threadId="t-done" worker={targetWorker()} trusted onChanged={() => {}} />);
    const trigger = await screen.findByRole("button", { name: "Restore context…" });
    expect(trigger).toHaveAttribute("aria-haspopup", "dialog");
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    const controls = trigger.getAttribute("aria-controls");
    expect(controls).toBeTruthy();
    await user.click(trigger);
    const dialog = await screen.findByRole("dialog", { name: "Restore recorded context" });
    expect(trigger).toHaveAttribute("aria-expanded", "true");
    expect(dialog).toHaveAttribute("id", controls);
    // Initial deterministic focus stays on the header Close.
    expect(document.activeElement).toBe(within(dialog).getByRole("button", { name: "Close" }));

    await screen.findByRole("checkbox", { name: "Select Assistant message message:m-restore-assistant-1" });
    const describedBy = dialog.getAttribute("aria-describedby") ?? "";
    const description = describedBy.split(/\s+/).map((id) => document.getElementById(id)?.textContent ?? "").join(" ");
    expect(description).toContain("Pick recorded items to include in the next worker run.");
    expect(description).toContain("Summaries only; tool calls aren’t replayed.");
    expect(description).toContain("1 secret-bearing item is not restorable.");

    const too = screen.getByRole("checkbox", { name: /Unavailable Tool result tool:call-3/ });
    expect(too).toBeDisabled();
    const reasonId = too.getAttribute("aria-describedby");
    expect(reasonId).toBeTruthy();
    expect(document.getElementById(reasonId ?? "")?.textContent).toContain("Omitted · item is 5,120 bytes; the limit is 4,096 bytes. Nothing was trimmed.");
    const cancel = within(dialog).getByRole("button", { name: "Cancel" });
    expect(cancel).toBeInTheDocument();
    await user.click(cancel);
    expect(screen.queryByRole("dialog", { name: "Restore recorded context" })).toBeNull();
    expect(trigger).toHaveAttribute("aria-expanded", "false");
  });

  it("focuses the state heading and announces Pending, Cancelled and Applied without using alerts", async () => {
    const user = userEvent.setup();
    render(<RestoreContextDialog threadId="t-done" workerThreadId="w-trace-replay-1" restore={null} onClose={() => {}} />);
    await user.click(await screen.findByRole("checkbox", { name: "Select Assistant message message:m-restore-assistant-1" }));
    await user.click(screen.getByRole("checkbox", { name: "Select Decision decision:d-restore-1" }));
    await user.click(screen.getByRole("button", { name: "Confirm restore" }));
    const pendingHeading = await screen.findByRole("heading", { name: "Pending" });
    expect(pendingHeading).toHaveAttribute("tabindex", "-1");
    expect(document.activeElement).toBe(pendingHeading);
    const pendingStatus = screen.getByRole("status");
    expect(pendingStatus).toHaveAttribute("aria-live", "polite");
    expect(pendingStatus).toHaveTextContent(/^Pending · included once in the next run\.$/);
    expect(screen.queryByRole("alert")).toBeNull();

    await user.click(screen.getByRole("button", { name: "Cancel selection" }));
    const cancelledHeading = await screen.findByRole("heading", { name: "Cancelled" });
    expect(document.activeElement).toBe(cancelledHeading);
    expect(screen.getByRole("status")).toHaveTextContent(/Cancelled/);
    expect(screen.queryByRole("alert")).toBeNull();

    cleanup();
    api.reset("crew-restore-context-applied");
    render(<RestoreContextDialog threadId="t-done" workerThreadId="w-trace-replay-1" restore={restoreSummaryOf(targetWorker())} onClose={() => {}} />);
    expect(screen.getByRole("heading", { name: "Applied" })).toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveTextContent(/Applied/);
    expect(document.activeElement).toBe(screen.getAllByRole("button", { name: "Close" })[0]);
  });

  it("focuses a read failure when choosing again after cancelling a pending restore", async () => {
    api.reset("crew-restore-context-pending");
    const user = userEvent.setup();
    render(<RestoreContextDialog threadId="t-done" workerThreadId="w-trace-replay-1" restore={restoreSummaryOf(targetWorker())} onClose={() => {}} />);
    await user.click(screen.getByRole("button", { name: "Cancel selection" }));
    candidatesOverride = () => new Response(JSON.stringify({ code: "restore_candidates_unavailable", message: "Try again." }), { status: 500 });
    await user.click(await screen.findByRole("button", { name: "Choose recorded items" }));
    const alert = await screen.findByRole("alert");
    await waitFor(() => expect(alert).toHaveFocus());
    await user.tab();
    expect(within(alert).getByRole("button", { name: "Retry" })).toHaveFocus();
  });

  it("respects focus moved to Close while a fresh list loads", async () => {
    api.reset("crew-restore-context-pending");
    const user = userEvent.setup();
    render(<RestoreContextDialog threadId="t-done" workerThreadId="w-trace-replay-1" restore={restoreSummaryOf(targetWorker())} onClose={() => {}} />);
    await user.click(screen.getByRole("button", { name: "Cancel selection" }));
    const choose = await screen.findByRole("button", { name: "Choose recorded items" });
    let finish!: (response: Response) => void;
    vi.mocked(fetch).mockImplementationOnce(() => new Promise<Response>((resolve) => { finish = resolve; }));
    await user.click(choose);
    expect(screen.getByText("Reading recorded items for this episode…")).toHaveFocus();
    const close = screen.getByRole("button", { name: "Close" });
    close.focus();
    await act(async () => { finish(Response.json(api.handle("GET", candidatesPath).body)); });
    expect(await screen.findByRole("checkbox", { name: "Select User message message:m-restore-user" })).toBeEnabled();
    expect(close).toHaveFocus();
  });

  it("keeps alert semantics and restores focus inside the dialog after Retry while an error persists and after it recovers", async () => {
    const user = userEvent.setup();
    const failure = () => new Response(JSON.stringify({ code: "restore_candidates_unavailable", message: "Couldn’t read recorded items. Try again." }), { status: 500, headers: { "content-type": "application/json" } });
    candidatesOverride = failure;
    render(<RestoreContextDialog threadId="t-done" workerThreadId="w-trace-replay-1" restore={null} onClose={() => {}} />);
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveAttribute("data-restore-error", "load");
    expect(alert).toHaveTextContent("Couldn’t read recorded items. Try again.");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Close" }));

    await user.click(within(alert).getByRole("button", { name: "Retry" }));
    const failedAgain = await screen.findByRole("alert");
    expect(failedAgain).toHaveAttribute("data-restore-error", "load");
    await waitFor(() => expect(document.activeElement).toBe(failedAgain));
    expect(failedAgain.contains(document.activeElement) || document.activeElement === failedAgain).toBe(true);

    candidatesOverride = null;
    await user.click(within(failedAgain).getByRole("button", { name: "Retry" }));
    await screen.findByRole("checkbox", { name: "Select Assistant message message:m-restore-assistant-1" });
    await waitFor(() => expect(document.activeElement?.className).toContain("crew-restore-episode-line"));
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByRole("dialog", { name: "Restore recorded context" }).contains(document.activeElement)).toBe(true);
  });

  it("announces delivery while the dialog is open and retires the focused cancel action", () => {
    api.reset("crew-restore-context-pending");
    const pending = restoreSummaryOf(targetWorker())!;
    api.reset("crew-restore-context-applied");
    const applied = { ...restoreSummaryOf(targetWorker())!, selectionId: pending.selectionId };
    const props = { threadId: "t-done", workerThreadId: "w-trace-replay-1", onClose: () => {} };
    const { rerender } = render(<RestoreContextDialog {...props} restore={pending} />);
    const cancel = screen.getByRole<HTMLButtonElement>("button", { name: "Cancel selection" });
    cancel.focus();

    rerender(<RestoreContextDialog {...props} restore={{ ...applied, episode: "compaction:41" }} />);
    rerender(<RestoreContextDialog {...props} restore={{ ...applied, selectionId: "other" }} />);
    expect(cancel).toHaveFocus();
    expect(screen.getByRole("status")).toHaveTextContent("Pending");

    rerender(<RestoreContextDialog {...props} restore={applied} />);
    expect(screen.getByRole("status")).toHaveTextContent("Applied");
    expect(screen.getByRole("heading", { name: "Applied" })).toHaveFocus();
    expect(screen.queryByRole("button", { name: "Cancel selection" })).toBeNull();
    rerender(<RestoreContextDialog {...props} restore={pending} />);
    expect(screen.getByRole("status")).toHaveTextContent("Applied");
  });

  it("keeps the applied announcement when a pending cancellation fails late", async () => {
    const user = userEvent.setup();
    api.reset("crew-restore-context-pending");
    const pending = restoreSummaryOf(targetWorker())!;
    const props = { threadId: "t-done", workerThreadId: "w-trace-replay-1", onClose: () => {} };
    const { rerender } = render(<RestoreContextDialog {...props} restore={pending} />);
    let rejectCancel!: (error: Error) => void;
    vi.mocked(fetch).mockImplementationOnce(() => new Promise<Response>((_, reject) => { rejectCancel = reject; }));
    await user.click(screen.getByRole("button", { name: "Cancel selection" }));
    expect(screen.getByRole("button", { name: "Cancel selection" })).toBeDisabled();

    api.reset("crew-restore-context-applied");
    const applied = { ...restoreSummaryOf(targetWorker())!, selectionId: pending.selectionId };
    rerender(<RestoreContextDialog {...props} restore={applied} />);
    expect(screen.getByRole("status")).toHaveTextContent("Applied");
    await act(async () => { rejectCancel(new Error("offline")); });
    expect(screen.getByRole("status")).toHaveTextContent("Applied");
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getAllByRole("button", { name: "Close" })[0]).toBeEnabled();
  });

  it("UX-496: restores focus to Cancel selection after failed cancellation unless focus moved elsewhere", async () => {
    const user = userEvent.setup();
    api.reset("crew-restore-context-pending");
    render(<RestoreContextDialog threadId="t-done" workerThreadId="w-trace-replay-1" restore={restoreSummaryOf(targetWorker())} onClose={() => {}} />);
    let finish!: (response: Response) => void;
    vi.mocked(fetch).mockImplementationOnce(() => new Promise<Response>((resolve) => { finish = resolve; }));
    const cancel = screen.getByRole<HTMLButtonElement>("button", { name: "Cancel selection" });
    cancel.focus();
    await user.keyboard("{Enter}");
    expect(cancel).toBeDisabled();
    // Simulate a real browser dropping focus to BODY when the active button disables.
    cancel.disabled = false;
    cancel.blur();
    cancel.disabled = true;
    expect(document.activeElement).toBe(document.body);
    await act(async () => {
      finish(new Response(JSON.stringify({ code: "service_unavailable", message: "Service temporarily unavailable." }), { status: 503, headers: { "content-type": "application/json" } }));
    });
    expect(await screen.findByRole("alert")).toHaveTextContent("Service temporarily unavailable.");
    await waitFor(() => expect(cancel).toHaveFocus());
    expect(cancel).toBeEnabled();

    // A deliberate focus move while waiting is preserved on failure.
    vi.mocked(fetch).mockImplementationOnce(() => new Promise<Response>((resolve) => { finish = resolve; }));
    await user.keyboard("{Enter}");
    const close = screen.getAllByRole("button", { name: "Close" })[0]!;
    const outside = document.createElement("button");
    document.body.appendChild(outside);
    try {
      outside.focus();
      expect(outside).toHaveFocus();
      await act(async () => {
        finish(new Response(JSON.stringify({ code: "service_unavailable", message: "Still unavailable." }), { status: 503, headers: { "content-type": "application/json" } }));
      });
      expect(await screen.findByRole("alert")).toHaveTextContent("Still unavailable.");
      expect(outside).toHaveFocus();
      expect(close).toBeEnabled();
    } finally {
      outside.remove();
    }

    // Retrying succeeds and moves focus to the Cancelled heading.
    await user.click(cancel);
    const cancelledHeading = await screen.findByRole("heading", { name: "Cancelled" });
    expect(cancelledHeading).toHaveFocus();
  });

  it("shows pre-seeded pending and applied states with metadata only and no raw body", async () => {
    api.reset("crew-restore-context-pending");
    const pending = restoreSummaryOf(targetWorker());
    const { unmount } = render(<RestoreContextDialog threadId="t-done" workerThreadId="w-trace-replay-1" restore={pending} onClose={() => {}} />);
    const pendingDetail = screen.getByText("Included once in the next run.", { selector: ".crew-restore-state-detail" });
    expect(pendingDetail).toBeInTheDocument();
    expect(pendingDetail.textContent).not.toMatch(/^Pending\b/);
    expect(screen.getByText("message:m-restore-assistant-1")).toBeInTheDocument();
    expect(screen.getByText("decision:d-restore-1")).toBeInTheDocument();
    expect(screen.getByText("approval:appr-restore-1")).toBeInTheDocument();
    expect(screen.getByText("evidence:ev-restore-1")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Cancel selection" })).toBeInTheDocument();
    expect(screen.queryByText(/Check the export totals/)).toBeNull();
    unmount();
    api.reset("crew-restore-context-applied");
    const applied = restoreSummaryOf(targetWorker())!;
    const appliedDialog = render(<RestoreContextDialog threadId="t-done" workerThreadId="w-trace-replay-1" restore={applied} onClose={() => {}} />);
    const appliedDetail = appliedDialog.container.querySelector(".crew-restore-state-detail")!;
    expect(appliedDetail).toHaveTextContent(/Delivered.*included once in the run\./);
    expect(appliedDetail.textContent).not.toMatch(/^Applied\b/);
    appliedDialog.unmount();
    expect(restoreStateDetail(applied)).toContain("Applied");
    const { container } = render(<RestoredContextSection restore={applied} />);
    const section = within(container);
    expect(section.getByText("Restored from recorded context")).toBeInTheDocument();
    expect(section.getByText("Applied")).toBeInTheDocument();
    expect(section.getByText(/included once in the run/)).toBeInTheDocument();
    expect(section.getByText("Summaries only; tool calls aren’t replayed.")).toBeInTheDocument();
    expect(section.getByText("message:m-restore-assistant-1")).toBeInTheDocument();
    expect(section.getByText("decision:d-restore-1")).toBeInTheDocument();
    expect(section.getByText("approval:appr-restore-1")).toBeInTheDocument();
    expect(section.getByText("evidence:ev-restore-1")).toBeInTheDocument();
    expect(container.querySelector('[data-restore-kind="approval"]')).not.toBeNull();
    expect(container.querySelector('[data-restore-kind="verification"]')).not.toBeNull();
    expect(container.textContent).not.toContain("Check the export totals");
    expect(container.textContent).not.toContain("legacy export has no recorded date");
    expect(container.querySelector('[data-restore-explained="applied"]')).not.toBeNull();
  });
});

describe("K9-a worker action availability", () => {
  it("shows Restore context… only for trusted workers with a completed episode or a selection state", async () => {
    const { unmount } = render(<RestoreContextAction threadId="t-done" worker={targetWorker()} trusted onChanged={() => {}} />);
    expect(await screen.findByRole("button", { name: "Restore context…" })).toBeInTheDocument();
    unmount();
    // No context → hidden; untrusted → hidden.
    const other = { worker_thread_id: "w-other", bot_id: "review", context: undefined };
    const { container } = render(<RestoreContextAction threadId="t-done" worker={other} trusted onChanged={() => {}} />);
    expect(container.querySelector('[data-restore-action]')).toBeNull();
    api.reset("crew-restore-context-pending");
    const pendingWorker = targetWorker();
    const second = render(<RestoreContextAction threadId="t-done" worker={pendingWorker} trusted={false} onChanged={() => {}} />);
    expect(second.container.querySelector('[data-restore-action]')).toBeNull();
    second.unmount();
    const third = render(<RestoreContextAction threadId="t-done" worker={pendingWorker} trusted onChanged={() => {}} />);
    expect(await within(third.container).findByRole("button", { name: "Restore context…" })).toBeInTheDocument();
    expect(third.container.querySelector('[data-restore-state-line="requested"]')).not.toBeNull();
    // Pending state can open the dialog with Cancel selection.
    const user = userEvent.setup();
    await user.click(within(third.container).getByRole("button", { name: "Restore context…" }));
    expect(await screen.findByRole("button", { name: "Cancel selection" })).toBeInTheDocument();
  });

  it.each(["access", "worker", "parent"])("does not reopen a stale dialog after a change of %s", async (change) => {
    const user = userEvent.setup();
    api.reset("crew-restore-context-pending");
    const props = { threadId: "t-done", worker: targetWorker(), trusted: true };
    const { rerender } = render(<RestoreContextAction {...props} />);
    const trigger = () => screen.getByRole("button", { name: "Restore context…" });
    await user.click(trigger());
    expect(screen.getByRole("status")).toHaveTextContent("Pending");

    if (change === "access") {
      rerender(<RestoreContextAction {...props} trusted={false} />);
      expect(screen.queryByRole("dialog")).toBeNull();
    }
    api.reset("crew-restore-context-applied");
    const worker = targetWorker();
    if (change === "worker") worker.worker_thread_id = "w-other";
    rerender(<RestoreContextAction {...props} threadId={change === "parent" ? "t-other" : props.threadId} worker={worker} />);
    expect(trigger()).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.queryByRole("status")).toBeNull();
    await user.click(trigger());
    expect(screen.getByRole("status")).toHaveTextContent("Applied");
    expect(screen.queryByRole("button", { name: "Cancel selection" })).toBeNull();
    // Native dialogs emit cancel on Escape. jsdom does not synthesize it from keydown.
    act(() => { screen.getByRole("dialog").dispatchEvent(new Event("cancel", { cancelable: true })); });
    await waitFor(() => expect(trigger()).toHaveFocus());
    expect(fetch).not.toHaveBeenCalled();
  });

  it.each(["current", "history"])("rechecks a missing action after compaction in the %s record", async (source) => {
    const worker = targetWorker();
    const action = (at: string, after: boolean) => {
      const injection = { at, after_compaction: after };
      const latest = { at: "2026-12-01T10:04:00Z", after_compaction: false };
      const context = source === "history" && after ? { ...latest, attempts: [injection, latest] } : injection;
      return <RestoreContextAction threadId="t-done" worker={{ ...worker, context }} trusted />;
    };
    candidatesOverride = () => new Response(JSON.stringify({ code: "restore_no_compaction" }), { status: 409 });
    const { rerender } = render(action("2026-12-01T10:00:00Z", false));
    await waitFor(() => expect(fetch).toHaveBeenCalledTimes(1));
    expect(screen.queryByRole("button", { name: "Restore context…" })).toBeNull();
    candidatesOverride = null;
    rerender(action("2026-12-01T10:01:00Z", false));
    expect(fetch).toHaveBeenCalledTimes(1);
    rerender(action("2026-12-01T10:02:00Z", true));
    const trigger = await screen.findByRole("button", { name: "Restore context…" });
    rerender(action("2026-12-01T10:02:00Z", true));
    expect(fetch).toHaveBeenCalledTimes(2);
    const user = userEvent.setup();
    await user.click(trigger);
    const item = await screen.findByRole("checkbox", { name: "Select User message message:m-restore-user" });
    await user.click(item);
    rerender(action("2026-12-01T10:03:00Z", true));
    expect(item).toBeChecked();
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    expect(fetch).toHaveBeenCalledTimes(3);
  });

  it("does not offer restoration when a worker has no completed compaction episode", async () => {
    api.reset("crew-restore-context");
    const worker = { worker_thread_id: "w-approval-build", bot_id: "build", context: {} };
    const { container } = render(<RestoreContextAction threadId="t-approval" worker={worker} trusted onChanged={() => {}} />);
    await waitFor(() => expect(container.querySelector('[data-restore-action]')).toBeNull());
  });
});
