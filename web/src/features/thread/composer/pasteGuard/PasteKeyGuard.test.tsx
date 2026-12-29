import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../../api/client";
import type { EngineStatus, Project, Run, Thread } from "../../../../api/types";
import { installMockFetch } from "../../../../test-support";
import { wire, wireWrites } from "../../../../wire.test-support";
import { DRAFT_KEY, useDraftStore } from "../../../../product/state/draftStore";
import { useComposerChips } from "../../../../product/state/composerChipStore";
import { useModelStore } from "../../../../product/state/modelStore";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { engines as mockEngines } from "../../../../../mock/fixtures";
import {
  KEYCHAIN_ACCESS_DENIED,
  KEYCHAIN_LOCKED,
  setEngineHostApi,
  type EngineHostApi,
  type KeyStorage,
} from "../../../enginehost";
import { DraftView } from "../../../onboarding/DraftView";
import { Composer } from "../Composer";
import { LARGE_PASTE_BYTES } from "../input/composerInput";
import { installComposerTransport, type ComposerTransport } from "../support/composerTransport";

// Synthetic test keys only — never live credentials.
const SYNTHETIC_OPENAI = `sk-test-fake-${"0".repeat(20)}1234`;
const SYNTHETIC_ANTHROPIC = `sk-ant-api03-testfake${"0".repeat(16)}9876`;

const baseThread: Thread = {
  id: "t-paste",
  project_id: "p-app",
  title: "Atlas",
  engine: "claude",
  model: "opus",
  cwd: "/r",
  worktree: null,
  skill_profile: null,
  scratch: false,
  active_run: null,
  last_run_state: null,
  created_at: "",
  updated_at: "",
};

const steerEngine: EngineStatus = {
  ...mockEngines[0]!,
  capabilities: { ...mockEngines[0]!.capabilities, steer: true },
};

function createKeychainStub(
  initialRows: KeyStorage[],
  saveImpl?: (engineId: string, key: string) => Promise<KeyStorage>,
) {
  const rows = new Map(initialRows.map((row) => [row.engine_id, { ...row }]));
  const savedCalls: Array<{ engineId: string; key: string }> = [];

  const api: EngineHostApi = {
    writable: true,
    hosts: async () => [],
    crashes: async () => [],
    storage: async () => [...rows.values()],
    retry: async () => undefined,
    stop: async () => undefined,
    decline: async (id) => rows.get(id) ?? { engine_id: id, name: id, choice: "declined" },
    saveKey: async (engineId, key) => {
      savedCalls.push({ engineId, key });
      if (saveImpl) return saveImpl(engineId, key);
      const existing = rows.get(engineId);
      const updated: KeyStorage = {
        engine_id: engineId,
        name: existing?.name ?? engineId,
        choice: "saved",
      };
      rows.set(engineId, updated);
      return updated;
    },
    removeOptIn: async (id) => rows.get(id) ?? { engine_id: id, name: id, choice: "not_asked" },
    removeKey: async (id) => rows.get(id) ?? { engine_id: id, name: id, choice: "not_asked" },
    retryKeychain: async (id) => rows.get(id) ?? { engine_id: id, name: id, choice: "not_asked" },
  };

  setEngineHostApi(api);
  return { savedCalls, rows };
}

function pasteText(element: HTMLElement, text: string) {
  return fireEvent.paste(element, {
    clipboardData: {
      getData: (type: string) => (type === "text/plain" ? text : ""),
      files: [],
      items: [],
    },
  });
}

function checkReviewedSelection(renderField: () => HTMLTextAreaElement) {
  it.each(["Keep as text", "Remove from message"])(
    "preserves newer edits and inserts at the live caret after %s",
    async (name) => {
      const user = userEvent.setup();
      const field = renderField();
      await user.type(field, "old");
      field.setSelectionRange(0, 3);
      const pasted = `Intro\n${SYNTHETIC_OPENAI}`;
      expect(pasteText(field, pasted)).toBe(false);
      await user.clear(field);
      await user.type(field, "updated");
      field.setSelectionRange(1, 3, "forward");
      await user.click(screen.getByRole("button", { name: new RegExp(`^${name}`) }));
      expect(field).toHaveValue(`upd${name === "Keep as text" ? pasted : "Intro"}ated`);
    },
  );

  it("replaces the original selection when the draft has not changed", async () => {
    const user = userEvent.setup();
    const field = renderField();
    await user.type(field, "a old b");
    field.setSelectionRange(2, 5);
    expect(pasteText(field, `Intro\n${SYNTHETIC_OPENAI}`)).toBe(false);
    field.setSelectionRange(7, 7);
    await user.click(screen.getByRole("button", { name: /^Remove from message/ }));
    expect(field).toHaveValue("a Intro b");
  });
}

