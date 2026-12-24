import type { VoiceCatalogPreset } from "../../api/types";

/** Curated Phase 4 voice presets shared by Full-Duplex Streaming Voice and Per-Bot Editor. */
export const CURATED_VOICE_PRESETS: readonly VoiceCatalogPreset[] = [
  { id: "sage", name: "Sage", tagline: "Warm & calm", provider: "all", default_bot: "Chief of Staff", sample_text: "Ready when you are — ask anything or interrupt anytime." },
  { id: "helix", name: "Helix", tagline: "Crisp & clear", provider: "all", default_bot: "Builder", sample_text: "Running the test suite and keeping your diff clean." },
  { id: "liora", name: "Liora", tagline: "Bright & steady", provider: "all", default_bot: null, sample_text: "I can walk through the architecture step by step." },
  { id: "atlas", name: "Atlas", tagline: "Low & focused", provider: "all", default_bot: "Reviewer", sample_text: "Checking edge cases and verification evidence now." },
  { id: "nova", name: "Nova", tagline: "Neutral studio", provider: "all", default_bot: null, sample_text: "Clear, balanced voice tuned for technical briefings." },
  { id: "cove", name: "Cove", tagline: "Light & fast", provider: "all", default_bot: null, sample_text: "Quick summaries and instant status updates." },
];
