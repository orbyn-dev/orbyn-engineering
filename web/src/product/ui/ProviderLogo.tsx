import type { ReactNode } from "react";
import "./providerLogo.css";

export type ProviderBrand =
  | "claude"
  | "codex"
  | "gemini"
  | "antigravity"
  | "cursor"
  | "opencode"
  | "ollama"
  | "aider"
  | "kimi"
  | "deepseek"
  | "custom";

export type ProviderLogoSize = 12 | 13 | 14 | 16;

export const PROVIDER_BRAND_LABELS: Record<ProviderBrand, string> = {
  claude: "Claude",
  codex: "Codex",
  gemini: "Gemini",
  antigravity: "Antigravity",
  cursor: "Cursor",
  opencode: "OpenCode",
  ollama: "Ollama",
  aider: "Aider",
  kimi: "Kimi",
  deepseek: "DeepSeek",
  custom: "Custom / ACP",
};

export interface ProviderIdentity {
  id?: string | null;
  instance_of?: string | null;
  name?: string | null;
}

export type ProviderLogoTarget = string | ProviderIdentity | null | undefined;

export interface ProviderLogoProps {
  provider?: string | null;
  engine?: ProviderIdentity | null;
  size?: ProviderLogoSize;
  label?: string;
  title?: string;
  decorative?: boolean;
  className?: string;
}