describe("PasteKeyGuard in existing thread Composer (#4285)", () => {
  let transport: ComposerTransport;

  beforeEach(() => {
    localStorage.clear();
    useComposerChips.setState({ chips: {}, reviewDrafts: {} });
    useModelStore.setState(useModelStore.getInitialState(), true);
    useUi.setState({ drafts: {}, followUpBehavior: "queue", sendShortcut: "enter" });
    useWorkspace.setState({ approvals: { data: [], error: null, loading: false } });
    transport = installComposerTransport({ threads: { [baseThread.id]: baseThread }, run: { id: "r1" } as Run });
    createKeychainStub([
      { engine_id: "openai-personal", name: "OpenAI · Personal", choice: "saved" },
      { engine_id: "openai-team", name: "OpenAI · Atlas Team", choice: "not_asked" },
      { engine_id: "anthropic-personal", name: "Anthropic · Personal", choice: "not_asked" },
    ]);
  });

  afterEach(() => {
    setEngineHostApi(null);
    vi.restoreAllMocks();
    localStorage.clear();
  });

  checkReviewedSelection(() => {
    render(<Composer thread={baseThread} engine={steerEngine} showContext />);
    return screen.getByRole<HTMLTextAreaElement>("textbox");
  });

  it("Scenario 1: intercepts short pasted key before orbyn.drafts.v1 persistence and masks it immediately", async () => {
    const user = userEvent.setup();
    render(<Composer thread={baseThread} engine={steerEngine} showContext />);
    const field = screen.getByRole("textbox");

    const pasted = `Use this key for local test:\n${SYNTHETIC_OPENAI}\nThanks!`;
    const notPrevented = pasteText(field, pasted);
    expect(notPrevented).toBe(false);

    // Raw key must NEVER reach draft state, localStorage, or rendered DOM text.
    expect(useUi.getState().drafts[baseThread.id] ?? "").not.toContain(SYNTHETIC_OPENAI);
    expect(localStorage.getItem("orbyn.drafts.v1") ?? "").not.toContain(SYNTHETIC_OPENAI);
    expect(document.body.textContent ?? "").not.toContain(SYNTHETIC_OPENAI);

    const review = screen.getByRole("region", { name: "API key paste review" });
    expect(review).toBeVisible();
    expect(within(review).getByText("sk-••••1234")).toBeVisible();
    expect(within(review).getByText("Not saved or uploaded")).toBeVisible();
    // Must use NativeSelect (zero raw <select> elements).
    expect(review.querySelector("select")).toBeNull();

    // Remove from message preserves surrounding prose and returns focus to the field.
    await user.click(within(review).getByRole("button", { name: /^Remove from message/ }));

    await waitFor(() => expect(screen.queryByRole("region", { name: "API key paste review" })).toBeNull());
    expect(field).toHaveValue("Use this key for local test:\nThanks!");
    expect(useUi.getState().drafts[baseThread.id]).toBe("Use this key for local test:\nThanks!");
    expect(localStorage.getItem("orbyn.drafts.v1") ?? "").not.toContain(SYNTHETIC_OPENAI);
    await waitFor(() => expect(field).toHaveFocus());
  });

  it("Scenario 2: intercepts >32 KiB paste before pasted-text.txt upload and strips key before uploading", async () => {
    const user = userEvent.setup();
    render(<Composer thread={baseThread} engine={steerEngine} showContext />);
    const field = screen.getByRole("textbox");

    const padding = "x".repeat(LARGE_PASTE_BYTES + 200);
    const largeWithKey = `Header line\n${SYNTHETIC_OPENAI}\n${padding}`;
    const notPrevented = pasteText(field, largeWithKey);
    expect(notPrevented).toBe(false);

    // No attachment upload and no draft persistence while pending.
    expect(transport.requests.filter((req) => req.path.includes("/attachments"))).toHaveLength(0);
    expect(localStorage.getItem("orbyn.drafts.v1") ?? "").not.toContain(SYNTHETIC_OPENAI);
    expect(screen.getByRole("region", { name: "API key paste review" })).toBeVisible();

    await user.click(screen.getByRole("button", { name: /^Remove from message/ }));

    // After removal, the cleaned >32 KiB text uploads as pasted-text.txt without the secret.
    await waitFor(() =>
      expect(transport.requests.filter((req) => req.path.includes("/attachments"))).toHaveLength(1),
    );
    const uploadReq = transport.requests.find((req) => req.path.includes("/attachments"));
    expect(uploadReq?.path).toContain("pasted-text.txt");
    expect(String(uploadReq?.body ?? "")).not.toContain(SYNTHETIC_OPENAI);
  });

  it("Scenario 3: blocks Send, Queue, and Steer shortcuts (Enter, Cmd+Enter, button) while candidates are pending", async () => {
    // 3a: Idle thread (Send)
    useUi.setState({ drafts: { [baseThread.id]: "Existing safe draft" }, followUpBehavior: "queue", sendShortcut: "enter" });
    const { rerender } = render(<Composer thread={baseThread} engine={steerEngine} showContext />);
    const field = screen.getByRole("textbox");

    pasteText(field, SYNTHETIC_OPENAI);
    expect(screen.getByRole("region", { name: "API key paste review" })).toBeVisible();

    const blockedSendBtn = screen.getByRole("button", { name: "Send blocked until keys reviewed" });
    expect(blockedSendBtn).toBeDisabled();

    fireEvent.keyDown(field, { key: "Enter" });
    fireEvent.keyDown(field, { key: "Enter", metaKey: true });
    fireEvent.keyDown(field, { key: "Enter", ctrlKey: true });

    expect(transport.requests.filter((req) => /\/(runs|queue|steer)$/.test(req.path))).toHaveLength(0);

    // 3b: Busy thread (Queue & Steer)
    const busyThread: Thread = { ...baseThread, active_run: { id: "r-active", state: "running" } as Run };
    transport.threads[busyThread.id] = busyThread;
    useUi.setState({ followUpBehavior: "steer" });
    rerender(<Composer thread={busyThread} engine={steerEngine} showContext />);

    fireEvent.keyDown(field, { key: "Enter" });
    fireEvent.keyDown(field, { key: "Enter", metaKey: true });
    expect(transport.requests.filter((req) => /\/(runs|queue|steer)$/.test(req.path))).toHaveLength(0);
  });

  it("supports explicit destination selection, overwrite confirmation, and storing into connection keychain", async () => {
    const user = userEvent.setup();
    const { savedCalls } = createKeychainStub([
      { engine_id: "openai-personal", name: "OpenAI · Personal", choice: "saved" },
      { engine_id: "openai-team", name: "OpenAI · Atlas Team", choice: "not_asked" },
    ]);

    render(<Composer thread={baseThread} engine={steerEngine} showContext />);
    const field = screen.getByRole("textbox");
    pasteText(field, `Deploy using:\n${SYNTHETIC_OPENAI}`);

    const review = screen.getByRole("region", { name: "API key paste review" });
    await waitFor(() =>
      expect(within(review).getByRole("button", { name: "Destination connection for sk-••••1234" })).toHaveTextContent(
        "OpenAI · Personal (existing key)",
      ),
    );

    const storeBtn = within(review).getByRole("button", { name: /^Store in connection keychain/ });
    const overwriteBox = within(review).getByRole("checkbox", {
      name: /Confirm overwriting the existing keychain secret for OpenAI · Personal/i,
    });

    // Store is blocked until overwrite is confirmed for a destination with an existing key.
    expect(storeBtn).toBeDisabled();
    expect(overwriteBox).not.toBeChecked();

    // Switching destination to one without an existing key hides overwrite checkbox and enables store.
    await user.click(within(review).getByRole("button", { name: "Destination connection for sk-••••1234" }));
    await user.click(screen.getByRole("option", { name: "OpenAI · Atlas Team" }));
    expect(within(review).queryByRole("checkbox")).toBeNull();
    expect(storeBtn).toBeEnabled();

    // Switch back to existing key destination, confirm overwrite, and store.
    await user.click(within(review).getByRole("button", { name: "Destination connection for sk-••••1234" }));
    await user.click(screen.getByRole("option", { name: "OpenAI · Personal (existing key)" }));
    const confirmAgain = within(review).getByRole("checkbox", {
      name: /Confirm overwriting the existing keychain secret for OpenAI · Personal/i,
    });
    expect(storeBtn).toBeDisabled();
    await user.click(confirmAgain);
    expect(storeBtn).toBeEnabled();

    await user.click(storeBtn);
    await waitFor(() => expect(screen.queryByRole("region", { name: "API key paste review" })).toBeNull());
    expect(savedCalls).toEqual([{ engineId: "openai-personal", key: SYNTHETIC_OPENAI }]);
    expect(field).toHaveValue("Deploy using:");
  });

  it.each([
    [KEYCHAIN_LOCKED, "the OS keychain is locked"],
    [KEYCHAIN_ACCESS_DENIED, "macOS refused this build access to the saved keychain item (allow Orbyn in Keychain Access or re-save the key)"],
  ] as const)("handles batch partial storage failure (%s) with Retry failed and Remove remaining", async (code, expectedReason) => {
    const user = userEvent.setup();
    let failAnthropic = true;
    createKeychainStub(
      [
        { engine_id: "openai-team", name: "OpenAI · Atlas Team", choice: "not_asked" },
        { engine_id: "anthropic-personal", name: "Anthropic · Personal", choice: "not_asked" },
      ],
      async (engineId) => {
        if (engineId === "anthropic-personal" && failAnthropic) {
          throw new ApiFailure(code, `Failure with ${SYNTHETIC_ANTHROPIC}`, 409);
        }
        return { engine_id: engineId, name: engineId, choice: "saved" };
      },
    );

    render(<Composer thread={baseThread} engine={steerEngine} showContext />);
    const field = screen.getByRole("textbox");
    pasteText(field, `Keys:\n${SYNTHETIC_OPENAI}\n${SYNTHETIC_ANTHROPIC}`);

    const review = screen.getByRole("region", { name: "API key paste review" });
    await waitFor(() =>
      expect(within(review).getByRole("button", { name: "Store selected in keychain" })).toBeEnabled(),
    );

    await user.click(within(review).getByRole("button", { name: "Store selected in keychain" }));

    const alert = await within(review).findByRole("alert");
    expect(within(alert).getByText("Stored 1 of 2 keys")).toBeVisible();
    expect(within(alert).getByText("Partial failure")).toBeVisible();
    expect(alert.textContent).toContain("sk-ant-••••9876");
    expect(alert.textContent).toContain(expectedReason);
    expect(alert.textContent).not.toContain(SYNTHETIC_ANTHROPIC);

    // Retry after keychain unlocks -> succeeds and commits cleaned text.
    failAnthropic = false;
    await user.click(within(alert).getByRole("button", { name: "Retry failed" }));

    await waitFor(() => expect(screen.queryByRole("region", { name: "API key paste review" })).toBeNull());
    expect(field).toHaveValue("Keys:");
  });

  it("removes remaining failed keys via Remove remaining without leaking raw secrets", async () => {
    const user = userEvent.setup();
    createKeychainStub(
      [
        { engine_id: "openai-team", name: "OpenAI · Atlas Team", choice: "not_asked" },
        { engine_id: "anthropic-personal", name: "Anthropic · Personal", choice: "not_asked" },
      ],
      async (engineId) => {
        if (engineId === "anthropic-personal") {
          throw new ApiFailure(KEYCHAIN_LOCKED, "Keychain locked", 423);
        }
        return { engine_id: engineId, name: engineId, choice: "saved" };
      },
    );

    render(<Composer thread={baseThread} engine={steerEngine} showContext />);
    const field = screen.getByRole("textbox");
    pasteText(field, `Run check:\n${SYNTHETIC_OPENAI}\n${SYNTHETIC_ANTHROPIC}`);

    const review = screen.getByRole("region", { name: "API key paste review" });
    await waitFor(() =>
      expect(within(review).getByRole("button", { name: "Store selected in keychain" })).toBeEnabled(),
    );
    await user.click(within(review).getByRole("button", { name: "Store selected in keychain" }));

    const alert = await within(review).findByRole("alert");
    await user.click(within(alert).getByRole("button", { name: "Remove remaining" }));

    await waitFor(() => expect(screen.queryByRole("region", { name: "API key paste review" })).toBeNull());
    expect(field).toHaveValue("Run check:");
    expect(localStorage.getItem("orbyn.drafts.v1") ?? "").not.toContain(SYNTHETIC_ANTHROPIC);
  });

  it("supports false-positive dismissal via Keep as text", async () => {
    const user = userEvent.setup();
    render(<Composer thread={baseThread} engine={steerEngine} showContext />);
    const field = screen.getByRole("textbox");

    pasteText(field, `Fixture token: ${SYNTHETIC_OPENAI}`);
    const review = screen.getByRole("region", { name: "API key paste review" });
    await user.click(within(review).getByRole("button", { name: /^Keep as text/ }));

    await waitFor(() => expect(screen.queryByRole("region", { name: "API key paste review" })).toBeNull());
    expect(field).toHaveValue(`Fixture token: ${SYNTHETIC_OPENAI}`);
  });

  it("defaults mismatched providers to unselected with Store disabled until explicitly chosen", async () => {
    const user = userEvent.setup();
    createKeychainStub([
      { engine_id: "cursor", name: "Cursor", choice: "not_asked" },
      { engine_id: "deepseek", name: "DeepSeek", choice: "not_asked" },
    ]);

    render(<Composer thread={baseThread} engine={steerEngine} showContext />);
    const field = screen.getByRole("textbox");
    pasteText(field, `Key:\n${SYNTHETIC_OPENAI}`);

    const review = screen.getByRole("region", { name: "API key paste review" });
    const selectBtn = await within(review).findByRole("button", {
      name: "Destination connection for sk-••••1234",
    });
    expect(selectBtn).toHaveTextContent("Select destination…");
    expect(within(review).getByRole("button", { name: /^Store in connection keychain/ })).toBeDisabled();
    expect(within(review).getByRole("button", { name: "Store selected in keychain" })).toBeDisabled();

    // Selecting a destination explicitly enables Store.
    await user.click(selectBtn);
    await user.click(screen.getByRole("option", { name: "Cursor" }));
    expect(within(review).getByRole("button", { name: /^Store in connection keychain/ })).toBeEnabled();
  });

  it("prevents batch Store selected from silently overwriting key 1 when two keys target the same empty destination", async () => {
    const user = userEvent.setup();
    const secondOpenAi = `sk-test-fake-${"0".repeat(20)}5678`;
    const { savedCalls } = createKeychainStub([
      { engine_id: "openai-team", name: "OpenAI · Atlas Team", choice: "not_asked" },
    ]);

    render(<Composer thread={baseThread} engine={steerEngine} showContext />);
    const field = screen.getByRole("textbox");
    pasteText(field, `Two keys:\n${SYNTHETIC_OPENAI}\n${secondOpenAi}`);

    const review = screen.getByRole("region", { name: "API key paste review" });
    await waitFor(() =>
      expect(within(review).getByRole("button", { name: "Store selected in keychain" })).toBeEnabled(),
    );
    await user.click(within(review).getByRole("button", { name: "Store selected in keychain" }));

    // Only the first key is stored; the second remains pending requiring explicit overwrite confirmation.
    await waitFor(() => expect(savedCalls).toHaveLength(1));
    expect(savedCalls[0]).toEqual({ engineId: "openai-team", key: SYNTHETIC_OPENAI });
    expect(within(review).getByText("sk-••••5678")).toBeVisible();
    expect(within(review).getByRole("alert")).toHaveTextContent(/Skipped overwriting an existing keychain secret/i);
    expect(
      within(review).getByRole("checkbox", {
        name: /Confirm overwriting the existing keychain secret for OpenAI · Atlas Team/i,
      }),
    ).not.toBeChecked();
    expect(within(review).getByRole("button", { name: /^Store in connection keychain/ })).toBeDisabled();
  });

  it.each(["rejected", "remove_failed"] as const)(
    "treats %s keychain state as having an existing key requiring overwrite confirmation",
    async (choice) => {
      createKeychainStub([{ engine_id: "openai-personal", name: "OpenAI · Personal", choice }]);

      render(<Composer thread={baseThread} engine={steerEngine} showContext />);
      pasteText(screen.getByRole("textbox"), SYNTHETIC_OPENAI);

      const review = screen.getByRole("region", { name: "API key paste review" });
      await waitFor(() =>
        expect(
          within(review).getByRole("button", { name: "Destination connection for sk-••••1234" }),
        ).toHaveTextContent("OpenAI · Personal (existing key)"),
      );
      expect(
        within(review).getByRole("checkbox", {
          name: /Confirm overwriting the existing keychain secret for OpenAI · Personal/i,
        }),
      ).not.toBeChecked();
      expect(within(review).getByRole("button", { name: /^Store in connection keychain/ })).toBeDisabled();
    },
  );

  it("clears in-flight saveKey staging on thread switch so stale completion never mutates the new thread", async () => {
    const user = userEvent.setup();
    let resolveSave!: (value: KeyStorage) => void;
    createKeychainStub(
      [{ engine_id: "openai-team", name: "OpenAI · Atlas Team", choice: "not_asked" }],
      () =>
        new Promise<KeyStorage>((resolve) => {
          resolveSave = resolve;
        }),
    );

    const otherThread: Thread = { ...baseThread, id: "t-other", title: "Other" };
    transport.threads[otherThread.id] = otherThread;
    const { rerender } = render(<Composer thread={baseThread} engine={steerEngine} showContext />);
    pasteText(screen.getByRole("textbox"), `Secret prose:\n${SYNTHETIC_OPENAI}`);

    const review = screen.getByRole("region", { name: "API key paste review" });
    await waitFor(() =>
      expect(within(review).getByRole("button", { name: /^Store in connection keychain/ })).toBeEnabled(),
    );
    await user.click(within(review).getByRole("button", { name: /^Store in connection keychain/ }));

    // Switch threads while saveKey is still in-flight.
    rerender(<Composer thread={otherThread} engine={steerEngine} showContext />);
    expect(screen.queryByRole("region", { name: "API key paste review" })).toBeNull();

    // Resolving the stale saveKey must not mutate the new thread's draft.
    resolveSave({ engine_id: "openai-team", name: "OpenAI · Atlas Team", choice: "saved" });
    await Promise.resolve();
    expect(useUi.getState().drafts[otherThread.id] ?? "").toBe("");
    expect(useUi.getState().drafts[baseThread.id] ?? "").toBe("");
  });

  it("disambiguates multi-key buttons with cand.masked and moves focus to the next candidate on resolve", async () => {
    const user = userEvent.setup();
    render(<Composer thread={baseThread} engine={steerEngine} showContext />);
    pasteText(screen.getByRole("textbox"), `Keys:\n${SYNTHETIC_OPENAI}\n${SYNTHETIC_ANTHROPIC}`);
    const review = screen.getByRole("region", { name: "API key paste review" });
    const removeFirst = within(review).getByRole("button", { name: "Remove from message (sk-••••1234)" });
    expect(within(review).getByRole("button", { name: "Remove from message (sk-ant-••••9876)" })).toBeVisible();
    expect(within(review).getByRole("button", { name: "Keep as text (sk-••••1234)" })).toBeVisible();
    expect(within(review).getByRole("button", { name: "Store in connection keychain (sk-ant-••••9876)" })).toBeVisible();
    await user.click(removeFirst);
    expect(within(review).getByRole("button", { name: "Destination connection for sk-ant-••••9876" })).toHaveFocus();
  });

  it("preserves the active review session when a repeat secret-bearing paste arrives", () => {
    render(<Composer thread={baseThread} engine={steerEngine} showContext />);
    const field = screen.getByRole("textbox");

    expect(pasteText(field, `First:\n${SYNTHETIC_OPENAI}`)).toBe(false);
    const review = screen.getByRole("region", { name: "API key paste review" });
    expect(within(review).getByText("sk-••••1234")).toBeVisible();

    // Second secret-bearing paste is blocked and does not overwrite the active session.
    expect(pasteText(field, `Second:\n${SYNTHETIC_ANTHROPIC}`)).toBe(false);
    expect(within(review).getByText("sk-••••1234")).toBeVisible();
    expect(within(review).queryByText("sk-ant-••••9876")).toBeNull();
    expect(within(review).getByRole("alert")).toHaveTextContent(
      /Resolve the current pasted keys before pasting more credentials/i,
    );
    expect(localStorage.getItem("orbyn.drafts.v1") ?? "").not.toContain(SYNTHETIC_ANTHROPIC);
  });
});

