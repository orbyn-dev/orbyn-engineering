import { expect, it } from "vitest";
import { engines } from "./fixtures";
import { providerList } from "./providers";

it("shows the refused Grok row in the full fixture when no Grok engine exists", () => {
  const rows = providerList(engines.filter((engine) => engine.id !== "grok")).providers.filter((entry) => entry.id === "grok");
  expect(rows).toHaveLength(1);
  expect(rows[0]).toMatchObject({ group: "not_found", labels: ["not_found"], registered: false, openable: false });
  expect(rows[0]?.note).toContain("not xAI’s Grok CLI");
});

it("prefers a registered Grok engine over the refused fixture row", () => {
  const cursor = engines.find((engine) => engine.id === "cursor")!;
  const grok = { ...cursor, id: "grok", name: "Grok Build" };
  const rows = providerList([...engines.filter((engine) => engine.id !== "grok"), grok]).providers.filter((entry) => entry.id === "grok");
  expect(rows).toHaveLength(1);
  expect(rows[0]).toMatchObject({ id: "grok", name: "Grok Build", registered: true });
  expect(rows[0]?.note ?? "").not.toContain("not xAI’s Grok CLI");
});

const acp = (id: string, name: string, installed = true, managed = false) => {
  const cursor = engines.find((engine) => engine.id === "cursor")!;
  return { ...cursor, id, name, tier: "acp" as const, installed, path: installed ? `/usr/local/bin/${id}` : null, version: null,
    capabilities: { ...cursor.capabilities, managed, approvals: managed } };
};

it("writes the program alone as an ACP row's line, with Unmanaged and Not verified", () => {
  const row = providerList([acp("kiro", "Kiro")]).providers.find((entry) => entry.id === "kiro");
  expect(row).toMatchObject({ group: "more", labels: ["unmanaged", "not_verified"], note: "kiro-cli", openable: true });
});

it("leaves Kimi Code without Unmanaged, because it asks before it acts", () => {
  const row = providerList([acp("kimi", "Kimi Code", true, true)]).providers.find((entry) => entry.id === "kimi");
  expect(row).toMatchObject({ group: "more", labels: ["not_verified"], note: "kimi", openable: true });
});

it("gives a missing ACP engine only Not found, and no program line to open", () => {
  const row = providerList([acp("kiro", "Kiro", false)]).providers.find((entry) => entry.id === "kiro");
  expect(row).toMatchObject({ group: "not_found", labels: ["not_found"], openable: true });
  expect(row?.note).toBeUndefined();
});

it("answers openable as the service does: the first-class families, and any engine whose tier is not native", () => {
  const cursor = engines.find((engine) => engine.id === "cursor")!;
  const opencode = { ...cursor, id: "opencode", name: "OpenCode", installed: true };
  const rows = providerList([acp("kimi", "Kimi Code", true, true), opencode]).providers;
  expect(rows.find((entry) => entry.id === "kimi")?.openable).toBe(true);
  expect(rows.find((entry) => entry.id === "opencode")?.openable).toBe(true);
  expect(providerList(engines).providers.find((entry) => entry.id === "claude")?.openable).toBe(true);
  expect(providerList(engines).providers.find((entry) => entry.id === "codex")?.openable).toBe(true);
});

it("opens the first-class families the page is built for, not only the three the beta cut left", () => {
  // The mock used to answer the old three-family beta cut, so the dev app refused the pages the app
  // builds: Cursor, Pi, Kiro, Muse, fx, Antigravity and Grok. The service answers every first-class
  // family, installed or not (provider_list.rs, BETA_DETAIL).
  for (const id of ["cursor", "pi", "kiro", "muse", "fx", "antigravity", "grok", "gemini", "deepseek"]) {
    expect(providerList([acp(id, id, false)]).providers.find((entry) => entry.id === id)?.openable, id).toBe(true);
  }
});

it("lists DeepSeek in Found with its preview note and marks it openable", () => {
  const row = providerList([acp("deepseek", "DeepSeek", true, true)]).providers.find((entry) => entry.id === "deepseek");
  expect(row).toMatchObject({
    group: "found",
    labels: ["not_verified"],
    note: "Starts over ACP via dsh. Preview.",
    registered: true,
    openable: true,
  });
});
