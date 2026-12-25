import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { useConnection } from "../../../product/state/connection";
import { installMockFetch } from "../../../test-support";
import { addReviewLane, bodyOf, REASON_MAX, validTaskId, writesApi } from "./api";
import { CHECK_THE_TASK, failureText, runWrite, useWrites } from "./store";
import { ConfirmWrite, WriteStatus } from "./TaskWrite";

let mock: MockApi;
beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(new Date("2026-11-07T15:00:00Z"));
  mock = installMockFetch();
  useConnection.setState({ remote: false });
  useWrites.setState({ ops: {} });
  window.location.hash = "";
});
afterEach(() => vi.useRealTimers());

const fetched = () => vi.mocked(fetch).mock.calls;
const posts = () => fetched().filter(([, init]) => init?.method === "POST");

/** Holds every write until `release` is called, to see the busy state. */
function hold() {
  const real = vi.mocked(fetch).getMockImplementation()!;
  let release: () => void = () => undefined;
  const gate = new Promise<void>((resolve) => (release = resolve));
  vi.mocked(fetch).mockImplementation(async (input, init) => {
    if (init?.method === "POST") await gate;
    return real(input, init);
  });
  return release;
}

describe("the body of a write", () => {
  it("is nothing without a reason, and a trimmed reason of at most 200 characters", () => {
    expect(bodyOf("")).toBeUndefined();
    expect(bodyOf("   ")).toBeUndefined();
    expect(bodyOf("  too slow ")).toEqual({ reason: "too slow" });
    expect(bodyOf("x".repeat(300))).toEqual({ reason: "x".repeat(200) });
  });
});

describe("each guard on its own", () => {
  it("runWrite called twice for one task sends one POST", async () => {
    mock.reset("crew");
    const release = hold();
    const first = runWrite("cancel", "b-running", "");
    const second = runWrite("cancel", "b-running", "");
    release();
    await Promise.all([first, second]);
    expect(posts()).toHaveLength(1);
  });

  it("runWrite called for a re-run of two different tasks sends one POST while the first runs", async () => {
    mock.reset("crew");
    const release = hold();
    const first = runWrite("rerun", "b-pass1", "");
    const second = runWrite("rerun", "b-pass2", "");
    release();
    await Promise.all([first, second]);
    expect(posts()).toHaveLength(1);
    // A cancel of another task is not held back by a re-run.
    const release2 = hold();
    const third = runWrite("rerun", "b-pass1", "");
    const cancel = runWrite("cancel", "b-running", "");
    release2();
    await Promise.all([third, cancel]);
    expect(posts().map(([url]) => String(url))).toEqual(["/api/crew/tasks/b-pass1/rerun-checks", "/api/crew/tasks/b-pass1/rerun-checks", "/api/crew/tasks/b-running/cancel"]);
  });

  it("the confirm handler called twice in one tick confirms once", () => {
    const onConfirm = vi.fn();
    render(<ConfirmWrite kind="cancel" name="A task" onClose={() => undefined} onConfirm={onConfirm} />);
    const button = screen.getByRole("button", { name: "Cancel task" });
    fireEvent.click(button);
    fireEvent.click(button);
    expect(onConfirm).toHaveBeenCalledTimes(1);
  });

  it("opens with Not now focused, so an Enter pressed at once closes without confirming", async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();
    const onConfirm = vi.fn();
    render(<ConfirmWrite kind="cancel" name="A task" onClose={onClose} onConfirm={onConfirm} />);
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Not now" }));
    await user.keyboard("{Enter}");
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onConfirm).not.toHaveBeenCalled();
  });

  it("caps the reason input at REASON_MAX characters", () => {
    render(<ConfirmWrite kind="cancel" name="A task" onClose={() => undefined} onConfirm={() => undefined} />);
    const field = screen.getByRole("textbox", { name: /Reason/ });
    expect(field).toHaveAttribute("maxlength", String(REASON_MAX));
  });
});

