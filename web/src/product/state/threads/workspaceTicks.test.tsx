import { act, render } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import type { Thread, UpdateStatus, WorkspaceStatus } from "../../../api/types";
import { useWorkspace } from "../workspace";

const thread = { id: "chat", project_id: "project", title: "Stable" } as Thread;
const ready = <T,>(data: T) => ({ data, error: null, loading: false });

afterEach(() => { vi.restoreAllMocks(); });

it("publishes nothing and leaves the DOM untouched on an unchanged workspace tick", async () => {
  const managed = { targets: [] } as unknown as WorkspaceStatus;
  const updates = { engines: [] } as unknown as UpdateStatus;
  vi.spyOn(api, "workspace").mockResolvedValue({ ...managed, targets: [] });
  vi.spyOn(api, "updates").mockResolvedValue({ ...updates });
  vi.spyOn(api, "engines").mockResolvedValue([]);
  useWorkspace.setState({
    managed: ready(managed), updates: ready(updates), engines: ready([]),
    managedUnsupported: false, updatesUnsupported: false,
    threads: { chat: thread }, threadIds: { project: ready(["chat"]) },
  });
  const before = useWorkspace.getState();
  function Status() {
    const loading = useWorkspace((s) => s.engines.loading || s.managed.loading);
    return <span>{loading ? "Reading" : "Ready"}</span>;
  }
  const { container } = render(<Status />);
  const mutations = vi.fn();
  const observer = new MutationObserver(mutations);
  observer.observe(container, { subtree: true, childList: true, attributes: true, characterData: true });
  const changed = vi.fn();
  const stop = useWorkspace.subscribe(changed);
  try {
    await act(async () => {
      await Promise.all([before.refreshManaged(), before.refreshUpdates(), before.refreshEngines()]);
      await Promise.all([before.refreshManaged({ quiet: true }), before.refreshUpdates({ quiet: true })]);
      before.putThread({ ...thread });
    });
    expect(changed).not.toHaveBeenCalled();
    expect(mutations).not.toHaveBeenCalled();
    expect(useWorkspace.getState()).toBe(before);
  } finally {
    observer.disconnect();
    stop();
  }
});

it("repairs missing membership and keeps the id list stable when only the title changes", () => {
  useWorkspace.setState({ threads: { chat: thread }, threadIds: {} });
  const { putThread, threads } = useWorkspace.getState();
  putThread({ ...thread });
  const repaired = useWorkspace.getState();
  expect(repaired.threadIds.project?.data).toEqual(["chat"]);
  expect(repaired.threads).toBe(threads);
  putThread({ ...thread, title: "Updated" });
  expect(useWorkspace.getState().threads.chat?.title).toBe("Updated");
  expect(useWorkspace.getState().threadIds).toBe(repaired.threadIds);
});
