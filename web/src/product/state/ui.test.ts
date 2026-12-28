import { beforeEach, describe, expect, it, vi } from "vitest";
import { DRAFT_LAYOUT, RIGHT_TAB_IDS, botTabId, cleanTabs, fileTabId, isBotTab, parseBotTab, parseFileTab, useUi, type BuiltinTab } from "./ui";

const ui = () => useUi.getState();
const DEFAULT_CLOSED: BuiltinTab[] = ["terminal", "review", "crew", "tools", "side-chat", "devices"];

beforeEach(() => {
  ui().setLayoutKey(DRAFT_LAYOUT);
  useUi.setState({
    layouts: {},
    panelOpen: false,
    panelTab: null,
    terminalOpen: false,
    panelWidth: null,
    panelTabOrder: [...RIGHT_TAB_IDS],
    panelTabsClosed: DEFAULT_CLOSED,
  });
});

describe("thread layouts", () => {
  it("panel-tabs-per-thread: restores each thread's tab, width, and maximize; open or closed is one global choice", () => {
    ui().setLayoutKey("a");
    ui().togglePanel("diff");
    ui().setPanelWidth(420);
    ui().togglePanel("terminal");
    ui().setPanelMaximized(true);

    ui().setLayoutKey("b");
    // Opened in thread a, so it is open in thread b too; the rest is b's own.
    expect(ui().panelOpen).toBe(true);
    expect(ui().panelTab).toBeNull();
    expect(ui().terminalOpen).toBe(false);
    expect(ui().panelMaximized).toBe(false);
    ui().togglePanel("activity");

    ui().setLayoutKey("a");
    expect(ui()).toMatchObject({
      panelOpen: true,
      panelTab: "terminal",
      panelWidth: 420,
      terminalOpen: false,
      panelMaximized: true,
    });
    ui().setLayoutKey("b");
    expect(ui().panelTab).toBe("activity");
  });

  it.each(["https://example.test/preview", { tabId: "terminal-preview" }])(
    "keeps a queued browser request with its thread across collapse and a project switch (%j)",
    (request) => {
      ui().setLayoutKey("a");
      ui().openPanelTab("terminal");
      ui().openFileTab({ kind: "thread", path: "a.ts" });
      ui().showInBrowser(request);
      const order = ui().panelTabOrder;
      ui().closePanel();

      ui().setLayoutKey("b");
      expect(ui().panelOpen).toBe(false);
      expect(ui().panelTabOrder).not.toContain(fileTabId({ kind: "thread", path: "a.ts" }));
      ui().openPanelTab("browser");
      expect(ui().consumePreview("b", request)).toBe(false);
      expect(ui().previewRequest).toBe(request);

      ui().setLayoutKey("a");
      expect(ui().panelTabOrder).toEqual(order);
      expect(ui().panelTabsClosed).not.toContain("terminal");
      expect(ui().panelTab).toBe("browser");
      expect(ui().consumePreview("a", request)).toBe(true);
      expect(ui().consumePreview("a", request)).toBe(false);
    },
  );

  it("restores the chosen sibling when a failed attempt retires across collapse and project changes", () => {
    ui().setLayoutKey("a");
    ui().openFileTab({ kind: "thread", path: "a.ts" });
    ui().openPanelTab("terminal");
    const order = ui().panelTabOrder;
    ui().openRecoveryTab(botTabId("review"));
    expect(ui().layouts.a?.panelTab).toBe("terminal");
    ui().closePanel();
    ui().setLayoutKey("b");
    ui().openPanelTab("browser");
    ui().setLayoutKey("a");
    expect(ui().panelTabOrder).toEqual(order);
    expect(ui().panelTab).toBe("terminal");
    ui().reopenLastClosedPanelTab();
    expect(ui().panelTabOrder).not.toContain(botTabId("review"));
  });

  it("does not restore a closed or superseded sibling after recovery", () => {
    ui().openPanelTab("terminal");
    ui().openRecoveryTab(botTabId("review"));
    ui().closePanelTab("terminal");
    ui().retireRecoveryTab();
    expect(ui().panelTab).not.toBe("terminal");
    ui().openPanelTab("diff");
    ui().openRecoveryTab(botTabId("review"));
    ui().openPanelTab("browser");
    ui().retireRecoveryTab();
    expect(ui().panelTab).toBe("browser");
  });

  it("hands a queued draft preview only to the thread that adopts it", () => {
    const request = "https://example.test/draft";
    ui().showInBrowser(request);
    ui().setLayoutKey("other");
    expect(ui().consumePreview("other", request)).toBe(false);
    ui().setLayoutKey(DRAFT_LAYOUT);
    ui().adoptDraftLayout("created");
    expect(ui().consumePreview("created", request)).toBe(true);
  });

  it("hands a sent draft's layout to its thread and starts the next draft fresh", () => {
    ui().setPanelOpen(true);
    ui().adoptDraftLayout("t1");
    expect(ui().layoutKey).toBe("t1");
    expect(ui().panelOpen).toBe(true);
    ui().setLayoutKey(DRAFT_LAYOUT);
    expect(ui().panelOpen).toBe(true);
    ui().setLayoutKey("t1");
    expect(ui().panelOpen).toBe(true);
  });

  it("keeps the panel closed in a thread never opened, and closing it closes it everywhere", () => {
    ui().setLayoutKey("a");
    expect(ui().panelOpen).toBe(false);
    ui().setLayoutKey("b");
    expect(ui().panelOpen).toBe(false);
    ui().revealFile("src/a.ts", null, { threadId: "b", cwd: "/w" });
    expect(ui().panelOpen).toBe(true);
    ui().setLayoutKey("c");
    expect(ui().panelOpen).toBe(true);
    ui().closePanel();
    ui().setLayoutKey("a");
    expect(ui().panelOpen).toBe(false);
  });

  it("opens for something the person triggered: a diff, a commit, a file or a page", () => {
    for (const open of [
      () => ui().revealDiff("a.ts", { threadId: "a", cwd: "/w" }),
      () => ui().revealCommit("abc123"),
      () => ui().revealFile("a.ts", null, { threadId: "a", cwd: "/w" }),
      () => ui().showInBrowser("http://localhost:3000"),
    ]) {
      ui().closePanel();
      expect(ui().panelOpen).toBe(false);
      open();
      expect(ui().panelOpen).toBe(true);
    }
  });

  it("opens the file tab of the repository a reveal names, and the old tab shape without one", () => {
    ui().revealFile("src/a.ts", 4, { threadId: "a", cwd: "/w" }, "planner");
    expect(ui().panelTab).toBe(fileTabId({ kind: "thread", path: "src/a.ts", repoId: "planner" }));
    expect(ui().fileReveal).toMatchObject({ path: "src/a.ts", line: 4, repoId: "planner", threadId: "a", cwd: "/w" });
    ui().revealFile("src/a.ts", null, { threadId: "a", cwd: "/w" });
    // Without a repository the tab id is what it always was, byte for byte.
    expect(ui().panelTab).toBe(fileTabId({ kind: "thread", path: "src/a.ts" }));
    expect(ui().fileReveal).not.toHaveProperty("repoId");
  });

  it("sets the remembered choice aside on a phone-width window and does not save what happens there", () => {
    ui().setPanelOpen(true);
    ui().setPanelNarrow(true);
    expect(ui().panelOpen).toBe(false);
    ui().togglePanel("activity");
    expect(ui().panelOpen).toBe(true);
    // What was saved is still the choice made on the wide window.
    expect(JSON.parse(localStorage.getItem("orbyn.prefs.v1") ?? "{}").panelOpen).toBe(true);
    ui().closePanel();
    expect(JSON.parse(localStorage.getItem("orbyn.prefs.v1") ?? "{}").panelOpen).toBe(true);
    ui().setPanelNarrow(false);
    expect(ui().panelOpen).toBe(true);
    expect(ui().desktopPanelOpen).toBeNull();
  });

  it("ignores an older saved per-thread open state and a saved null", async () => {
    localStorage.setItem(
      "orbyn.prefs.v1",
      JSON.stringify({ panelOpen: null, layouts: { a: { panelOpen: true, panelTab: "activity" } } }),
    );
    vi.resetModules();
    const fresh = (await import("./ui")).useUi;
    expect(fresh.getState().panelOpen).toBe(false);
    fresh.getState().setLayoutKey("a");
    expect(fresh.getState().panelOpen).toBe(false);
    expect(fresh.getState().panelTab).toBe("activity");
  });
});