it.each([true, false])("leaves a lost cancel reply unconfirmed after reconnect (service received it: %s)", async (received) => {
  mock.reset("crew");
  const real = vi.mocked(fetch).getMockImplementation()!;
  let applied = false;
  vi.mocked(fetch).mockImplementation(async (input, init) => {
    if (init?.method !== "POST") return real(input, init);
    if (received) applied = (await real(input, init)).ok;
    throw new TypeError("Connection lost");
  });
  const refresh = vi.fn();
  const cancel = runWrite("cancel", "b-running", "", refresh);
  useConnection.getState().setOffline(true);
  await cancel;
  useConnection.getState().setOffline(false);
  window.dispatchEvent(new Event("online"));

  expect(applied).toBe(received);
  expect(posts()).toHaveLength(1);
  expect(refresh).toHaveBeenCalledTimes(1);
  render(<WriteStatus id="b-running" op={useWrites.getState().ops["b-running"]} />);
  expect(screen.getByRole("alert")).toHaveTextContent("We couldn’t confirm whether the task stopped.");
  expect(screen.getByRole("alert")).toHaveTextContent(CHECK_THE_TASK);
});

describe("cancel 502 failureText and CHECK_THE_TASK", () => {
  it("preserves the service's two known engine_unavailable 502 messages as-is", () => {
    expect(failureText("cancel", 502, "engine_unavailable", "The task was not cancelled. Try again.")).toBe("The task was not cancelled. Try again.");
    expect(failureText("cancel", 502, "engine_unavailable", "The task is cancelled, but its worker could not be stopped. Try again.")).toBe(
      "The task is cancelled, but its worker could not be stopped. Try again.",
    );
  });

  it.each([
    ["unknown engine_unavailable message", "engine_unavailable", "The engine said something else."],
    ["another 502 code", "bad_gateway", "The task was not cancelled. Try again."],
    ["empty message", "", ""],
  ])("returns CHECK_THE_TASK for %s and never claims cancelled/not cancelled", (_label, code, message) => {
    const text = failureText("cancel", 502, code, message);
    expect(text).toBe(CHECK_THE_TASK);
    expect(text).toBe("Check the task’s state before trying again.");
    expect(text).not.toMatch(/cancelled/i);
  });

  it("records CHECK_THE_TASK when runWrite cancel receives an unrecognized 502", async () => {
    mock.reset("crew");
    const real = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (input, init) =>
      init?.method === "POST"
        ? new Response("<html><body>Bad Gateway</body></html>", { status: 502, headers: { "Content-Type": "text/html" } })
        : real(input, init),
    );
    await runWrite("cancel", "b-running", "");
    expect(useWrites.getState().ops["b-running"]).toMatchObject({
      kind: "cancel",
      phase: "failed",
      status: 502,
      message: CHECK_THE_TASK,
    });
  });
});

describe("a task id that would change the route", () => {
  it.each(["..", ".", "a/b", "a?b", "a#b", "", ".hidden", "x".repeat(97), "a b", "a%2Fb"])("is refused before any request: %j", async (id) => {
    expect(validTaskId(id)).toBe(false);
    mock.reset("crew");
    await runWrite("cancel", id, "");
    await runWrite("rerun", id, "");
    expect(fetched()).toHaveLength(0);
    expect(useWrites.getState().ops[id]).toMatchObject({ phase: "failed", message: "That task’s id is not valid." });
    useWrites.setState({ ops: {} });
  });

  it("accepts the ids the service accepts", () => {
    for (const id of ["b-running", "task_1", "a:b", "x.y", "A1", "x".repeat(96)]) expect(validTaskId(id)).toBe(true);
  });

  it("rejects Promises asynchronously instead of throwing synchronously on invalid writesApi and addReviewLane inputs", async () => {
    await expect(writesApi.cancel("../bad", "")).rejects.toMatchObject({ code: "invalid" });
    await expect(writesApi.retry("../bad")).rejects.toMatchObject({ code: "invalid" });
    await expect(writesApi.reassign("../bad", "claude")).rejects.toMatchObject({ code: "invalid" });
    await expect(writesApi.rerun("../bad", "")).rejects.toMatchObject({ code: "invalid" });
    await expect(writesApi.prove("../bad")).rejects.toMatchObject({ code: "invalid" });
    await expect(addReviewLane("../bad", { lane: "security" })).rejects.toMatchObject({ code: "invalid" });
    await expect(addReviewLane("b-running", { lane: "BAD!" })).rejects.toMatchObject({ code: "invalid" });
    expect(fetched()).toHaveLength(0);
  });
});
