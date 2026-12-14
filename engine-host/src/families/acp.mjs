// The generic ACP family: one agent process per open session, spoken to over the Agent Client
// Protocol's newline-delimited JSON-RPC 2.0 on stdio.
//
// Thin front door re-exporting all public ACP symbols; implementation lives in ./acp/*.mjs.

export {
  ACP_PROTOCOL_VERSION,
  deleteEnvKey,
  acpAgentArgs,
  spawnAcpAgent,
  acpStderrExcerpt,
  acpUsage,
} from "./acp/process.mjs";
export {
  resolveWindowsLaunch as acpLaunch,
  parseCompactCommand,
} from "./shared.mjs";
export { acpModelCatalog } from "./acp/catalog.mjs";
export { parseElicitationForm } from "./acp/forms.mjs";
export { acpFamily } from "./acp/family.mjs";