describe("saved preferences", () => {
  it("recovers valid draft text when another thread has a malformed saved draft", async () => {
    const key = "orbyn.drafts.v1";
    const saved = JSON.stringify({ "new-thread": { text: "bad" }, broken: 42, kept: "  unfinished  " });
    localStorage.setItem(key, saved);
    vi.resetModules();
    const fresh = (await import("./ui")).useUi;
    expect(fresh.getState().drafts).toEqual({ kept: "  unfinished  " });
    expect(localStorage.getItem(key)).toBe(saved);
    fresh.getState().setDraft("new-thread", "new draft");
    expect(JSON.parse(localStorage.getItem(key)!)).toEqual({ kept: "  unfinished  ", "new-thread": "new draft" });
  });

  it("does not turn an array of saved drafts into numbered thread entries", async () => {
    localStorage.setItem("orbyn.drafts.v1", JSON.stringify(["wrong shape"]));
    vi.resetModules();
    const fresh = (await import("./ui")).useUi;
    expect(fresh.getState().drafts).toEqual({});
  });

  it("keeps Devices tabs, names, the last device and float as clean per-person state", async () => {
    localStorage.setItem("orbyn.prefs.v1", JSON.stringify({
      devices: {
        open: ["android:a", "android:a", 7, "ios:b"],
        active: "ios:b",
        names: { "android:a": "  Checkout flow  ", "ios:b": "", bad: 4 },
        float: { id: "ios:b", x: 99999, y: -20, width: 5000 },
      },
    }));
    vi.resetModules();
    const fresh = (await import("./ui")).useUi;
    expect(fresh.getState().devices).toEqual({
      open: ["android:a", "ios:b"],
      active: "ios:b",
      names: { "android:a": "Checkout flow" },
      float: { id: "ios:b", x: 4000, y: 0, width: 720 },
    });
    try {
      vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => { throw new Error("private window"); });
      expect(() => fresh.getState().setPrefs({ devices: { open: ["ios:b"], active: "ios:b", names: {}, float: null } })).not.toThrow();
    } finally {
      vi.mocked(Storage.prototype.setItem).mockRestore();
    }
  });

  it("load with the removed modelFavorites field, ignore it and do not save it again", async () => {
    localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ modelFavorites: ["codex:x"], panelOpen: true }));
    vi.resetModules();
    const fresh = (await import("./ui")).useUi;
    expect(fresh.getState().panelOpen).toBe(true);
    expect("modelFavorites" in fresh.getState()).toBe(false);
    fresh.getState().setPanelWidth(400);
    expect(localStorage.getItem("orbyn.prefs.v1")).not.toContain("modelFavorites");
  });
});

