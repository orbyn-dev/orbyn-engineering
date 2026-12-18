import { readJson, writeJson } from "../../lib/storage";
import { navigate } from "../../product/state/route";
import { USAGE_PREFS_KEY } from "./usageModel";

/** Opens the Usage page on its Session reading (the composer's Usage link). */
export function openUsageSession(): void {
  const saved = readJson<Record<string, unknown>>(USAGE_PREFS_KEY) ?? {};
  writeJson(USAGE_PREFS_KEY, { ...saved, metric: "session" });
  navigate({ name: "usage" });
}
