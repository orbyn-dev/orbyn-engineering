import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import {
  isOllamaProxyModel,
  isPreviewProvider,
  PROVIDER_BRAND_LABELS,
  ProviderLogo,
  resolveProviderBrand,
  type ProviderBrand,
  type ProviderLogoSize,
} from "./ProviderLogo";

const BRANDS: ProviderBrand[] = [
  "claude",
  "codex",
  "gemini",
  "antigravity",
  "cursor",
  "opencode",
  "ollama",
  "aider",
  "kimi",
  "deepseek",
  "custom",
];

const SIZES: ProviderLogoSize[] = [12, 13, 14, 16];

describe("ProviderLogo", () => {
  it.each(BRANDS)(
    "renders %s at every canonical size with viewBox 0 0 16 16, exact dimensions, classes, and currentColor-only paint",
    (brand) => {
      for (const size of SIZES) {
        const { container } = render(<ProviderLogo provider={brand} size={size} />);
        const svg = container.querySelector("svg");
        expect(svg).not.toBeNull();
        expect(svg).toHaveAttribute("viewBox", "0 0 16 16");
        expect(svg).toHaveAttribute("data-provider", brand);
        expect(svg).toHaveAttribute("width", String(size));
        expect(svg).toHaveAttribute("height", String(size));
        expect(svg).toHaveClass("provider-logo", `provider-logo-${size}`);

        const markup = svg?.innerHTML ?? "";
        expect(markup).not.toMatch(/#[0-9a-f]{3,8}\b/i);
        expect(markup).not.toMatch(/\brgba?\s*\(/i);

        const paintNodes = Array.from(svg?.querySelectorAll("[fill], [stroke]") ?? []);
        expect(paintNodes.length).toBeGreaterThan(0);
        for (const node of paintNodes) {
          const fill = node.getAttribute("fill");
          const stroke = node.getAttribute("stroke");
          if (fill !== null) {
            expect(["currentColor", "none"]).toContain(fill);
          }
          if (stroke !== null) {
            expect(["currentColor", "none"]).toContain(stroke);
          }
        }
      }
    },
  );

  it("defaults to size 14 and merges an optional className", () => {
    const { container } = render(<ProviderLogo provider="claude" className="extra-logo" />);
    const svg = container.querySelector("svg");
    expect(svg).toHaveAttribute("width", "14");
    expect(svg).toHaveAttribute("height", "14");
    expect(svg).toHaveClass("provider-logo", "provider-logo-14", "extra-logo");
  });

  it("resolves engine ahead of provider and falls back to provider when engine resolves to custom", () => {
    const first = render(
      <ProviderLogo engine={{ id: "codex-cli", name: "Codex" }} provider="claude" />,
    );
    expect(first.container.querySelector("svg")).toHaveAttribute("data-provider", "codex");

    const fallback = render(
      <ProviderLogo engine={{ id: "kiro", name: "Kiro" }} provider="gemini" />,
    );
    expect(fallback.container.querySelector("svg")).toHaveAttribute("data-provider", "gemini");
  });

  describe("accessibility contract", () => {
    it("exposes role=img, aria-label, and matching title by default (decorative=false)", () => {
      const { container } = render(<ProviderLogo provider="claude" />);
      const svg = container.querySelector("svg");
      expect(svg).toHaveAttribute("role", "img");
      expect(svg).toHaveAttribute("aria-label", PROVIDER_BRAND_LABELS.claude);
      expect(svg).not.toHaveAttribute("aria-hidden");
      const title = svg?.querySelector("title");
      expect(title?.textContent).toBe(PROVIDER_BRAND_LABELS.claude);
    });

    it("uses explicit label and title overrides when provided", () => {
      const withLabel = render(<ProviderLogo provider="codex" label="OpenAI Codex engine" />);
      const svg1 = withLabel.container.querySelector("svg");
      expect(svg1).toHaveAttribute("aria-label", "OpenAI Codex engine");
      expect(svg1?.querySelector("title")?.textContent).toBe("OpenAI Codex engine");

      const withTitle = render(
        <ProviderLogo provider="codex" label="OpenAI Codex engine" title="Codex CLI v0.5" />,
      );
      const svg2 = withTitle.container.querySelector("svg");
      expect(svg2).toHaveAttribute("aria-label", "OpenAI Codex engine");
      expect(svg2?.querySelector("title")?.textContent).toBe("Codex CLI v0.5");
    });

    it("hides decorative icons from assistive technology with no role, aria-label, or title", () => {
      const { container } = render(
        <ProviderLogo provider="gemini" decorative label="Ignored" title="Ignored" />,
      );
      const svg = container.querySelector("svg");
      expect(svg).toHaveAttribute("aria-hidden", "true");
      expect(svg).not.toHaveAttribute("role");
      expect(svg).not.toHaveAttribute("aria-label");
      expect(svg?.querySelector("title")).toBeNull();
    });
  });
});

describe("resolveProviderBrand", () => {
  it("checks instance_of ahead of id and name", () => {
    expect(
      resolveProviderBrand({
        instance_of: "claude-code",
        id: "codex-cli",
        name: "Gemini CLI",
      }),
    ).toBe("claude");

    expect(
      resolveProviderBrand({
        instance_of: "unknown-engine",
        id: "cursor-agent",
        name: "Ollama",
      }),
    ).toBe("cursor");

    expect(
      resolveProviderBrand({
        instance_of: null,
        id: "my-custom-id",
        name: "OpenCode",
      }),
    ).toBe("opencode");
  });

  it.each<[string, ProviderBrand]>([
    ["claude", "claude"],
    ["Claude SDK", "claude"],
    ["Claude Code", "claude"],
    ["claude-code", "claude"],
    ["anthropic", "claude"],
    ["codex", "codex"],
    ["Codex", "codex"],
    ["codex-cli", "codex"],
    ["openai-codex", "codex"],
    ["gemini", "gemini"],
    ["Gemini CLI", "gemini"],
    ["acp-gemini", "gemini"],
    ["gemini-acp", "gemini"],
    ["cursor", "cursor"],
    ["cursor-agent", "cursor"],
    ["Cursor", "cursor"],
    ["opencode", "opencode"],
    ["opencode_serve", "opencode"],
    ["OpenCode", "opencode"],
    ["Open Code", "opencode"],
    ["reopen codebase", "custom"],
    ["ollama", "ollama"],
    ["Ollama", "ollama"],
    ["aider", "aider"],
    ["Aider", "aider"],
    ["kimi", "kimi"],
    ["kimi-cli", "kimi"],
    ["Kimi Code", "kimi"],
    ["deepseek", "deepseek"],
    ["DeepSeek", "deepseek"],
    ["deepseek-harness", "deepseek"],
    ["dsh", "deepseek"],
    ["@deepseek-ai/dsh", "deepseek"],
    ["antigravity", "antigravity"],
    ["Antigravity", "antigravity"],
    ["agy", "antigravity"],
    ["agy-cli", "antigravity"],
    ["strategy", "custom"],
    ["kiro", "custom"],
    ["mistral-vibe", "custom"],
    ["droid", "custom"],
    ["", "custom"],
  ])("maps %j -> %s", (input, expected) => {
    expect(resolveProviderBrand(input)).toBe(expected);
  });

  it("maps null and undefined to custom", () => {
    expect(resolveProviderBrand(null)).toBe("custom");
    expect(resolveProviderBrand(undefined)).toBe("custom");
    expect(resolveProviderBrand({})).toBe("custom");
  });
});

describe("isOllamaProxyModel", () => {
  it("returns true for models marked as Ollama in description or id prefix", () => {
    expect(isOllamaProxyModel({ id: "qwen3:0.6b", description: "Ollama model" })).toBe(true);
    expect(isOllamaProxyModel({ id: "ollama/llama3.2", label: "Llama 3.2" })).toBe(true);
  });

  it("returns false for non-Ollama models", () => {
    expect(isOllamaProxyModel({ id: "gpt-5.4", description: "Default model" })).toBe(false);
  });
});

describe("isPreviewProvider", () => {
  it("returns true for DeepSeek targets and false for GA or unknown targets", () => {
    expect(isPreviewProvider("deepseek")).toBe(true);
    expect(isPreviewProvider("DeepSeek")).toBe(true);
    expect(isPreviewProvider("deepseek-harness")).toBe(true);
    expect(isPreviewProvider("dsh")).toBe(true);
    expect(isPreviewProvider("@deepseek-ai/dsh")).toBe(true);
    expect(isPreviewProvider({ id: "deepseek", name: "DeepSeek Harness" })).toBe(true);
    expect(isPreviewProvider({ instance_of: "dsh", id: "custom-1" })).toBe(true);

    expect(isPreviewProvider("claude")).toBe(false);
    expect(isPreviewProvider("codex")).toBe(false);
    expect(isPreviewProvider({ id: "gemini-cli", name: "Gemini CLI" })).toBe(false);
    expect(isPreviewProvider(null)).toBe(false);
    expect(isPreviewProvider(undefined)).toBe(false);
  });
});
