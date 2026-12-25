import { render, waitFor } from "@testing-library/react";
import { beforeAll, describe, expect, it, vi } from "vitest";
import {
  isOllamaProxyModel,
  isPreviewProvider,
  loadExtendedBrandMarks,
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
  "pi",
  "kiro",
  "devin",
  "fx",
  "muse",
  "grok",
  "openrouter",
  "copilot",
  "cline",
  "droid",
  "glm",
  "mistral-vibe",
  "kilo",
  "hermes",
  "commandcode",
  "omp",
  "goose",
  "qwen",
  "minimax",
  "amp",
  "auggie",
  "junie",
  "custom",
];

const SIZES: ProviderLogoSize[] = [12, 13, 14, 16, 20];

const GRADIENT_BRANDS: ProviderBrand[] = [
  "gemini",
  "antigravity",
  "muse",
  "minimax",
  "omp",
];

const ADAPTIVE_PAINT_BRANDS: ProviderBrand[] = [
  "opencode",
  "qwen",
  "aider",
  "commandcode",
  "omp",
];

describe("ProviderLogo lazy catalog", () => {
  it("renders a valid fallback SVG with data-provider immediately and upgrades once extended marks load", async () => {
    const { container } = render(<ProviderLogo provider="deepseek" size={16} />);
    const svg = container.querySelector("svg");
    expect(svg).not.toBeNull();
    expect(svg).toHaveAttribute("data-provider", "deepseek");
    expect(svg?.querySelectorAll("path").length).toBeGreaterThan(0);

    await waitFor(() => {
      const upgraded = container.querySelector("svg");
      expect(upgraded).toHaveAttribute("viewBox", "0 0 24 24");
    });
  });

  it("clears cached rejection so a transient extended-marks load failure can recover on retry", async () => {
    vi.resetModules();
    vi.doMock("./providerLogos/extendedMarks", () => ({
      get EXTENDED_BRAND_MARKS() {
        throw new Error("extended marks chunk unavailable");
      },
    }));
    try {
      const fresh = await import("./ProviderLogo");
      await expect(fresh.loadExtendedBrandMarks()).rejects.toThrow("extended marks chunk unavailable");
      vi.doUnmock("./providerLogos/extendedMarks");
      const marks = await fresh.loadExtendedBrandMarks();
      expect(marks.deepseek).toBeDefined();
    } finally {
      vi.doUnmock("./providerLogos/extendedMarks");
      vi.resetModules();
    }
  });
});

