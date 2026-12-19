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
