import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { JsonValue } from "../../../api/types";
import type { ScopedPreferencesChange } from "../../../generated/ScopedPreferencesChange";
import type { ScopedPreferencesResult } from "../../../generated/ScopedPreferencesResult";
import { installMockFetch } from "../../../test-support";
import { SettingsScopeProvider } from "../../settings/rows/SettingsScopeContext";
import { ThreadsSection } from "../../settings/pages/Threads";

const CONTEXT_KEYS = new Map<string, JsonValue>([
  ["context_recovery_host_trigger", false],
  ["context_handoff_token_cap", 16000],
  ["context_handoff_auto_rotate", true],
]);

function installSettingsFetchWithHandoffPreferences() {
  installMockFetch();
  const baseFetch = vi.mocked(fetch).getMockImplementation()!;
  const values = new Map<string, JsonValue>(CONTEXT_KEYS);
  const writes: ScopedPreferencesChange[] = [];

  vi.mocked(fetch).mockImplementation(async (input, init) => {
    const url = String(input);
    const method = (init?.method ?? "GET").toUpperCase();

    if (url === "/api/settings/preferences/query" && method === "POST") {
      const parsed = JSON.parse(String(init?.body ?? "{}")) as { keys?: string[] };
      const keys = parsed.keys ?? [];
      if (keys.includes("context_handoff_token_cap")) {
        const res = await baseFetch(input, init);
        const body = (await res.json()) as ScopedPreferencesResult;
        const extraRows = keys
          .filter((key) => CONTEXT_KEYS.has(key) && !body.rows.some((row) => row.key === key))
          .map((key) => {
            const fallback = CONTEXT_KEYS.get(key) ?? null;
            const current = values.get(key) ?? fallback;
            const source = current === fallback ? ("default" as const) : ("global" as const);
            const env = { key, value: current, default: fallback, source, project_scoped: true };
            return {
              key,
              value: current,
              mixed: false,
              default: fallback,
              project_scoped: true,
              revision: `rev:${key}:${JSON.stringify(current)}`,
              environment: env,
              members: [],
              overrides: [],
            };
          });
        return new Response(JSON.stringify({ ...body, rows: [...body.rows, ...extraRows] }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
    }

    if (url === "/api/settings/preferences" && method === "PUT") {
      const payload = JSON.parse(String(init?.body ?? "{}")) as ScopedPreferencesChange;
      writes.push(payload);
      let handledContextEdit = false;
      for (const [key, edit] of Object.entries(payload.edits)) {
        if (!CONTEXT_KEYS.has(key) || !edit) continue;
        handledContextEdit = true;
        if (edit.op === "set") values.set(key, edit.value);
        else if (edit.op === "inherit") values.set(key, CONTEXT_KEYS.get(key) ?? null);
      }
      if (handledContextEdit) {
        const rows = [...CONTEXT_KEYS.keys()].map((key) => {
          const fallback = CONTEXT_KEYS.get(key) ?? null;
          const current = values.get(key) ?? fallback;
          const source = current === fallback ? ("default" as const) : ("global" as const);
          const env = { key, value: current, default: fallback, source, project_scoped: true };
          return {
            key,
            value: current,
            mixed: false,
            default: fallback,
            project_scoped: true,
            revision: `rev:${key}:${JSON.stringify(current)}`,
            environment: env,
            members: [],
            overrides: [],
          };
        });
        return new Response(
          JSON.stringify({
            catalog: { version: payload.membership_version, groups: [], metadata_complete: true, selection: { kind: "all_projects" } },
            rows,
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        );
      }
    }

    return baseFetch(input, init);
  });

  return { writes };
}

beforeEach(() => {
  window.location.hash = "";
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("Settings › Threads › Context handoff controls", () => {
  it("renders Handoff token budget (1K–64K, default 16K) and Auto-rotate toggle (default On) and persists updates", async () => {
    const { writes } = installSettingsFetchWithHandoffPreferences();
    const user = userEvent.setup();

    render(
      <SettingsScopeProvider section="threads">
        <ThreadsSection />
      </SettingsScopeProvider>,
    );

    const budgetInput = await screen.findByRole("spinbutton", { name: "Handoff token budget" });
    expect(budgetInput).toHaveValue(16000);

    const preset = screen.getByRole("button", { name: "Handoff token budget preset" });
    expect(preset).toHaveTextContent("16K (default)");

    const autoRotate = screen.getByRole("switch", { name: "Auto-rotate session when context is full" });
    expect(autoRotate).toBeChecked();

    await user.click(preset);
    await user.click(within(screen.getByRole("listbox", { name: "Handoff token budget preset" })).getByRole("option", { name: "32K" }));
    await waitFor(() => expect(writes).toHaveLength(1));
    expect(writes[0]?.edits).toEqual({ context_handoff_token_cap: { op: "set", value: 32000 } });
    await waitFor(() => expect(screen.getByRole("spinbutton", { name: "Handoff token budget" })).toBeEnabled());

    const reloadedBudgetInput = screen.getByRole("spinbutton", { name: "Handoff token budget" });
    expect(reloadedBudgetInput).toHaveValue(32000);
    await user.clear(reloadedBudgetInput);
    await user.type(reloadedBudgetInput, "99999");
    fireEvent.blur(reloadedBudgetInput);
    await waitFor(() => expect(writes).toHaveLength(2));
    expect(writes[1]?.edits).toEqual({ context_handoff_token_cap: { op: "set", value: 64000 } });
    await waitFor(() => expect(screen.getByRole("spinbutton", { name: "Handoff token budget" })).toHaveValue(64000));

    const autoRotateReloaded = await waitFor(() => {
      const sw = screen.getByRole("switch", { name: "Auto-rotate session when context is full" });
      expect(sw).toBeEnabled();
      return sw;
    });
    await user.click(autoRotateReloaded);
    await waitFor(() => expect(writes).toHaveLength(3));
    expect(writes[2]?.edits).toEqual({ context_handoff_auto_rotate: { op: "set", value: false } });
    await waitFor(() => expect(screen.getByRole("switch", { name: "Auto-rotate session when context is full" })).not.toBeChecked());
  });
});
