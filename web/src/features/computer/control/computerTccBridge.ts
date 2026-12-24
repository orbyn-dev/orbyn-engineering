import { bridge } from "../../../api/bridge";

export const COMPUTER_TCC_UPDATED_EVENT = "computer:tcc_updated";
export const COMPUTER_PREVIEW_THUMBNAIL_EVENT = "computer:preview_thumbnail";
export type TccStep = "accessibility" | "screen_recording" | "complete";
export interface TccCompanionStatus {
  supported: boolean; open: boolean; accessibility: boolean; screen_recording: boolean;
  all_granted: boolean; step: TccStep; step_index: number; total_steps: number; helper_bundle_path?: string;
}
export interface PreviewThumbnailEvent {
  data_url: string | null; width: number; height: number; awake: boolean;
  masked: boolean; masked_reason: string | null; unavailable_reason: string | null; app_name: string | null; captured_at_ms: number;
}

type TauriBridge = { invoke?: (command: string, args?: Record<string, unknown>) => unknown };
const isRecord = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);
const optStr = (v: unknown): string | null => (typeof v === "string" && v.trim() ? v.trim() : null);
export const safePreviewDataUrl = (v: unknown): string | null => { const s = optStr(v); return s?.startsWith("data:image/") ? s : null; };

export function parseTccStatus(raw: unknown): TccCompanionStatus | null {
  if (!isRecord(raw)) return null;
  const accessibility = raw.accessibility === true, screen_recording = raw.screen_recording === true;
  const step: TccStep = raw.step === "accessibility" || raw.step === "screen_recording" || raw.step === "complete" ? raw.step : !accessibility ? "accessibility" : !screen_recording ? "screen_recording" : "complete";
  const all_granted = typeof raw.all_granted === "boolean" ? raw.all_granted : accessibility && screen_recording;
  const helper = optStr(raw.helper_bundle_path);
  return { supported: raw.supported === true, open: raw.open === true && !all_granted, accessibility, screen_recording, all_granted, step, step_index: typeof raw.step_index === "number" ? raw.step_index : step === "accessibility" ? 1 : 2, total_steps: typeof raw.total_steps === "number" ? raw.total_steps : 2, ...(helper ? { helper_bundle_path: helper } : {}) };
}

export function parsePreviewThumbnail(raw: unknown): PreviewThumbnailEvent | null {
  if (!isRecord(raw)) return null;
  const awake = raw.awake === true, masked = raw.masked === true;
  return { data_url: awake && !masked ? safePreviewDataUrl(raw.data_url) : null, width: typeof raw.width === "number" && raw.width > 0 ? raw.width : 192, height: typeof raw.height === "number" && raw.height > 0 ? raw.height : 120, awake, masked, masked_reason: masked ? (optStr(raw.masked_reason) ?? "Protected app active — preview masked") : null, unavailable_reason: awake && !masked ? optStr(raw.unavailable_reason) : null, app_name: !masked ? optStr(raw.app_name) : null, captured_at_ms: typeof raw.captured_at_ms === "number" ? raw.captured_at_ms : 0 };
}

async function invokeBridge(command: string, args?: Record<string, unknown>): Promise<unknown> {
  const internals = typeof window === "undefined" ? undefined : (bridge() as TauriBridge | undefined);
  if (typeof internals?.invoke !== "function") return null;
  try { return await Promise.resolve(internals.invoke.call(internals, command, args)); } catch { return null; }
}

export const openComputerUseGrantCompanion = async (helperBundlePath?: string) => parseTccStatus(await invokeBridge("open_computer_use_grant_companion", helperBundlePath ? { helperBundlePath } : {}));
export const closeComputerUseGrantCompanion = async () => parseTccStatus(await invokeBridge("close_computer_use_grant_companion"));
export const getComputerUseTccStatus = async () => parseTccStatus(await invokeBridge("computer_use_tcc_status"));
export const acquireComputerPreview = () => invokeBridge("computer_preview_acquire");
export const releaseComputerPreview = () => invokeBridge("computer_preview_release");
