/**
 * The grouped provider list as the service builds it (`GET /api/providers`): the labels come from the
 * same facts the crew router filters read, so a mock engine that cannot be gated reads Unmanaged.
 * Only what the mock engines can show is derived; the rest are the service's fixed rows.
 */
import type { EngineStatus } from "../src/api/types.ts";
import type { ProviderEntry } from "../src/generated/ProviderEntry.ts";
import type { ProviderList } from "../src/generated/ProviderList.ts";

/** Known ACP engines the service has only run against a test agent, with the program each starts. */
const UNVERIFIED: Record<string, { program: string; own?: string }> = {
  cursor: { program: "cursor-agent", own: "Starts over ACP. Not verified on a real install." },
  deepseek: { program: "dsh", own: "Starts over ACP via dsh. Preview." },
  droid: { program: "droid" },
  glm: { program: "glm-acp-agent" },
  kimi: { program: "kimi" },
  kiro: { program: "kiro-cli" },
  "mistral-vibe": { program: "vibe-acp" },
  omp: { program: "omp" },
};
/**
 * The first-class families with a page of their own (`provider_list.rs`, BETA_DETAIL). The service
 * answers `openable` for these and for every engine whose tier is not native, so in practice every
 * registered engine opens a page — Kimi Code and a named instance included.
 */
const FIRST_CLASS = ["claude", "codex", "opencode", "cursor", "pi", "kiro", "muse", "fx", "antigravity", "grok", "gemini", "deepseek"];

const planned = (id: string, name: string, note: string): ProviderEntry =>
  ({ id, name, group: "planned", labels: ["planned"], note, registered: false, openable: false });

export function providerList(engines: EngineStatus[]): ProviderList {
  const rows: ProviderEntry[] = engines.map((engine) => {
    const family = engine.instance_of ?? engine.id;
    const broken = engine.compatibility?.status === "broken";
    const unverified = engine.installed && !broken && engine.tier === "acp" ? UNVERIFIED[family] : undefined;
    const labels: ProviderEntry["labels"] = [];
    if (!engine.installed) labels.push("not_found");
    if (engine.installed && broken) labels.push("cant_start");
    if (engine.installed && (!engine.capabilities.managed || !engine.capabilities.approvals)) labels.push("unmanaged");
    if (engine.installed && engine.compatibility && !broken) labels.push("limited_support");
    if (unverified) labels.push("not_verified");
    const group: ProviderEntry["group"] = !engine.installed ? "not_found" : broken ? "cant_start" : unverified ? (unverified.own ? "found" : "more") : "in_use";
    return { id: engine.id, name: engine.name, group, labels, registered: true,
      openable: FIRST_CLASS.includes(family) || engine.tier !== "native",
      note: unverified ? unverified.own ?? unverified.program : engine.compatibility?.message };
  });
  // The fixed rows ride with the full fixture set, so a scenario that keeps two engines shows only those.
  const full = engines.some((engine) => engine.id === "cursor");
  return {
    providers: [
      ...rows,
      ...(full ? [{ id: "antigravity", name: "Antigravity", group: "cant_start", labels: ["cant_start"], registered: false, openable: false,
        note: "Antigravity.app is installed, but it has no ACP server Orbyn can start." } satisfies ProviderEntry] : []),
      ...(full && !engines.some((engine) => engine.id === "grok") ? [{ id: "grok", name: "Grok Build", group: "not_found", labels: ["not_found"], registered: false, openable: false,
        note: "Found a program named grok at /usr/local/bin/grok, but it is not xAI’s Grok CLI. Orbyn does not use it. Get xAI’s own Grok Build from xAI’s official page." } satisfies ProviderEntry] : []),
      ...(full && !engines.some((engine) => engine.id === "pi") ? [{ id: "pi", name: "Pi", group: "not_found", labels: ["not_found"], registered: false, openable: false,
        note: "External ACP CLI. Not installed on this computer." } satisfies ProviderEntry] : []),
      planned("muse", "Muse Code", "Muse Code speaks its own protocol, not ACP. Orbyn has no driver for it yet."),
      planned("zcode", "ZCode", "Uses a private protocol. Not built."),
    ],
  };
}
