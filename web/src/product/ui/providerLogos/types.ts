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
  | "pi"
  | "kiro"
  | "devin"
  | "fx"
  | "muse"
  | "grok"
  | "openrouter"
  | "copilot"
  | "cline"
  | "droid"
  | "glm"
  | "mistral-vibe"
  | "kilo"
  | "hermes"
  | "commandcode"
  | "omp"
  | "goose"
  | "qwen"
  | "minimax"
  | "amp"
  | "auggie"
  | "junie"
  | "custom";

export type ProviderLogoSize = 12 | 13 | 14 | 16 | 20;

export interface ProviderIdentity {
  id?: string | null;
  instance_of?: string | null;
  name?: string | null;
}

export type ProviderLogoTarget = string | ProviderIdentity | null | undefined;

export interface AdaptivePaint {
  light: string;
  dark: string;
}

export type ProviderPaint = string | AdaptivePaint;

export interface ProviderGradientStop {
  offset?: string | number;
  color: string;
  opacity?: number;
}

export interface ProviderLinearGradient {
  kind: "linear";
  id: string;
  x1?: string | number;
  y1?: string | number;
  x2?: string | number;
  y2?: string | number;
  gradientUnits?: "userSpaceOnUse" | "objectBoundingBox";
  stops: readonly ProviderGradientStop[];
}

export interface ProviderRadialGradient {
  kind: "radial";
  id: string;
  cx?: string | number;
  cy?: string | number;
  r?: string | number;
  fx?: string | number;
  fy?: string | number;
  gradientUnits?: "userSpaceOnUse" | "objectBoundingBox";
  stops: readonly ProviderGradientStop[];
}

export type ProviderIconGradient = ProviderLinearGradient | ProviderRadialGradient;

export interface ProviderIconPath {
  d: string;
  fill?: ProviderPaint;
  fillRule?: "evenodd" | "nonzero";
  gradientId?: string;
  stroke?: ProviderPaint;
  strokeWidth?: number;
  strokeLinecap?: "round" | "butt" | "square";
  strokeLinejoin?: "round" | "miter" | "bevel";
  opacity?: number;
}

export interface ProviderIconRect {
  x?: number;
  y?: number;
  width: number;
  height: number;
  rx?: number;
  ry?: number;
  fill?: ProviderPaint;
  gradientId?: string;
  stroke?: ProviderPaint;
  strokeWidth?: number;
}

export interface ProviderIconSpec {
  viewBox: string;
  defaultFill?: ProviderPaint;
  gradients?: readonly ProviderIconGradient[];
  rects?: readonly ProviderIconRect[];
  paths?: readonly ProviderIconPath[];
}
