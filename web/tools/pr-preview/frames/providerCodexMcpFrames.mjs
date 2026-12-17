/** Round-28: Codex MCP server editing in Config ownership (W6 Pass 637 ids; names/transports only; write-only fields never rendered after save). */
const click = (role, name, more = {}) => ({ do: "click", role, name, ...more });
const fill = (label, value) => ({ do: "fill", label, value });
const select = (label, value) => ({ do: "select", label, value });
const openConfig = [click("button", "Codex"), click("tab", "Config")];
const edit = click("radio", "Edit supported profile");
const wait = { do: "wait", ms: 700 };
const hoverSection = { do: "hover", selector: "[data-config-mcp]" };
const hoverForm = { do: "hover", selector: "[data-mcp-form]" };
const hoverPreview = { do: "hover", selector: "table[aria-label='MCP server changes']" };
const hoverNotice = { do: "hover", selector: "div[data-config-error='ok']" };
const hoverPending = { do: "hover", selector: "[data-mcp-pending]" };
const addDocs = [
  click("button", "Add MCP server"),
  fill("MCP server name", "docs"),
  select("Transport", "http"),
  fill("URL", "https://mcp.example/docs"),
  click("button", "Save server"),
];
const updateFilesystem = [
  click("button", "Edit filesystem"),
  fill("Command", "node"),
  fill("Arguments (one per line)", "/srv/mcp.js"),
  click("button", "Save server"),
];
const renameNotion = [
  click("button", "Edit notion"),
  fill("New name (optional)", "notion-web"),
  click("button", "Save server"),
];
const removeLinear = [click("button", "Remove linear")];
const previewSteps = [...openConfig, edit, wait, ...addDocs, ...updateFilesystem, ...renameNotion, ...removeLinear, click("button", "Preview changes"), wait];
const appliedSteps = [...previewSteps, click("button", "Apply changes"), { do: "wait", ms: 900 }, hoverNotice];
const validationSteps = [...openConfig, edit, wait, click("button", "Add MCP server"), fill("MCP server name", "notion"), click("button", "Save server"), wait, hoverForm];
const renameSteps = [...openConfig, edit, wait, click("button", "Edit notion"), wait, hoverForm];
const removeSteps = [...openConfig, edit, wait, ...removeLinear, wait, hoverPending];
const frame = (steps, extra = {}) => ({ route: "#/settings/providers", scenario: "providers-codex-mcp", ...extra, steps, wait: 1100 });
const narrow = (steps, extra = {}) => frame(steps, { width: 420, ...extra });

export const providerCodexMcpFrames = {
  "provider-codex-mcp-edit": frame([...openConfig, edit, wait, click("button", "Add MCP server"), wait, hoverForm]),
  "provider-codex-mcp-preview": frame([...previewSteps, hoverPreview]),
  "provider-codex-mcp-applied": frame(appliedSteps),
  "provider-codex-mcp-validation": frame(validationSteps),
  "provider-codex-mcp-locked": frame([...openConfig, edit, wait, hoverSection], { scenario: "providers-codex-mcp-locked" }),
  "provider-codex-mcp-fallback": frame([...openConfig, wait, hoverSection], { scenario: "providers-codex-mcp-fallback" }),
  "provider-codex-mcp-structured": frame([...openConfig, edit, wait, hoverSection], { scenario: "providers-codex-mcp-structured" }),
  "provider-codex-mcp-empty": frame([...openConfig, edit, wait, hoverSection], { scenario: "providers-codex-mcp-empty" }),
  "provider-codex-mcp-missing": frame([...openConfig, edit, wait, hoverSection], { scenario: "providers-codex-mcp-missing" }),
  "provider-codex-mcp-remove": frame(removeSteps),
  "provider-codex-mcp-rename": frame(renameSteps),
  "provider-codex-mcp-narrow": narrow([...openConfig, edit, wait, click("button", "Add MCP server"), wait, hoverForm]),
  "provider-codex-mcp-preview-narrow": narrow([...previewSteps, hoverPreview]),
  "provider-codex-mcp-applied-narrow": narrow(appliedSteps),
  "provider-codex-mcp-validation-narrow": narrow(validationSteps),
  "provider-codex-mcp-locked-narrow": narrow([...openConfig, edit, wait, hoverSection], { scenario: "providers-codex-mcp-locked" }),
  "provider-codex-mcp-fallback-narrow": narrow([...openConfig, wait, hoverSection], { scenario: "providers-codex-mcp-fallback" }),
  "provider-codex-mcp-structured-narrow": narrow([...openConfig, edit, wait, hoverSection], { scenario: "providers-codex-mcp-structured" }),
  "provider-codex-mcp-empty-narrow": narrow([...openConfig, edit, wait, hoverSection], { scenario: "providers-codex-mcp-empty" }),
  "provider-codex-mcp-remove-narrow": narrow(removeSteps),
  "provider-codex-mcp-rename-narrow": narrow(renameSteps),
};