describe("PasteKeyGuard in new-thread DraftView (#4285)", () => {
  beforeEach(() => {
    localStorage.clear();
    const service = installMockFetch();
    service.handle("PUT", "/api/projects/p-app/preferences", {
      values: { default_engine: "codex", default_model: "m", disabled_engines: [] },
    });
    useWorkspace.setState({
      projects: {
        data: [{ id: "p-app", name: "Fixture", trusted: true, is_git: true, path: "/fixture/a" } as Project],
        loading: false,
        error: null,
      },
      engines: {
        data: [{ id: "codex", name: "Codex", auth: "logged_in", installed: true, capabilities: { managed: true } } as EngineStatus],
        loading: false,
        error: null,
      },
    });
    useUi.setState({
      lastModel: { engine: "codex", model: "m", effort: null },
      drafts: { [DRAFT_KEY]: "" },
      sendShortcut: "enter",
    });
    useDraftStore.setState(useDraftStore.getInitialState(), true);
    createKeychainStub([
      { engine_id: "openai-team", name: "OpenAI · Atlas Team", choice: "not_asked" },
    ]);
  });

  afterEach(() => {
    setEngineHostApi(null);
    vi.restoreAllMocks();
    useDraftStore.setState(useDraftStore.getInitialState(), true);
    localStorage.clear();
  });

  checkReviewedSelection(() => {
    render(<DraftView projectId="p-app" />);
    return screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Message" });
  });

  it("Scenarios 4, 5 & 6: intercepts short and >32 KiB pastes before new-thread draft persistence and blocks send", async () => {
    const user = userEvent.setup();
    render(<DraftView projectId="p-app" />);
    const field = screen.getByRole("textbox", { name: "Message" });

    // Scenario 4: short text paste with synthetic key
    expect(pasteText(field, `Start with:\n${SYNTHETIC_OPENAI}`)).toBe(false);
    expect(useUi.getState().drafts[DRAFT_KEY] ?? "").not.toContain(SYNTHETIC_OPENAI);
    expect(localStorage.getItem("orbyn.drafts.v1") ?? "").not.toContain(SYNTHETIC_OPENAI);
    expect(wireWrites().filter((call) => call.path === "/api/threads")).toHaveLength(0);
    expect(wire().filter((call) => call.path.includes("/attachments"))).toHaveLength(0);

    // Scenario 6: Send button and Enter are blocked while pending
    const blockedBtn = screen.getByRole("button", { name: "Send blocked until keys reviewed" });
    expect(blockedBtn).toBeDisabled();
    fireEvent.keyDown(field, { key: "Enter" });
    fireEvent.keyDown(field, { key: "Enter", metaKey: true });
    expect(wireWrites().filter((call) => call.path === "/api/threads")).toHaveLength(0);

    // Remove key -> prose commits and review closes
    await user.click(screen.getByRole("button", { name: /^Remove from message/ }));
    await waitFor(() => expect(screen.queryByRole("region", { name: "API key paste review" })).toBeNull());
    expect(field).toHaveValue("Start with:");

    // Scenario 5: >32 KiB paste with synthetic key in new-thread composer
    const large = `Notes\n${SYNTHETIC_ANTHROPIC}\n${"y".repeat(LARGE_PASTE_BYTES + 50)}`;
    expect(pasteText(field, large)).toBe(false);
    expect(useUi.getState().drafts[DRAFT_KEY] ?? "").not.toContain(SYNTHETIC_ANTHROPIC);
    expect(localStorage.getItem("orbyn.drafts.v1") ?? "").not.toContain(SYNTHETIC_ANTHROPIC);
    expect(screen.getByRole("region", { name: "API key paste review" })).toBeVisible();
  });
});