function resolveBrandFromText(raw?: string | null): ProviderBrand {
  if (!raw) return "custom";
  const normalized = raw.trim().toLowerCase().replace(/[^a-z0-9]+/g, " ").trim();
  if (!normalized) return "custom";
  const tokens = normalized.split(" ");

  if (tokens.includes("claude") || tokens.includes("anthropic")) return "claude";
  if (tokens.includes("codex")) return "codex";
  if (tokens.includes("antigravity") || tokens.includes("agy")) return "antigravity";
  if (tokens.includes("gemini")) return "gemini";
  if (tokens.includes("cursor")) return "cursor";
  if (tokens.includes("opencode") || /\bopen code\b/.test(normalized)) return "opencode";
  if (tokens.includes("ollama")) return "ollama";
  if (tokens.includes("aider")) return "aider";
  if (tokens.includes("kimi")) return "kimi";
  if (tokens.includes("deepseek") || tokens.includes("dsh")) return "deepseek";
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

function renderBrandMark(brand: ProviderBrand): ReactNode {
  switch (brand) {
    case "claude":
      return (
        <>
          <circle cx="8" cy="8" r="1.9" fill="currentColor" />
          <path
            d="M8 6.15V1.65M9.09 6.5L11.2 3.59M9.76 7.43L14.04 6.04M9.76 8.57L13.18 9.68M9.09 9.5L11.73 13.14M8 9.85V13.45M6.91 9.5L4.27 13.14M6.24 8.57L2.82 9.68M6.24 7.43L1.96 6.04M6.91 6.5L4.8 3.59"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.4"
            strokeLinecap="round"
          />
        </>
      );
    case "codex":
      return (
        <g fill="none" stroke="currentColor" strokeWidth="1.1">
          <rect x="6.45" y="1.8" width="4.1" height="6.8" rx="2.05" transform="rotate(0 8 8)" />
          <rect x="6.45" y="1.8" width="4.1" height="6.8" rx="2.05" transform="rotate(60 8 8)" />
          <rect x="6.45" y="1.8" width="4.1" height="6.8" rx="2.05" transform="rotate(120 8 8)" />
          <rect x="6.45" y="1.8" width="4.1" height="6.8" rx="2.05" transform="rotate(180 8 8)" />
          <rect x="6.45" y="1.8" width="4.1" height="6.8" rx="2.05" transform="rotate(240 8 8)" />
          <rect x="6.45" y="1.8" width="4.1" height="6.8" rx="2.05" transform="rotate(300 8 8)" />
        </g>
      );
    case "gemini":
      return (
        <path
          d="M8 1.2C8.55 5.25 10.75 7.45 14.8 8C10.75 8.55 8.55 10.75 8 14.8C7.45 10.75 5.25 8.55 1.2 8C5.25 7.45 7.45 5.25 8 1.2Z"
          fill="currentColor"
        />
      );
    case "antigravity":
      return (
        <g transform="translate(0.78 0.8) scale(0.6)">
          <path
            d="M21.751 22.607c1.34 1.005 3.35.335 1.508-1.508C17.73 15.74 18.904 1 12.037 1 5.17 1 6.342 15.74.815 21.1c-2.01 2.009.167 2.511 1.507 1.506 5.192-3.517 4.857-9.714 9.715-9.714 4.857 0 4.522 6.197 9.714 9.715z"
            fill="currentColor"
          />
        </g>
      );
    case "cursor":
      return (
        <>
          <path
            d="M8 1.4L13.7 4.7V11.3L8 14.6L2.3 11.3V4.7Z"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.25"
            strokeLinejoin="round"
          />
          <path
            d="M8 1.4L13.7 4.7L8 8L2.3 4.7Z"
            fill="currentColor"
            fillOpacity="0.22"
          />
          <path
            d="M8 8L13.7 4.7V11.3L8 14.6Z"
            fill="currentColor"
            fillOpacity="0.72"
          />
          <path
            d="M2.3 4.7L8 8M13.7 4.7L8 8V14.6"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.1"
            strokeLinejoin="round"
          />
        </>
      );
    case "opencode":
      return (
        <>
          <rect
            x="2"
            y="2"
            width="12"
            height="12"
            rx="2.5"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.35"
          />
          <path
            d="M6.4 5.2H4.9V10.8H6.4M9.6 5.2H11.1V10.8H9.6"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.3"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </>
      );
    case "ollama":
      return (
        <>
          <path
            d="M5.4 6V3.1C5.4 2.3 6.5 2.1 6.9 2.8L7.7 4.6H8.3L9.1 2.8C9.5 2.1 10.6 2.3 10.6 3.1V6C11.9 6.6 12.6 7.8 12.6 9.3C12.6 11.8 10.7 13.7 8 13.7C5.3 13.7 3.4 11.8 3.4 9.3C3.4 7.8 4.1 6.6 5.4 6Z"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.3"
            strokeLinejoin="round"
          />
          <circle cx="6.2" cy="8.6" r="0.8" fill="currentColor" />
          <circle cx="9.8" cy="8.6" r="0.8" fill="currentColor" />
          <path
            d="M7.2 10.6L8 11.3L8.8 10.6"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.15"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </>
      );
    case "aider":
      return (
        <>
          <rect
            x="1.75"
            y="2.5"
            width="12.5"
            height="11"
            rx="2.3"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.35"
          />
          <path
            d="M4.6 5.8L7.3 8L4.6 10.2M8.4 10.2H11.4"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.35"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </>
      );
    case "kimi":
      return (
        <>
          <path
            d="M10.4 12.6A5.2 5.2 0 1 1 8.8 2.6A4.1 4.1 0 1 0 12.7 10.2A5.1 5.1 0 0 1 10.4 12.6Z"
            fill="currentColor"
          />
          <path
            d="M11.8 2.2L12.3 4L14.1 4.5L12.3 5L11.8 6.8L11.3 5L9.5 4.5L11.3 4Z"
            fill="currentColor"
          />
        </>
      );
    case "deepseek":
      return (
        <>
          <path
            d="M1.7 10.2C1.7 6.8 3.6 5.4 6.2 5.4C8.1 5.4 9.2 7.0 10.6 8.0C11.2 8.5 11.8 8.1 12.0 7.1C11.2 6.0 11.4 4.5 12.7 4.4C13.3 5.2 13.3 6.0 13.1 6.6C14.0 6.8 14.3 7.7 14.1 8.7C13.5 8.6 13.0 8.3 12.6 7.9C12.0 11.1 9.6 13.5 6.0 13.5C3.2 13.5 1.7 12.1 1.7 10.2Z"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.3"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
          <path
            d="M5.2 3.8C5.0 2.8 4.3 2.3 3.5 2.4M6.3 3.8C6.5 2.8 7.2 2.3 8.0 2.4"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.3"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
          <circle cx="4.2" cy="8.9" r="0.75" fill="currentColor" />
        </>
      );
    case "custom":
      return (
        <path
          d="M6.2 2.4V5M9.8 2.4V5M4.5 5H11.5V7.8C11.5 9.7 9.9 11.2 8 11.2C6.1 11.2 4.5 9.7 4.5 7.8V5ZM8 11.2V13.8"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.35"
          strokeLinecap="round"
          strokeLinejoin="round"
        />
      );
  }
}

export function ProviderLogo({
  provider,
  engine,
  size = 14,
  label,
  title,
  decorative = false,
  className,
}: ProviderLogoProps) {
  let brand: ProviderBrand = "custom";
  if (engine) {
    brand = resolveProviderBrand(engine);
    if (brand === "custom" && provider) {
      brand = resolveProviderBrand(provider);
    }
  } else if (provider) {
    brand = resolveProviderBrand(provider);
  }

  const accessibleLabel = label ?? PROVIDER_BRAND_LABELS[brand];
  const titleText = title ?? accessibleLabel;

  return (
    <svg
      className={
        className
          ? `provider-logo provider-logo-${size} ${className}`
          : `provider-logo provider-logo-${size}`
      }
      width={size}
      height={size}
      viewBox="0 0 16 16"
      data-provider={brand}
      focusable="false"
      role={decorative ? undefined : "img"}
      aria-label={decorative ? undefined : accessibleLabel}
      aria-hidden={decorative ? "true" : undefined}
    >
      {decorative ? null : <title>{titleText}</title>}
      {renderBrandMark(brand)}
    </svg>
  );
}
