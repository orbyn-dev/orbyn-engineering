import { afterEach, expect, it, vi } from "vitest";
import { resetSnapshotRuntimeForTests, useSnapshot } from "../runtime";
import { recordingTarget, sourceOf } from "../snapshotFixture.test-support";
import { transferSnapshots } from "./transfer";

const target = () => ({ ...recordingTarget().target, scopeKey: "t1", receiveBatch: vi.fn() });
const shot = () => ({ captureId: "one", file: new File(["a"], "a"), preview: "blob:panel", name: "a", source: sourceOf() });

afterEach(() => {
  resetSnapshotRuntimeForTests();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it("never delivers to a replacement target with the same scope or after cancellation", async () => {
  const original = target();
  const replacement = target();
  useSnapshot.getState().registerTarget(original);
  const pending = transferSnapshots("t1", [shot()], "", () => true);
  useSnapshot.getState().registerTarget(replacement);
  await expect(pending).rejects.toThrow("changed");
  await expect(transferSnapshots("t1", [shot()], "", () => false)).rejects.toThrow("changed");
  expect(original.receiveBatch).not.toHaveBeenCalled();
  expect(replacement.receiveBatch).not.toHaveBeenCalled();
});

it("expires without falling back to another thread", async () => {
  vi.useFakeTimers();
  const other = target();
  useSnapshot.getState().registerTarget(other);
  const expired = expect(transferSnapshots("t2", [shot()], "", () => true)).rejects.toThrow("did not open");
  await vi.advanceTimersByTimeAsync(5_001);
  await expired;
  expect(other.receiveBatch).not.toHaveBeenCalled();
});

it("releases only the composer's URL if staging fails", async () => {
  const recipient = target();
  recipient.receiveBatch.mockRejectedValue(new Error("closed"));
  useSnapshot.getState().registerTarget(recipient);
  vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:copy");
  const revoke = vi.spyOn(URL, "revokeObjectURL");
  await expect(transferSnapshots("t1", [shot()], "", () => true)).rejects.toThrow("closed");
  expect(revoke.mock.calls).toEqual([["blob:copy"]]);
});
