import { afterEach, expect, it, vi } from "vitest";
import { api, ApiFailure } from "../../../api/client";
import type { Attachment } from "../../../api/types";
import { useUi } from "../../../product/state/ui";
import { sourceOf } from "../snapshotFixture.test-support";
import { withSnapshotUploads } from "./uploads";

const shot = (name: string) => ({
  file: new File([name], name, { type: "image/png" }),
  source: sourceOf({ accessible_text: "selected text" }),
});

afterEach(() => {
  vi.restoreAllMocks();
  useUi.setState({ snapshotIncludeAccessibility: false });
});

it("stops the batch and cleans every known upload when accessibility is revoked", async () => {
  useUi.setState({ snapshotIncludeAccessibility: true });
  const upload = vi.spyOn(api, "uploadAttachment").mockImplementation(async (_, file) => {
    if (file.name === "two") {
      useUi.setState({ snapshotIncludeAccessibility: false });
      useUi.setState({ snapshotIncludeAccessibility: true });
    }
    return { id: file.name } as Attachment;
  });
  const source = vi.spyOn(api, "attachmentSource").mockResolvedValue();
  const remove = vi.spyOn(api, "removeAttachment").mockResolvedValue();
  const submit = vi.fn();
  await expect(withSnapshotUploads("thread", ["one", "two", "three"].map(shot), submit, () => true))
    .rejects.toMatchObject({ code: "snapshot_changed" });
  expect(upload).toHaveBeenCalledTimes(2);
  expect(source).toHaveBeenCalledTimes(1);
  expect(remove.mock.calls).toEqual([["one"], ["two"]]);
  expect(submit).not.toHaveBeenCalled();
});

it.each([409, 0, 504])("only removes refused uploads when admission returns status %i", async (status) => {
  vi.spyOn(api, "uploadAttachment").mockResolvedValue({ id: "image" } as Attachment);
  vi.spyOn(api, "attachmentSource").mockResolvedValue();
  const remove = vi.spyOn(api, "removeAttachment").mockResolvedValue();
  const failure = new ApiFailure("failed", "failed", status);
  const submit = vi.fn().mockRejectedValue(failure);
  const shots = [shot("image")];
  const first = withSnapshotUploads("thread", shots, submit, () => true);
  await expect(withSnapshotUploads("thread", shots, submit, () => true))
    .rejects.toMatchObject({ code: "snapshot_busy" });
  await expect(first).rejects.toBe(failure);
  expect(submit).toHaveBeenCalledTimes(1);
  expect(remove).toHaveBeenCalledTimes(status === 409 ? 1 : 0);
});
