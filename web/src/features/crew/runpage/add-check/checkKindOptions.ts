import type { CheckKind } from "../../../../generated/CheckKind";
import type { NativeSelectOption } from "../../../../ui/native";

export const CHECK_KINDS: readonly { value: CheckKind; label: string }[] = [
  { value: "command", label: "Command" },
  { value: "test", label: "Test" },
  { value: "lint", label: "Lint" },
  { value: "typecheck", label: "Typecheck" },
  { value: "custom_script", label: "Custom script" },
  { value: "file_scope", label: "File scope" },
  { value: "diff_size", label: "Diff size" },
  { value: "schema", label: "Schema" },
  { value: "http_probe", label: "HTTP probe" },
  { value: "preview", label: "Preview" },
  { value: "screenshot_only", label: "Screenshot only" },
  { value: "accessibility_audit", label: "Accessibility audit" },
  { value: "performance_budget", label: "Performance budget" },
  { value: "visual_compare", label: "Visual compare" },
  { value: "secret_scan", label: "Secret scan" },
  { value: "licence_scan", label: "Licence scan" },
  { value: "repo_required", label: "Repo required" },
  { value: "manual", label: "Manual" },
];

export const BUDGET_METRICS = ["total_bytes", "js_bytes", "dom_nodes", "lcp_ms"] as const;
export const BUDGET_METRIC_OPTIONS: readonly NativeSelectOption[] = BUDGET_METRICS.map((m) => ({
  value: m,
  label: m,
}));

export type AuditImpact = "" | "minor" | "moderate" | "serious" | "critical";
export const IMPACT_OPTIONS: readonly NativeSelectOption[] = [
  { value: "", label: "Serious (default)" },
  { value: "minor", label: "Minor" },
  { value: "moderate", label: "Moderate" },
  { value: "serious", label: "Serious" },
  { value: "critical", label: "Critical" },
];

export const isRunKind = (kind: CheckKind): boolean =>
  kind === "command" || kind === "test" || kind === "lint" || kind === "typecheck" || kind === "custom_script";

export const isPageKind = (kind: CheckKind): boolean =>
  kind === "screenshot_only" || kind === "accessibility_audit";

export const isNamedKind = (kind: CheckKind): boolean =>
  kind === "repo_required" || kind === "manual";