describe("panel tab row", () => {
  it("exposes the 9 built-in right sidebar tabs and cleanTabs drops legacy removed tab IDs", () => {
    expect(RIGHT_TAB_IDS).toEqual(["diff", "terminal", "browser", "review", "activity", "tools", "side-chat", "crew", "devices"]);
    const cleaned = cleanTabs(
      ["diff", "memory", "details", "side", "browser", "linked", "library", "gate", "activity"],
      ["memory", "details", "side", "linked", "library", "gate", "tools"],
    );
    expect(cleaned.order).toEqual(["diff", "browser", "activity", "terminal", "review", "tools", "side-chat", "crew", "devices"]);
    expect(cleaned.closed).toEqual(["tools", "terminal", "review", "side-chat", "crew", "devices"]);
    for (const removed of ["memory", "details", "side", "linked", "library", "gate"]) {
      expect(cleaned.order).not.toContain(removed);
      expect(cleaned.closed).not.toContain(removed);
    }
  });

  it("remembers each thread's order and closed set", () => {
    ui().setLayoutKey("a");
    ui().openPanelTab("activity");
    ui().openPanelTab("tools");
    ui().movePanelTab("tools", 0);
    ui().closePanelTab("activity");
    ui().setLayoutKey("b");
    expect(ui().panelTabOrder).toEqual([...RIGHT_TAB_IDS]);
    expect(ui().panelTabsClosed).toEqual([...RIGHT_TAB_IDS]);
    ui().setLayoutKey("a");
    expect(ui().panelTabOrder).toEqual(["tools", ...RIGHT_TAB_IDS.filter((id) => id !== "tools")]);
    expect(ui().panelTabsClosed).toEqual([...RIGHT_TAB_IDS.filter((id) => id !== "activity" && id !== "tools"), "activity"]);
    expect(ui().panelTab).toBe("tools");
  });

  it("drops stale and removed ids from a saved row and keeps every tab closed when all were", async () => {
    localStorage.setItem(
      "orbyn.prefs.v1",
      JSON.stringify({
        panelTab: "pulls",
        panelTabOrder: ["pulls", "tools", "tools", "diff", "memory", "details", "side", "linked", "library", "gate"],
        panelTabsClosed: ["diff", "files", "browser", "activity", "tools", "memory", "details", "side", "linked", "library", "gate"],
      }),
    );
    vi.resetModules();
    const fresh = (await import("./ui")).useUi.getState();
    expect(fresh.panelTab).toBeNull();
    expect(fresh.panelTabOrder).toEqual(["tools", "diff", "terminal", "browser", "review", "activity", "side-chat", "crew", "devices"]);
    expect(fresh.panelTabsClosed).toEqual(["diff", "browser", "activity", "tools", "terminal", "review", "side-chat", "crew", "devices"]);
  });

  it("starts every thread's side panel with no tab open, and the order and closed set are per thread", () => {
    ui().setLayoutKey("fresh");
    expect(ui().panelTabsClosed).toEqual([...RIGHT_TAB_IDS]);
    ui().openPanelTab("browser");
    expect(ui().panelTabsClosed).not.toContain("browser");
    ui().closeAllPanelTabs();
    expect(ui().panelTab).toBeNull();
    expect(ui().panelOpen).toBe(true);
    expect(ui().panelTabsClosed).toHaveLength(RIGHT_TAB_IDS.length);
  });

  it("closes the other tabs and keeps the one chosen, and Reset tab order leaves the open tabs alone", () => {
    ui().setLayoutKey("c");
    ui().openPanelTab("diff");
    ui().openPanelTab("browser");
    ui().openPanelTab("tools");
    ui().movePanelTab("tools", 0);
    ui().resetPanelTabs();
    expect(ui().panelTabOrder).toEqual([...RIGHT_TAB_IDS]);
    expect(ui().panelTabsClosed).toEqual(RIGHT_TAB_IDS.filter((id) => id !== "diff" && id !== "browser" && id !== "tools"));
    ui().closeOtherPanelTabs("browser");
    expect(ui().panelTabsClosed).toEqual(RIGHT_TAB_IDS.filter((id) => id !== "browser"));
    expect(ui().panelTab).toBe("browser");
  });

  it("opens a file from the left bar as a tab, once, and a closed file is gone", () => {
    ui().setLayoutKey("files");
    const target = { kind: "explorer", projectId: "p", worktreeId: "w", path: "auth/redirect.ts" } as const;
    ui().openFileTab(target);
    ui().openFileTab(target);
    const id = fileTabId(target);
    expect(ui().panelTabOrder).toEqual([...RIGHT_TAB_IDS, id]);
    expect(ui().panelTab).toBe(id);
    expect(ui().panelOpen).toBe(true);
    expect(parseFileTab(id)).toEqual(target);
    ui().closePanelTab(id);
    expect(ui().panelTabOrder).toEqual([...RIGHT_TAB_IDS]);
    expect(ui().panelTabsClosed).toEqual([...RIGHT_TAB_IDS]);
    expect(ui().panelTab).toBeNull();
  });

  it("keeps open files per thread, behind Reset tab order and out of Close other tabs", () => {
    ui().setLayoutKey("a");
    const one = fileTabId({ kind: "thread", path: "a.ts" });
    const two = fileTabId({ kind: "thread", path: "b.ts" });
    ui().openFileTab({ kind: "thread", path: "a.ts" });
    ui().openFileTab({ kind: "thread", path: "b.ts" });
    ui().openPanelTab("diff");
    ui().movePanelTab(two, 0);
    ui().setLayoutKey("b");
    expect(ui().panelTabOrder).toEqual([...RIGHT_TAB_IDS]);
    ui().setLayoutKey("a");
    expect(ui().panelTabOrder).toEqual([two, ...RIGHT_TAB_IDS, one]);
    ui().resetPanelTabs();
    expect(ui().panelTabOrder).toEqual([...RIGHT_TAB_IDS, two, one]);
    ui().closeOtherPanelTabs("diff");
    expect(ui().panelTabOrder).toEqual([...RIGHT_TAB_IDS]);
    expect(ui().panelTab).toBe("diff");
  });

  it("keeps a file tab saved with names in its id as the same tab as a new one", async () => {
    const old = `file:${encodeURIComponent(JSON.stringify(["x", "p", "w", "a.ts", "orbyn", "main"]))}`;
    const now = fileTabId({ kind: "explorer", projectId: "p", worktreeId: "w", path: "a.ts" });
    expect(old).not.toBe(now);
    localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ panelTab: old, panelTabOrder: [old, "diff"], panelTabsClosed: [], layouts: { a: { panelTab: old, panelTabOrder: [old], panelTabsClosed: [] } } }));
    vi.resetModules();
    const fresh = (await import("./ui")).useUi.getState();
    expect(fresh.panelTab).toBe(now);
    expect(fresh.panelTabOrder.slice(0, 2)).toEqual([now, "diff"]);
    expect(fresh.layouts["a"]?.panelTab).toBe(now);
    expect(parseFileTab(old)).toEqual({ kind: "explorer", projectId: "p", worktreeId: "w", path: "a.ts" });
    const repoExplorer = fileTabId({ kind: "explorer", projectId: "p", worktreeId: "w", path: "a.ts", repoId: "r2" });
    expect(parseFileTab(repoExplorer)).toEqual({ kind: "explorer", projectId: "p", worktreeId: "w", path: "a.ts", repoId: "r2" });
    expect(repoExplorer).not.toBe(now);
  });

  it("names a repository on its file tabs, and leaves an ordinary thread's tab id byte for byte as it was", async () => {
    // The id of an ordinary-thread tab is byte for byte what older sessions saved.
    const own = fileTabId({ kind: "thread", path: "README.md" });
    expect(own).toBe(`file:${encodeURIComponent(JSON.stringify(["t", "README.md"]))}`);
    const planner = fileTabId({ kind: "thread", path: "README.md", repoId: "planner" });
    const other = fileTabId({ kind: "thread", path: "README.md", repoId: "docs" });
    // The primary repository's tab carries its repository too, marked apart from another repository's tab, and its reads
    // and writes leave repo_id out because absent is the primary.
    const primary = fileTabId({ kind: "thread", path: "README.md", repoId: "p", primary: true });
    expect(primary).toBe(`file:${encodeURIComponent(JSON.stringify(["t", "README.md", "p", "primary"]))}`);
    expect(new Set([own, primary, planner, other]).size).toBe(4);
    expect(parseFileTab(planner)).toEqual({ kind: "thread", path: "README.md", repoId: "planner" });
    expect(parseFileTab(primary)).toEqual({ kind: "thread", path: "README.md", repoId: "p", primary: true });
    expect(parseFileTab(own)).toEqual({ kind: "thread", path: "README.md" });
    expect("repoId" in parseFileTab(own)!).toBe(false);
    // Saved before repositories had tabs: opens as it did.
    const saved = `file:${encodeURIComponent(JSON.stringify(["t", "a.ts"]))}`;
    localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ panelTab: saved, panelTabOrder: ["diff", saved, planner, primary], panelTabsClosed: [], layouts: { a: { panelTab: primary, panelTabOrder: [primary, planner, saved], panelTabsClosed: [] } } }));
    vi.resetModules();
    const fresh = (await import("./ui")).useUi.getState();
    expect(fresh.panelTab).toBe(saved);
    expect(fresh.panelTabOrder.slice(0, 4)).toEqual(["diff", saved, planner, primary]);
    // A primary repository's tab is saved and restored as itself.
    expect(fresh.layouts["a"]?.panelTab).toBe(primary);
    expect(fresh.layouts["a"]?.panelTabOrder?.filter((id) => id.startsWith("file:"))).toEqual([primary, planner, saved]);
    // An id naming an empty repository, or a primary mark without one, is not a tab.
    expect(parseFileTab(`file:${encodeURIComponent(JSON.stringify(["t", "a.ts", ""]))}`)).toBeNull();
    expect(parseFileTab(`file:${encodeURIComponent(JSON.stringify(["t", "a.ts", "", "primary"]))}`)).toBeNull();
    // Opening one adds one tab per repository and path, the primary repository's included.
    ui().setLayoutKey("rt");
    ui().openFileTab({ kind: "thread", path: "README.md", repoId: "planner" });
    ui().openFileTab({ kind: "thread", path: "README.md", repoId: "planner" });
    ui().openFileTab({ kind: "thread", path: "README.md" });
    ui().openFileTab({ kind: "thread", path: "README.md", repoId: "p", primary: true });
    expect(ui().panelTabOrder.filter((id) => id.startsWith("file:"))).toEqual([planner, own, primary]);
  });

  it("loads a saved file tab, and drops a saved id that names nothing we know", async () => {
    const id = fileTabId({ kind: "thread", path: "a.ts" });
    localStorage.setItem(
      "orbyn.prefs.v1",
      JSON.stringify({ panelTab: id, panelTabOrder: ["diff", id, id, "files", 7], panelTabsClosed: [] }),
    );
    vi.resetModules();
    const fresh = (await import("./ui")).useUi.getState();
    expect(fresh.panelTab).toBe(id);
    expect(fresh.panelTabOrder).toEqual(["diff", id, ...RIGHT_TAB_IDS.filter((tab) => tab !== "diff")]);
    // A surface the saved row never listed starts closed.
    expect(fresh.panelTabsClosed).toEqual(RIGHT_TAB_IDS.filter((tab) => tab !== "diff"));
  });

  it("gives a saved row from before newer tabs existed those tabs, closed, and drops removed tabs", async () => {
    localStorage.setItem(
      "orbyn.prefs.v1",
      JSON.stringify({
        panelTabOrder: ["diff", "files", "browser", "activity", "side"], panelTabsClosed: [],
        layouts: { a: { panelTab: "files", panelTabOrder: ["diff", "files", "browser", "activity", "side"], panelTabsClosed: [] } },
      }),
    );
    vi.resetModules();
    const fresh = (await import("./ui")).useUi.getState();
    expect(fresh.panelTabsClosed).toEqual(["terminal", "review", "tools", "side-chat", "crew", "devices"]);
    expect(fresh.panelTabOrder).toEqual(["diff", "browser", "activity", "terminal", "review", "tools", "side-chat", "crew", "devices"]);
    expect(fresh.layouts["a"]?.panelTabsClosed).toEqual(["terminal", "review", "tools", "side-chat", "crew", "devices"]);
  });

  it("keeps a saved row's order while dropping removed tabs, appending missing tabs closed, and migrating legacy terminalOpen: true", async () => {
    localStorage.setItem(
      "orbyn.prefs.v1",
      JSON.stringify({
        terminalOpen: true,
        panelTabOrder: ["diff", "browser", "activity", "side", "crew", "tools", "linked", "review", "devices", "library", "gate"],
        panelTabsClosed: ["tools"],
        layouts: {
          a: { panelTab: null, terminalOpen: true, panelTabOrder: ["diff", "files", "browser", "activity", "side"], panelTabsClosed: [] },
          b: { panelTab: "diff", panelTabOrder: ["files", "diff", "browser", "activity", "side", "tools"], panelTabsClosed: [] },
        },
      }),
    );
    vi.resetModules();
    const fresh = (await import("./ui")).useUi.getState();
    expect(fresh.panelOpen).toBe(true);
    expect(fresh.panelTab).toBe("terminal");
    expect(fresh.terminalOpen).toBe(false);
    expect(fresh.panelTabOrder).toEqual(["diff", "browser", "activity", "crew", "tools", "review", "devices", "terminal", "side-chat"]);
    expect(fresh.panelTabsClosed).toEqual(["tools", "side-chat"]);
    expect(fresh.layouts["a"]?.panelTab).toBe("terminal");
    expect(fresh.layouts["a"]?.terminalOpen).toBe(false);
    expect(fresh.layouts["a"]?.panelTabOrder).toEqual(["diff", "browser", "activity", "terminal", "review", "tools", "side-chat", "crew", "devices"]);
    expect(fresh.layouts["a"]?.panelTabsClosed).toEqual(["review", "tools", "side-chat", "crew", "devices"]);
    expect(fresh.layouts["b"]?.panelTabOrder).toEqual(["diff", "browser", "activity", "tools", "terminal", "review", "side-chat", "crew", "devices"]);
  });

  it("skips a saved layout that is not an object instead of failing to load", async () => {
    localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ layouts: { a: null, b: 7, c: "x", d: { panelTab: "activity" } } }));
    vi.resetModules();
    const fresh = (await import("./ui")).useUi.getState();
    expect(Object.keys(fresh.layouts)).toEqual(["d"]);
    expect(fresh.layouts["d"]?.panelTab).toBe("activity");
  });

  it("supports bot:<botId> dynamic tabs: open, focus, close, and per-thread isolation", () => {
    const id = botTabId("research");
    expect(id).toBe("bot:research");
    expect(isBotTab(id)).toBe(true);
    expect(isBotTab("bot:")).toBe(false);
    expect(isBotTab("diff")).toBe(false);
    expect(parseBotTab(id)).toBe("research");
    expect(parseBotTab("diff")).toBeNull();

    ui().setLayoutKey("thread-a");
    ui().openPanelTab(id);
    expect(ui().panelOpen).toBe(true);
    expect(ui().panelTab).toBe(id);
    expect(ui().panelTabOrder).toContain(id);
    expect(ui().panelTabsClosed).not.toContain(id);

    // Switching to an unrelated thread does not leak thread-a's bot tab.
    ui().setLayoutKey("thread-b");
    expect(ui().panelTab).toBeNull();
    expect(ui().panelTabOrder).not.toContain(id);

    // Returning to thread-a and closing the bot tab removes it from panelTabOrder cleanly.
    ui().setLayoutKey("thread-a");
    expect(ui().panelTab).toBe(id);
    ui().closePanelTab(id);
    expect(ui().panelTabOrder).not.toContain(id);
    expect(ui().panelTabsClosed).not.toContain(id);
    expect(ui().panelTab).not.toBe(id);
  });

  it("round-trips attachment file tabs and rejects malformed attachment tab ids", () => {
    const target = { kind: "attachment", id: "att-1", name: "report.md", mime: "text/markdown" } as const;
    const id = fileTabId(target);
    expect(parseFileTab(id)).toEqual(target);
    expect(parseFileTab(fileTabId({ kind: "attachment", id: "att-2", name: "raw", mime: "" }))).toEqual({
      kind: "attachment",
      id: "att-2",
      name: "raw",
      mime: "",
    });
    expect(parseFileTab(`file:${encodeURIComponent(JSON.stringify(["a", "", "name", "text/plain"]))}`)).toBeNull();
    expect(parseFileTab(`file:${encodeURIComponent(JSON.stringify(["a", "att-1", "", "text/plain"]))}`)).toBeNull();
    expect(parseFileTab(`file:${encodeURIComponent(JSON.stringify(["a", "att-1", "name"]))}`)).toBeNull();
  });
});

it("leaves draft previews and ownerless file paths behind when starting a thread", () => {
  const old = fileTabId({ kind: "thread", path: "index.ts" });
  const preview = fileTabId({ kind: "explorer", projectId: "a", worktreeId: "w", path: "index.ts" });
  useUi.setState({ panelTabOrder: ["diff", old, preview], panelTab: preview });
  ui().adoptDraftLayout("b-thread");
  expect(ui().panelTabOrder).toEqual(["diff"]);
  expect(ui().panelTab).toBeNull();
  ui().setLayoutKey(DRAFT_LAYOUT);
  expect(ui().panelTabOrder).toEqual(["diff", old, preview]);
  expect(ui().panelTab).toBe(preview);
});
