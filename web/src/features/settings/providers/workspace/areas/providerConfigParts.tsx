/** Shared pieces for the Config area: config value formatting, draft edits and the conflict comparison. */
import type { ConfigEdit } from "../../../../../generated/ConfigEdit";
import type { ConfigValue } from "../../../../../generated/ConfigValue";
import type { ProviderConfigView } from "../../../../../generated/ProviderConfigView";

export const SOURCE_LABEL: Record<ConfigValue["effective_source"], string> = {
  managed_policy: "Managed policy",
  orbyn_default: "Orbyn default",
  harness_profile_named: "Active profile",
  harness_profile: "Profile file",
  provider_default: "Provider default",
};

/** A write goes to the layer that currently sets the key: the active named profile, else the base. */
export const initialFor = (value: ConfigValue): string => value.profile ?? value.profile_base ?? "";
export const fileValue = (value: ConfigValue): string | null => value.profile ?? value.profile_base ?? null;

export const editsFor = (view: ProviderConfigView, drafts: Record<string, string>): ConfigEdit[] => {
  const edits: ConfigEdit[] = [];
  for (const value of view.values) {
    const raw = drafts[value.key];
    if (raw === undefined) continue;
    const initial = initialFor(value);
    if (raw.trim() === initial.trim()) continue;
    edits.push({ key: value.key, value: raw.trim() === "" ? null : raw.trim() });
  }
  return edits;
};

export const sourceSummary = (view: ProviderConfigView): string => {
  if (!view.supported) return "Native configuration (not edited by Orbyn)";
  const hasProfile = view.values.some((value) => value.profile !== undefined || value.profile_base !== undefined);
  const hasOrbyn = view.values.some((value) => value.orbyn_default !== undefined);
  const parts = [hasOrbyn ? "Orbyn defaults" : null, hasProfile ? (view.active_profile ? `profile ${view.active_profile}` : "profile file") : null].filter(Boolean);
  return parts.length > 0 ? parts.join(" + ") : "Provider defaults";
};

export interface ConfigConflict {
  message: string;
  current?: string;
  expected?: string;
  disk: ProviderConfigView | null;
  pending: ConfigEdit[];
  reset: boolean;
}

export interface ConfigNotice {
  tone: "ok" | "warn" | "alert";
  title: string;
  text: string;
}

export const changeText = (value: string | null): string => (value === null ? "(removed)" : value === "" ? "(empty)" : value);
const formatValue = (value: string | null): string => (value === null ? "(not set)" : JSON.stringify(value));
const profileLine = (key: string, value: string | null): string => `${key} = ${formatValue(value)}`;

/** On disk beside the kept preview: only managed keys are compared, since unknown fields are never echoed. */
export function ComparePanels({ conflict, view }: { conflict: ConfigConflict; view: ProviderConfigView }) {
  const keys = conflict.reset ? view.managed_keys.map((entry) => entry.key) : conflict.pending.map((edit) => edit.key);
  const afterFor = (key: string): string | null => (conflict.reset ? null : conflict.pending.find((entry) => entry.key === key)?.value ?? null);
  const diskFor = (key: string): string | null => {
    const value = conflict.disk?.values.find((entry) => entry.key === key) ?? view.values.find((entry) => entry.key === key);
    return value ? fileValue(value) : null;
  };
  return (
    <div className="pw-config-compare">
      <div className="pw-config-side">
        <b>On disk{conflict.current ? ` · ${conflict.current}` : ""}</b>
        <small>{conflict.disk ? "Read again after the conflict" : "Could not be read again"}</small>
        <pre>{keys.map((key) => profileLine(key, diskFor(key))).join("\n")}</pre>
      </div>
      <div className="pw-config-side">
        <b>Your preview · not written</b>
        <small>{conflict.reset ? "Every managed key removed" : "Kept beside the disk version"}</small>
        <pre>{keys.map((key) => profileLine(key, afterFor(key))).join("\n")}</pre>
      </div>
    </div>
  );
}
