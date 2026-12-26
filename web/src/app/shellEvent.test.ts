import { afterEach, describe, expect, it } from "vitest";
import { onDataChanged, onThreadNotice } from "../api/shell";
import { registerNavigationGuard, type NavigationResume } from "../product/state/navigationGuard";
import { useUi } from "../product/state/ui";
import { onShellEvent } from "./shell";

describe("onShellEvent", () => {
  afterEach(() => {
    window.location.hash = "";
    useUi.getState().showInBrowser(null);
  });

  it("shows the preview the service opened for a link from another app", () => {
    onShellEvent({ type: "show_preview", thread_id: "t1", tab_id: "tab-1" });
    expect(window.location.hash).toBe("#/threads/t1");
    const state = useUi.getState();
    expect(state.previewRequest).toEqual({ threadId: "t1", tabId: "tab-1" });
    expect(state.panelOpen).toBe(true);
    expect(state.panelTab).toBe("browser");
  });

  it("opens the preview in the destination layout without changing the outgoing tab", () => {
    const saved = useUi.getState();
    try {
      saved.setLayoutKey("destination");
      saved.closeAllPanelTabs();
      saved.setLayoutKey("source");
      saved.openPanelTab("diff");
      window.location.hash = "#/threads/source";

      onShellEvent({ type: "show_preview", thread_id: "destination", tab_id: "second" });
      saved.setLayoutKey("destination"); // Shell restores the layout after the hash changes.
      expect(useUi.getState()).toMatchObject({ panelOpen: true, panelTab: "browser" });
      saved.setLayoutKey("source");
      expect(useUi.getState().panelTab).toBe("diff");
    } finally {
      useUi.setState(saved);
    }
  });

  it("does not let an old panel effect clear a newer link", () => {
    onShellEvent({ type: "show_preview", thread_id: "t1", tab_id: "first" });
    const previous = useUi.getState().previewRequest!;
    onShellEvent({ type: "show_preview", thread_id: "t1", tab_id: "second" });
    expect(useUi.getState().consumePreview("t1", previous)).toBe(false);
    expect(useUi.getState().previewRequest).toEqual({ threadId: "t1", tabId: "second" });
  });

  it("waits for the editor to allow navigation before opening an incoming preview", () => {
    const attempts: NavigationResume[] = [];
    const editor = registerNavigationGuard((resume) => attempts.push(resume));
    try {
      onShellEvent({ type: "show_preview", thread_id: "old", tab_id: "discarded" });
      expect(useUi.getState().previewRequest).toBeNull();
      editor.cancelAttempt();
      attempts[0]!();
      expect(useUi.getState().previewRequest).toBeNull();

      onShellEvent({ type: "show_preview", thread_id: "target", tab_id: "second" });
      attempts[1]!();
      expect(window.location.hash).toBe("#/threads/target");
      expect(useUi.getState().previewRequest).toEqual({ threadId: "target", tabId: "second" });
    } finally {
      editor.dispose();
    }
  });

  it("tells listeners what data the service refreshed", () => {
    const heard: string[] = [];
    const stop = onDataChanged((what) => heard.push(what));
    onShellEvent({ type: "data_changed", what: "pulls" });
    stop();
    onShellEvent({ type: "data_changed", what: "models:claude" });
    expect(heard).toEqual(["pulls"]);
  });

  it("tells listeners which thread logged something worth following", () => {
    const heard: [string, number][] = [];
    const stop = onThreadNotice((thread, seq) => heard.push([thread, seq]));
    onShellEvent({ type: "thread_event", thread_id: "t1", seq: 412 });
    stop();
    onShellEvent({ type: "thread_event", thread_id: "t1", seq: 413 });
    expect(heard).toEqual([["t1", 412]]);
  });
});
