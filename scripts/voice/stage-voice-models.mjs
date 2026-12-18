// Stages offline voice models for the Tauri bundle into `build/models/voice/`.
// When no local models are present (PR CI or local `--dev` without downloaded weights),
// writes `build/models/README.txt` as a placeholder so Tauri's `bundle.resources` always resolves.
import { cpSync, existsSync, mkdirSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";

export const VOICE_MODELS_ENV_VAR = "ORBYN_VOICE_MODELS_DIR";
export const PLACEHOLDER_TEXT =
  "No bundled voice models in this build. Run scripts/voice/prepare-voice-models.sh to stage offline voice weights.\n";

function hasModelFiles(dir) {
  if (!dir || !existsSync(dir)) return false;
  let stat;
  try {
    stat = statSync(dir);
  } catch {
    return false;
  }
  if (!stat.isDirectory()) return false;

  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (entry.name.startsWith(".")) continue;
    const full = join(dir, entry.name);
    if (entry.isFile()) return true;
    if (entry.isDirectory() && hasModelFiles(full)) return true;
  }
  return false;
}

/**
 * Stages offline voice models into `<buildDir>/models/voice/` or writes a placeholder
 * `<buildDir>/models/README.txt` when no model files exist.
 *
 * Precedence:
 * 1. `env.ORBYN_VOICE_MODELS_DIR` (if set, exists, and contains files)
 * 2. `<root>/desktop/src-tauri/resources/models/voice` (if exists and contains files)
 * 3. Placeholder `<buildDir>/models/README.txt`
 */
export function stageVoiceModels({ root, buildDir = join(root, "build"), env = process.env }) {
  const modelsOutDir = join(buildDir, "models");
  const voiceOutDir = join(modelsOutDir, "voice");
  const envDir = env?.[VOICE_MODELS_ENV_VAR]?.trim();
  const defaultResourcesDir = join(root, "desktop", "src-tauri", "resources", "models", "voice");

  let source = null;
  let sourceDir = null;

  if (envDir && hasModelFiles(envDir)) {
    source = "env";
    sourceDir = envDir;
  } else if (hasModelFiles(defaultResourcesDir)) {
    source = "resources";
    sourceDir = defaultResourcesDir;
  }

  rmSync(modelsOutDir, { recursive: true, force: true });

  if (sourceDir) {
    mkdirSync(voiceOutDir, { recursive: true });
    cpSync(sourceDir, voiceOutDir, { recursive: true });
    return { staged: true, source, sourceDir, destDir: voiceOutDir };
  }

  mkdirSync(modelsOutDir, { recursive: true });
  writeFileSync(join(modelsOutDir, "README.txt"), PLACEHOLDER_TEXT);
  return { staged: false, source: "placeholder", sourceDir: null, destDir: modelsOutDir };
}
