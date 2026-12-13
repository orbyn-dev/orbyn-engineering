import type { EngineStatus } from "../../../api/types";

export const SUPPORTED_PROVIDER_FAMILIES: readonly { id: string; name: string; description: string }[] = [
  { id: "claude", name: "Claude", description: "Anthropic Claude Code via Agent SDK or CLI" },
  { id: "codex", name: "Codex", description: "OpenAI Codex CLI" },
  { id: "opencode", name: "OpenCode", description: "OpenCode 2.0+ coding agent" },
  { id: "cursor", name: "Cursor", description: "Cursor agent CLI over ACP" },
  { id: "pi", name: "Pi", description: "Pi coding agent" },
  { id: "kiro", name: "Kiro", description: "Kiro agent CLI over ACP" },
  { id: "muse", name: "Muse", description: "Muse Code agent" },
  { id: "fx", name: "FX", description: "fx agent runtime over ACP" },
  { id: "acp", name: "ACP", description: "Custom Agent Client Protocol command" },
  { id: "antigravity", name: "Antigravity", description: "Antigravity agent runtime" },
  { id: "grok", name: "Grok", description: "Grok CLI agent" },
  { id: "gemini", name: "Gemini", description: "Google Gemini CLI over ACP" },
  { id: "deepseek", name: "DeepSeek", description: "DeepSeek Harness (dsh) over ACP · Preview" },
];

const DETAIL_FAMILIES = new Set([
  "claude",
  "codex",
  "opencode",
  "cursor",
  "pi",
  "kiro",
  "muse",
  "fx",
  "antigravity",
  "grok",
  "gemini",
  "deepseek",
]);

export const GEMINI_HOMEBREW_COMMAND = "brew install gemini-cli";
export const GEMINI_LOGIN_NOTE = "Run gemini to sign in with Google; Orbyn never stores Google credentials.";
export const GEMINI_ACP_DETAIL_NOTICE =
  "Orbyn runs Google’s official Gemini CLI directly over ACP with your own CLI login and no credential proxy, and never stores or extracts tokens.";

/** Detail pages exist for all supported provider families except custom ACP commands and unknown drivers. */
export function hasProviderDetailForDriver(driver: string): boolean {
  return DETAIL_FAMILIES.has(driver);
}

/** Detail pages exist only for supported provider families, including named instances. */
export function hasProviderDetail(engine: EngineStatus): boolean {
  return hasProviderDetailForDriver(engine.instance_of ?? engine.id);
}
