// @vitest-environment node
import { expect, it } from "vitest";
import { createMockApi } from "../api";

it("serves DeepSeek's real npm install guidance and upstream vendor page when dsh is missing", () => {
  const api = createMockApi();
  api.reset("providers-deepseek-missing");
  expect(api.handle("GET", "/api/engines/deepseek/installs").body).toMatchObject({
    install_command: "npm install -g --ignore-scripts @deepseek-ai/dsh",
    vendor_page: { url: "https://github.com/deepseek-ai/deepseek-harness", domain: "github.com" },
  });
  const providers = api.handle("GET", "/api/providers").body as { install_commands?: Record<string, string> };
  expect(providers.install_commands?.deepseek).toBe(
    "npm install -g --ignore-scripts @deepseek-ai/dsh",
  );
});

it("keeps the default DeepSeek fixture aligned with passive auth and external npm guidance", () => {
  const api = createMockApi();
  const deepseek = (api.handle("GET", "/api/engines").body as { id: string }[]).find((engine) => engine.id === "deepseek");
  expect(deepseek).toMatchObject({
    name: "DeepSeek Harness",
    auth: "logged_out",
    update_command: "npm install -g --ignore-scripts @deepseek-ai/dsh",
    manual_hint: expect.stringContaining("npm install -g --ignore-scripts @deepseek-ai/dsh"),
  });
});

it("keeps default mock fixtures free of duplicate Cursor Agent, contradictory Pi copy, raw claude_personal profiles, and missing shortcut defaults", () => {
  const api = createMockApi();
  const engines = api.handle("GET", "/api/engines").body as { id: string; name: string }[];
  expect(engines.some((engine) => engine.id === "cursor")).toBe(true);
  expect(engines.some((engine) => engine.id === "cursor-agent")).toBe(false);

  const providers = (api.handle("GET", "/api/providers").body as { providers: { id: string; group: string; note?: string }[] }).providers;
  const piRows = providers.filter((entry) => entry.id === "pi");
  expect(piRows).toHaveLength(1);
  expect(piRows[0]?.group).toBe("not_found");
  expect(piRows[0]?.note).not.toMatch(/no driver for it yet/i);

  const readiness = api.handle("GET", "/api/engines/claude_personal/readiness").body as { profile?: string };
  expect(readiness.profile).toBe("Personal");

  const keybindings = api.handle("GET", "/api/keybindings").body as { rules: { command: string; key: string }[]; conflicts: unknown[] };
  expect(keybindings.rules.find((rule) => rule.command === "composer.dictate")?.key).toBe("mod+d");
  expect(keybindings.rules.find((rule) => rule.command === "diff.toggle")?.key).toBe("mod+shift+d");
  expect(keybindings.conflicts).toEqual([]);
});
