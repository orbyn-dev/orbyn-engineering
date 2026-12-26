import { afterEach, expect, it, vi } from "vitest";
import { api, ApiFailure } from "../../../api/client";
import type { QueuedMessage, Thread } from "../../../api/types";
import { useUi } from "../../../product/state/ui";
import { sourceOf } from "../snapshotFixture.test-support";
import { snapshotSubmission } from "./retry";

const thread = { id: "t1" } as Thread;
const shot = () => ({ file: new File(["one"], "one.png"), source: sourceOf({ accessible_text: "private" }) });

afterEach(() => {
  vi.restoreAllMocks();
  useUi.setState({ snapshotIncludeAccessibility: false });
});

it("replays exactly the reviewed queue, then releases the retry key", async () => {
  const shots = [shot(), shot()];
  const queue = vi.spyOn(api, "enqueue").mockRejectedValueOnce(new ApiFailure("timeout", "Timeout", 408))
    .mockResolvedValue({} as QueuedMessage);
  const review = (mode: "solo" | "team" = "team") => snapshotSubmission(shots, "ask", mode, thread.id, [], () => true, false);
  const request = { thread, ids: ["a", "b"], route: "queue" as const };
  await expect(review().submit(request)).rejects.toMatchObject({ status: 408 });
  expect(() => review("solo")).toThrow(/Check whether/);
  shots.reverse();
  expect(() => review()).toThrow(/Check whether/);
  shots.reverse();
  await review().replay!.send();
  expect(queue.mock.calls[1]).toEqual(queue.mock.calls[0]);
  expect(queue.mock.calls[0]?.[3]).toEqual({ key: expect.any(String), mode: "team" });
  expect(review().replay).toBeUndefined();
  await review().submit(request);
  expect(queue.mock.calls[2]?.[3]?.key).not.toEqual(queue.mock.calls[0]?.[3]?.key);
});

it("never reuses uploaded accessibility text after revocation or removal", async () => {
  useUi.setState({ snapshotIncludeAccessibility: true });
  const shots = [shot()];
  const start = vi.spyOn(api, "startRun").mockRejectedValue(new Error("lost"));
  const review = () => snapshotSubmission(shots, "ask", undefined, thread.id, [], () => true, true);
  await expect(review().submit({ thread, ids: ["a"], route: "run" })).rejects.toThrow("lost");
  const retry = review().replay!;
  useUi.setState({ snapshotIncludeAccessibility: false });
  await expect(retry.send()).rejects.toMatchObject({ code: "snapshot_changed" });
  shots[0]!.source = sourceOf();
  expect(() => review()).toThrow(/Check whether/);
  expect(start).toHaveBeenCalledTimes(1);
});

it("never repeats an override with an unknown result through an unkeyed endpoint", async () => {
  const shots = [shot()];
  const override = vi.fn().mockRejectedValue(new Error("lost"));
  const review = () => snapshotSubmission(shots, "ask", "solo", thread.id, [], () => true, false);
  await expect(review().submit({ thread, ids: ["a"], route: "override" }, override)).rejects.toThrow("lost");
  expect(() => review()).toThrow(/Check whether/);
  expect(override).toHaveBeenCalledTimes(1);
});
