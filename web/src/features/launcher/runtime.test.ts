import { beforeEach, expect, it } from "vitest";
import { DRAFT_KEY, useDraftStore } from "../../product/state/draftStore";
import { useUi } from "../../product/state/ui";
import { openLauncherDraft } from "./runtime";

beforeEach(() => {
  useDraftStore.setState(useDraftStore.getInitialState(), true);
  useUi.setState({ draftProject: "previous", drafts: {} });
});

it("opens the requested project and text on a clean start", () => {
  openLauncherDraft("next", "Check the tests");
  expect(window.location.hash).toBe("#/new/next");
  expect(useUi.getState().drafts[DRAFT_KEY]).toBe("Check the tests");
  expect(useUi.getState().draftProject).toBe("next");
});

it.each(["text", "file", "snapshot"])("keeps an occupied %s draft in its original project", (kind) => {
  const file = new File(["x"], "draft.txt");
  const shot = { file, key: "capture", captureId: "capture", name: "Screenshot", preview: "", source: null };
  const text = kind === "text" ? "Keep this" : "";
  useUi.getState().setDraft(DRAFT_KEY, text);
  useDraftStore.setState({ files: kind === "file" ? [file] : [], snapShots: kind === "snapshot" ? [shot] : [] });
  openLauncherDraft("next", "Incoming change");
  expect(window.location.hash).toBe("#/new/previous");
  expect(useUi.getState().drafts[DRAFT_KEY] ?? "").toBe(text);
  expect(useDraftStore.getState().files).toEqual(kind === "file" ? [file] : []);
  expect(useDraftStore.getState().snapShots).toEqual(kind === "snapshot" ? [shot] : []);
  expect(useUi.getState().toasts.at(-1)?.text).toMatch(/existing draft/);
});
