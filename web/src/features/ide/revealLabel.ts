import { clientPlatform, isMacPlatform } from "../../lib/platform";

export function revealLabel(): string {
  const platform = clientPlatform();
  if (isMacPlatform(platform)) return "Reveal in Finder";
  return /\bwin(?:32|64|dows)?\b/i.test(platform) ? "Reveal in Explorer" : "Open containing folder";
}
