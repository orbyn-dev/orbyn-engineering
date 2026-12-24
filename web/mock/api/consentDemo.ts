import type {
  AppConsentGrant,
  Approval,
  ComputerHistoryEntry,
  RunningDesktopApp,
} from "../../src/api/types.ts";
import { iso } from "../fixtures/core.ts";

function svgDataUrl(svg: string): string {
  return `data:image/svg+xml;base64,${btoa(svg)}`;
}

export const FIGMA_ICON_DATA_URL = svgDataUrl(
  '<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64">' +
    '<rect width="64" height="64" rx="14" fill="#1E1E1E"/>' +
    '<path d="M24 14h8v12h-8a6 6 0 0 1 0-12z" fill="#F24E1E"/>' +
    '<path d="M32 14h8a6 6 0 0 1 0 12h-8V14z" fill="#FF7262"/>' +
    '<path d="M24 26h8v12h-8a6 6 0 0 1 0-12z" fill="#A259FF"/>' +
    '<circle cx="38" cy="32" r="6" fill="#1ABCFE"/>' +
    '<path d="M24 38h8v6a6 6 0 1 1-8-6z" fill="#0ACF83"/>' +
  "</svg>",
);

export const SAFARI_ICON_DATA_URL = svgDataUrl(
  '<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64">' +
    '<rect width="64" height="64" rx="14" fill="#1E88E5"/>' +
    '<circle cx="32" cy="32" r="22" fill="#2196F3" stroke="#E3F2FD" stroke-width="2.5"/>' +
    '<polygon points="32,16 36,32 32,32" fill="#FF5252"/>' +
    '<polygon points="32,48 28,32 32,32" fill="#FFFFFF"/>' +
    '<polygon points="44,20 35,35 29,29" fill="#FF5252"/>' +
    '<polygon points="20,44 29,29 35,35" fill="#FFFFFF"/>' +
  "</svg>",
);

export const TEXTEDIT_ICON_DATA_URL = svgDataUrl(
  '<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64">' +
    '<rect width="64" height="64" rx="14" fill="#F4EFE6"/>' +
    '<rect x="14" y="12" width="36" height="40" rx="4" fill="#FFFFFF" stroke="#D5CBB8" stroke-width="2"/>' +
    '<path d="M20 22h24M20 29h24M20 36h18M20 43h12" stroke="#8C7A65" stroke-width="2.5" stroke-linecap="round"/>' +
    '<path d="M39 45l10-10 3 3-10 10-4 1 1-4z" fill="#3B82F6"/>' +
  "</svg>",
);

export function consentDemoGrants(): AppConsentGrant[] {
  return [
    {
      app_id: "figma",
      bundle_or_aumid: "com.figma.Desktop",
      display_name: "Figma",
      icon_data_url: FIGMA_ICON_DATA_URL,
      decision: "allow_once",
      updated_at: "2026-12-16T10:20:00Z",
    },
    {
      app_id: "com.apple.Safari",
      bundle_or_aumid: "com.apple.Safari",
      display_name: "Safari",
      icon_data_url: SAFARI_ICON_DATA_URL,
      decision: "always_allow",
      updated_at: "2026-12-16T10:15:00Z",
    },
    {
      app_id: "com.apple.TextEdit",
      bundle_or_aumid: "com.apple.TextEdit",
      display_name: "TextEdit",
      icon_data_url: TEXTEDIT_ICON_DATA_URL,
      decision: "allow_once",
      updated_at: "2026-12-16T10:12:00Z",
    },
  ];
}

export function consentDemoHistory(): ComputerHistoryEntry[] {
  return [
    {
      id: "ch-figma-1",
      timestamp: "2026-12-16T10:20:00Z",
      actor: "agent",
      app_id: "figma",
      action: "desktop.click",
      target: "Figma · Export button",
      decision: "allow_once",
      thread_id: "t-approval",
    },
    {
      id: "ch-1",
      timestamp: "2026-12-16T10:15:00Z",
      actor: "agent",
      app_id: "com.apple.Safari",
      action: "desktop.click",
      target: "Safari · Submit button",
      decision: "always_allow",
      thread_id: "t-done",
    },
    {
      id: "ch-2",
      timestamp: "2026-12-16T10:12:00Z",
      actor: "agent",
      app_id: "com.apple.TextEdit",
      action: "desktop.type",
      target: "TextEdit · Notes draft",
      decision: "allow_once",
      thread_id: "t-approval",
    },
  ];
}

export function defaultRunningApps(): RunningDesktopApp[] {
  return [
    {
      id: "com.apple.Safari",
      name: "Safari",
      pid: 4102,
      bundle_id: "com.apple.Safari",
      is_active: true,
      icon_data_url: SAFARI_ICON_DATA_URL,
    },
    {
      id: "com.apple.TextEdit",
      name: "TextEdit",
      pid: 4218,
      bundle_id: "com.apple.TextEdit",
      is_active: false,
      icon_data_url: TEXTEDIT_ICON_DATA_URL,
    },
    {
      id: "figma",
      name: "Figma",
      pid: 4390,
      bundle_id: "com.figma.Desktop",
      is_active: false,
      icon_data_url: FIGMA_ICON_DATA_URL,
    },
  ];
}

export function consentDemoApproval(): Approval {
  return {
    id: "ap-computer-1",
    thread_id: "t-approval",
    run_id: "r-approval",
    kind: "computer",
    summary: "Click Export in Figma",
    detail: {
      action: "desktop.click",
      app_id: "figma",
      bundle_or_aumid: "com.figma.Desktop",
      display_name: "Figma",
      icon_data_url: FIGMA_ICON_DATA_URL,
      target: "Export button",
      args: { app_id: "figma" },
    },
    state: "pending",
    decided_by: null,
    decided_at: null,
    via: null,
    created_at: iso(-180),
  };
}
