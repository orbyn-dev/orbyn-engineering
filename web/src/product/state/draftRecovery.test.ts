import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { readDraftRecovery, saveDraftRecovery } from "./draftRecovery";
import { DRAFT_KEY, useDraftStore } from "./draftStore";
import { useUi } from "./ui";

beforeEach(() => {
  useDraftStore.setState(useDraftStore.getInitialState(), true);
  useUi.setState({ draftProject: "project-a" });
});
afterEach(() => {
  vi.restoreAllMocks();
  useDraftStore.setState(useDraftStore.getInitialState(), true);
});

it("keeps only recovery IDs and presence flags through a reload, and clears them after resolution", () => {
  useUi.getState().setDraft(DRAFT_KEY, "Private message");
  const file = new File(["private bytes"], "secret.txt");
  useDraftStore.getState().setFiles([file]);
  useDraftStore.getState().setSnapShots([{
    key: "capture", captureId: "capture", preview: "private preview", source: { text: "private source" }, file, name: file.name,
  }]);
  useDraftStore.setState({ launch: { phase: "sending", threadId: "created-thread" } });
  const key = Object.keys(sessionStorage).find((entry) => entry.startsWith("orbyn.draft-recovery."))!;
  expect(JSON.parse(sessionStorage.getItem(key)!)).toEqual({ sent: true, thread: "created-thread", attachments: true });
  expect(readDraftRecovery("project-a")).toEqual({
    launch: { phase: "uncertain", threadId: "created-thread" }, missingAttachments: true, recoveryUnavailable: false,
  });
  useDraftStore.setState({ launch: null, files: [], snapShots: [] });
  expect(sessionStorage.getItem(key)).toBeNull();
});

it("keeps independent project and scratch markers separate, including an unconfirmed create", () => {
  saveDraftRecovery("project-a", { phase: "sending", threadId: null }, false);
  saveDraftRecovery("project-b", null, true);
  expect(readDraftRecovery("project-a")).toMatchObject({ launch: { phase: "uncertain", threadId: null }, missingAttachments: false });
  expect(readDraftRecovery("project-b")).toMatchObject({ launch: null, missingAttachments: true });
  expect(readDraftRecovery("scratch")).toMatchObject({ launch: null, missingAttachments: false });
  saveDraftRecovery("project-a", null, false);
  expect(readDraftRecovery("project-b").missingAttachments).toBe(true);
});

it("keeps the live guard in memory and reports unavailable tab storage without leaking the error", () => {
  vi.spyOn(window, "sessionStorage", "get").mockImplementation(() => { throw new Error("blocked"); });
  useDraftStore.setState({ launch: { phase: "uncertain", threadId: "created-thread" } });
  expect(useDraftStore.getState()).toMatchObject({ recoveryUnavailable: true, launch: { threadId: "created-thread" } });
  expect(readDraftRecovery("project-a")).toEqual({ recoveryUnavailable: true, launch: null, missingAttachments: false });
});