describe("ProviderLogo", () => {
  beforeAll(async () => {
    await loadExtendedBrandMarks();
  });

  it("covers all 33 canonical brands in PROVIDER_BRAND_LABELS", () => {
    expect(BRANDS).toHaveLength(33);
    expect(Object.keys(PROVIDER_BRAND_LABELS).sort()).toEqual([...BRANDS].sort());
  });

  it.each(BRANDS)(
    "renders %s at every canonical size with valid viewBox, dimensions, preserveAspectRatio, and shapes",
    (brand) => {
      for (const size of SIZES) {
        const { container } = render(<ProviderLogo provider={brand} size={size} />);
        const svg = container.querySelector("svg");
        expect(svg).not.toBeNull();
        expect(svg?.getAttribute("viewBox")).toMatch(/^-?\d+(?:\.\d+)?(?:\s+-?\d+(?:\.\d+)?){3}$/);
        expect(svg).toHaveAttribute("preserveAspectRatio", "xMidYMid meet");
        expect(svg).toHaveAttribute("data-provider", brand);
        expect(svg).toHaveAttribute("width", String(size));
        expect(svg).toHaveAttribute("height", String(size));
        expect(svg).toHaveClass("provider-logo", `provider-logo-${size}`);

        const shapes = Array.from(svg?.querySelectorAll("path, rect") ?? []);
        expect(shapes.length).toBeGreaterThan(0);

        // No raster <image> or expensive <filter> elements anywhere in provider marks.
        expect(svg?.querySelector("image")).toBeNull();
        expect(svg?.querySelector("filter")).toBeNull();
      }
    },
  );

  it.each(GRADIENT_BRANDS)(
    "scopes gradient IDs uniquely across sibling %s instances with matching url(#...) refs",
    (brand) => {
      const { container } = render(
        <div>
          <ProviderLogo provider={brand} size={16} />
          <ProviderLogo provider={brand} size={16} />
        </div>,
      );
      const svgs = Array.from(container.querySelectorAll("svg"));
      expect(svgs).toHaveLength(2);

      const allIds: string[] = [];
      for (const svg of svgs) {
        const gradients = Array.from(svg.querySelectorAll("linearGradient, radialGradient"));
        expect(gradients.length).toBeGreaterThan(0);
        const localIds = gradients.map((node) => node.getAttribute("id") ?? "");
        for (const id of localIds) {
          expect(id).not.toBe("");
          expect(id).not.toContain(":");
          allIds.push(id);
        }

        const urlRefs = Array.from(svg.querySelectorAll("[fill^='url(#']"))
          .map((node) => node.getAttribute("fill") ?? "")
          .map((fill) => /^url\(#(.+)\)$/.exec(fill)?.[1] ?? "");
        expect(urlRefs.length).toBeGreaterThan(0);
        for (const ref of urlRefs) {
          expect(localIds).toContain(ref);
        }
      }

      // Zero cross-instance ID collisions.
      expect(new Set(allIds).size).toBe(allIds.length);
    },
  );

  it.each(ADAPTIVE_PAINT_BRANDS)(
    "emits adaptive light/dark CSS custom properties for %s",
    (brand) => {
      const { container } = render(<ProviderLogo provider={brand} size={16} />);
      const adaptiveNodes = Array.from(
        container.querySelectorAll('[data-logo-fill="adaptive"], [data-logo-stroke="adaptive"]'),
      );
      expect(adaptiveNodes.length).toBeGreaterThan(0);

      for (const node of adaptiveNodes) {
        const style = node.getAttribute("style") ?? "";
        if (node.getAttribute("data-logo-fill") === "adaptive") {
          expect(style).toContain("--pl-light:");
          expect(style).toContain("--pl-dark:");
        }
        if (node.getAttribute("data-logo-stroke") === "adaptive") {
          expect(style).toContain("--pl-stroke-light:");
          expect(style).toContain("--pl-stroke-dark:");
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

    const knownEngine = render(
      <ProviderLogo engine={{ id: "kiro", name: "Kiro" }} provider="gemini" />,
    );
    expect(knownEngine.container.querySelector("svg")).toHaveAttribute("data-provider", "kiro");

    const fallback = render(
      <ProviderLogo engine={{ id: "unknown-agent", name: "Unknown Agent" }} provider="gemini" />,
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

  it("disambiguates cursor vs grok and omp vs pi", () => {
    expect(resolveProviderBrand({ id: "cursor", name: "Grok Build (Cursor)" })).toBe("cursor");
    expect(resolveProviderBrand("Grok Build (Cursor)")).toBe("cursor");
    expect(resolveProviderBrand({ id: "grok", name: "Grok" })).toBe("grok");
    expect(resolveProviderBrand({ id: "grok-build", name: "Grok Build" })).toBe("grok");
    expect(resolveProviderBrand("xai")).toBe("grok");

    expect(resolveProviderBrand({ id: "omp", name: "Oh My Pi" })).toBe("omp");
    expect(resolveProviderBrand("Oh My Pi")).toBe("omp");
    expect(resolveProviderBrand("oh-my-pi")).toBe("omp");
    expect(resolveProviderBrand({ id: "pi", name: "Pi" })).toBe("pi");
    expect(resolveProviderBrand("pi-acp")).toBe("pi");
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
    ["openai", "codex"],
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
    ["moonshot", "kimi"],
    ["deepseek", "deepseek"],
    ["DeepSeek", "deepseek"],
    ["deepseek-harness", "deepseek"],
    ["dsh", "deepseek"],
    ["@deepseek-ai/dsh", "deepseek"],
    ["antigravity", "antigravity"],
    ["Antigravity", "antigravity"],
    ["agy", "antigravity"],
    ["agy-cli", "antigravity"],
    ["pi", "pi"],
    ["pi-acp", "pi"],
    ["kiro", "kiro"],
    ["devin", "devin"],
    ["fx", "fx"],
    ["muse", "muse"],
    ["muse-code", "muse"],
    ["Muse Code", "muse"],
    ["grok", "grok"],
    ["grok-build", "grok"],
    ["xai", "grok"],
    ["openrouter", "openrouter"],
    ["open-router", "openrouter"],
    ["OpenRouter", "openrouter"],
    ["copilot", "copilot"],
    ["github-copilot", "copilot"],
    ["GitHub Copilot", "copilot"],
    ["cline", "cline"],
    ["droid", "droid"],
    ["factory-droid", "droid"],
    ["Factory Droid", "droid"],
    ["glm", "glm"],
    ["glm-acp-agent", "glm"],
    ["zai", "glm"],
    ["z-ai", "glm"],
    ["zhipu", "glm"],
    ["mistral", "mistral-vibe"],
    ["mistral-vibe", "mistral-vibe"],
    ["Mistral Vibe", "mistral-vibe"],
    ["vibe", "mistral-vibe"],
    ["kilo", "kilo"],
    ["kilocode", "kilo"],
    ["Kilo Code", "kilo"],
    ["hermes", "hermes"],
    ["Hermes Agent", "hermes"],
    ["nousresearch", "hermes"],
    ["commandcode", "commandcode"],
    ["command-code", "commandcode"],
    ["Command Code", "commandcode"],
    ["omp", "omp"],
    ["oh-my-pi", "omp"],
    ["Oh My Pi", "omp"],
    ["goose", "goose"],
    ["Goose", "goose"],
    ["qwen", "qwen"],
    ["qwen-code", "qwen"],
    ["minimax", "minimax"],
    ["minimax-code", "minimax"],
    ["amp", "amp"],
    ["amp-acp", "amp"],
    ["auggie", "auggie"],
    ["augment", "auggie"],
    ["junie", "junie"],
    ["strategy", "custom"],
    ["custom-agent", "custom"],
    ["mystery-acp", "custom"],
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
