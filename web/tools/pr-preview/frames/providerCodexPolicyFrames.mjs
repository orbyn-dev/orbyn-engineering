/** Round-27: Codex approval_policy/sandbox_mode editing in Config through the existing ownership flow (W6 Pass 636 ids). */
const click = (role, name, more = {}) => ({ do: "click", role, name, ...more });
const openConfig = [click("button", "Codex"), click("tab", "Config")];
const edit = click("radio", "Edit supported profile");
const wait = { do: "wait", ms: 700 };
const hoverForm = { do: "hover", selector: "[data-config-key='approval_policy']" };
const hoverNotice = { do: "hover", selector: "div[data-config-error='ok']" };
const hoverAlert = { do: "hover", selector: "div[data-config-error='alert']" };
const hoverPreview = { do: "hover", selector: "table[aria-label='Preview changes']" };
const choosePolicy = [
  { do: "select", label: "Approval policy value", value: "never" },
  { do: "select", label: "Sandbox mode value", value: "read-only" },
];
const previewSteps = [...openConfig, edit, ...choosePolicy, click("button", "Preview changes"), wait];
const appliedSteps = [...previewSteps, click("button", "Apply changes"), { do: "wait", ms: 900 }, hoverNotice];
const restoreSteps = [...openConfig, edit, click("button", "Restore previous version"), { do: "wait", ms: 500 }, click("button", "Restore version"), { do: "wait", ms: 900 }, hoverNotice];
const validationSteps = [...openConfig, edit, { do: "select", label: "Approval policy value", value: "never" }, click("button", "Preview changes"), wait, hoverAlert];
const frame = (steps, extra = {}) => ({ route: "#/settings/providers", scenario: "providers-codex-policy", ...extra, steps, wait: 1100 });
const narrow = (steps) => frame(steps, { width: 420 });

export const providerCodexPolicyFrames = {
  "provider-codex-policy-edit": frame([...openConfig, edit, wait, hoverForm]),
  "provider-codex-policy-validation": frame(validationSteps, { scenario: "providers-codex-policy-validation" }),
  "provider-codex-policy-preview": frame([...previewSteps, hoverPreview]),
  "provider-codex-policy-applied": frame(appliedSteps),
  "provider-codex-policy-restore": frame(restoreSteps, { scenario: "providers-codex-policy-previous" }),
  "provider-codex-policy-locked": frame([...openConfig, edit, wait, hoverForm], { scenario: "providers-codex-policy-locked" }),
  "provider-codex-policy-fallback": frame([...openConfig, wait, { do: "hover", selector: ".pw-ownership-fallback" }], { scenario: "providers-codex-policy-fallback" }),
  "provider-codex-policy-structured": frame([...openConfig, edit, wait, hoverForm], { scenario: "providers-codex-policy-structured" }),
  "provider-codex-policy-empty": frame([...openConfig, edit, wait, hoverForm], { scenario: "providers-codex-policy-empty" }),
  "provider-codex-policy-missing": frame([...openConfig, edit, wait, hoverForm], { scenario: "providers-codex-policy-missing" }),
  "provider-codex-policy-narrow": narrow([...openConfig, edit, wait, hoverForm]),
  "provider-codex-policy-validation-narrow": { ...narrow([...openConfig, edit, { do: "select", label: "Approval policy value", value: "never" }, click("button", "Preview changes"), wait, hoverAlert]), scenario: "providers-codex-policy-validation" },
  "provider-codex-policy-preview-narrow": narrow([...previewSteps, hoverPreview]),
  "provider-codex-policy-applied-narrow": narrow(appliedSteps),
  "provider-codex-policy-restore-narrow": { ...narrow(restoreSteps), scenario: "providers-codex-policy-previous" },
  "provider-codex-policy-locked-narrow": { ...narrow([...openConfig, edit, wait, hoverForm]), scenario: "providers-codex-policy-locked" },
  "provider-codex-policy-fallback-narrow": { ...narrow([...openConfig, wait, { do: "hover", selector: ".pw-ownership-fallback" }]), scenario: "providers-codex-policy-fallback" },
  "provider-codex-policy-structured-narrow": { ...narrow([...openConfig, edit, wait, hoverForm]), scenario: "providers-codex-policy-structured" },
  "provider-codex-policy-empty-narrow": { ...narrow([...openConfig, edit, wait, hoverForm]), scenario: "providers-codex-policy-empty" },
  "provider-codex-policy-missing-narrow": { ...narrow([...openConfig, edit, wait, hoverForm]), scenario: "providers-codex-policy-missing" },
};
