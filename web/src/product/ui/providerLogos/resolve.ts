import type { ProviderBrand, ProviderLogoTarget } from "./types";

export const PROVIDER_BRAND_LABELS: Record<ProviderBrand, string> = {
  claude: "Claude",
  codex: "Codex",
  gemini: "Gemini",
  antigravity: "Antigravity",
  cursor: "Cursor",
  opencode: "OpenCode",
  ollama: "Ollama",
  aider: "Aider",
  kimi: "Kimi Code",
  deepseek: "DeepSeek",
  pi: "Pi",
  kiro: "Kiro",
  devin: "Devin",
  fx: "fx",
  muse: "Muse Code",
  grok: "Grok",
  openrouter: "OpenRouter",
  copilot: "GitHub Copilot",
  cline: "Cline",
  droid: "Factory Droid",
  glm: "GLM",
  "mistral-vibe": "Mistral Vibe",
  kilo: "Kilo Code",
  hermes: "Hermes Agent",
  commandcode: "Command Code",
  omp: "Oh My Pi",
  goose: "Goose",
  qwen: "Qwen Code",
  minimax: "MiniMax Code",
  amp: "Amp",
  auggie: "Auggie",
  junie: "Junie",
  custom: "Custom / ACP",
};

function resolveBrandFromText(raw?: string | null): ProviderBrand {
  if (!raw) return "custom";
  const normalized = raw.trim().toLowerCase().replace(/[^a-z0-9]+/g, " ").trim();
  if (!normalized) return "custom";
  const tokens = normalized.split(" ");
  const has = (token: string) => tokens.includes(token);

  if (has("claude") || has("anthropic")) return "claude";
  if (has("codex") || has("openai")) return "codex";
  if (has("antigravity") || has("agy")) return "antigravity";
  if (has("gemini")) return "gemini";
  // Disambiguation: known engine `cursor` is labeled "Grok Build (Cursor)", so match `cursor` before `grok`.
  if (has("cursor")) return "cursor";
  if (has("grok") || has("xai")) return "grok";
  if (has("opencode") || /\bopen code\b/.test(normalized)) return "opencode";
  // Disambiguation: "Oh My Pi" contains token `pi`, so match `omp` / "oh my pi" before `pi`.
  if (has("omp") || /\boh my pi\b/.test(normalized)) return "omp";
  if (has("pi")) return "pi";
  if (has("kiro")) return "kiro";
  if (has("devin")) return "devin";
  if (has("fx")) return "fx";
  if (has("muse")) return "muse";
  if (has("ollama")) return "ollama";
  if (has("openrouter") || /\bopen router\b/.test(normalized)) return "openrouter";
  if (has("deepseek") || has("dsh")) return "deepseek";
  if (has("copilot")) return "copilot";
  if (has("cline")) return "cline";
  if (has("droid") || has("factory")) return "droid";
  if (has("kimi") || has("moonshot")) return "kimi";
  if (has("glm") || has("zai") || has("zhipu") || /\bz ai\b/.test(normalized)) return "glm";
  if (has("mistral") || has("vibe")) return "mistral-vibe";
  if (has("kilo") || has("kilocode")) return "kilo";
  if (has("aider")) return "aider";
  if (has("hermes") || has("nous") || has("nousresearch")) return "hermes";
  if (has("commandcode") || /\bcommand code\b/.test(normalized)) return "commandcode";
  if (has("goose")) return "goose";
  if (has("qwen")) return "qwen";
  if (has("minimax")) return "minimax";
  if (has("amp")) return "amp";
  if (has("auggie") || has("augment")) return "auggie";
  if (has("junie")) return "junie";
  return "custom";
}

export function resolveProviderBrand(input?: ProviderLogoTarget): ProviderBrand {
  if (!input) return "custom";
  if (typeof input === "string") return resolveBrandFromText(input);

  for (const candidate of [input.instance_of, input.id, input.name]) {
    const brand = resolveBrandFromText(candidate);
    if (brand !== "custom") return brand;
  }
  return "custom";
}

export function isPreviewProvider(target?: ProviderLogoTarget): boolean {
  return resolveProviderBrand(target) === "deepseek";
}

export function isOllamaProxyModel(model: {
  id?: string | null;
  label?: string | null;
  description?: string | null;
}): boolean {
  const id = model.id?.trim().toLowerCase() ?? "";
  if (id === "ollama" || id.startsWith("ollama/") || id.startsWith("ollama:")) {
    return true;
  }
  const description = model.description?.trim().toLowerCase() ?? "";
  if (description.includes("ollama")) return true;
  const label = model.label?.trim().toLowerCase() ?? "";
  return label.includes("ollama");
}
