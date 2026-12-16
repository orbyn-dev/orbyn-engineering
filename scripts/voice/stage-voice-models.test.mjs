import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { PLACEHOLDER_TEXT, stageVoiceModels, VOICE_MODELS_ENV_VAR } from "./stage-voice-models.mjs";

function makeTempRoot() {
  return mkdtempSync(join(tmpdir(), "orbyn-stage-voice-models-"));
}

test("stages placeholder README.txt when no voice models exist", () => {
  const root = makeTempRoot();
  try {
    const result = stageVoiceModels({ root, env: {} });
    assert.equal(result.staged, false);
    assert.equal(result.source, "placeholder");
    const readmePath = join(root, "build", "models", "README.txt");
    assert.equal(existsSync(readmePath), true);
    assert.equal(readFileSync(readmePath, "utf8"), PLACEHOLDER_TEXT);
    assert.equal(existsSync(join(root, "build", "models", "voice")), false);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("stages placeholder when resources directory exists but has only dotfiles", () => {
  const root = makeTempRoot();
  try {
    const defaultDir = join(root, "desktop", "src-tauri", "resources", "models", "voice");
    mkdirSync(defaultDir, { recursive: true });
    writeFileSync(join(defaultDir, ".gitkeep"), "");
    const result = stageVoiceModels({ root, env: {} });
    assert.equal(result.staged, false);
    assert.equal(result.source, "placeholder");
    assert.equal(existsSync(join(root, "build", "models", "README.txt")), true);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("stages voice models from desktop/src-tauri/resources/models/voice", () => {
  const root = makeTempRoot();
  try {
    const defaultDir = join(root, "desktop", "src-tauri", "resources", "models", "voice");
    const nested = join(defaultDir, "sherpa-onnx-streaming-zipformer-en-2023-06-26");
    mkdirSync(nested, { recursive: true });
    writeFileSync(join(defaultDir, "silero_vad.onnx"), "synthetic-vad");
    writeFileSync(join(nested, "tokens.txt"), "<blk> 0\n");

    const result = stageVoiceModels({ root, env: {} });
    assert.equal(result.staged, true);
    assert.equal(result.source, "resources");
    assert.equal(result.sourceDir, defaultDir);
    assert.equal(
      readFileSync(join(root, "build", "models", "voice", "silero_vad.onnx"), "utf8"),
      "synthetic-vad",
    );
    assert.equal(
      readFileSync(
        join(root, "build", "models", "voice", "sherpa-onnx-streaming-zipformer-en-2023-06-26", "tokens.txt"),
        "utf8",
      ),
      "<blk> 0\n",
    );
    assert.equal(existsSync(join(root, "build", "models", "README.txt")), false);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("ORBYN_VOICE_MODELS_DIR override takes precedence over default resources directory", () => {
  const root = makeTempRoot();
  const overrideDir = makeTempRoot();
  try {
    const defaultDir = join(root, "desktop", "src-tauri", "resources", "models", "voice");
    mkdirSync(defaultDir, { recursive: true });
    writeFileSync(join(defaultDir, "silero_vad.onnx"), "default-vad");

    writeFileSync(join(overrideDir, "silero_vad.onnx"), "override-vad");

    const result = stageVoiceModels({
      root,
      env: { [VOICE_MODELS_ENV_VAR]: overrideDir },
    });
    assert.equal(result.staged, true);
    assert.equal(result.source, "env");
    assert.equal(result.sourceDir, overrideDir);
    assert.equal(
      readFileSync(join(root, "build", "models", "voice", "silero_vad.onnx"), "utf8"),
      "override-vad",
    );
  } finally {
    rmSync(root, { recursive: true, force: true });
    rmSync(overrideDir, { recursive: true, force: true });
  }
});

test("falls back to default resources when ORBYN_VOICE_MODELS_DIR is unset or nonexistent", () => {
  const root = makeTempRoot();
  try {
    const defaultDir = join(root, "desktop", "src-tauri", "resources", "models", "voice");
    mkdirSync(defaultDir, { recursive: true });
    writeFileSync(join(defaultDir, "silero_vad.onnx"), "default-vad");

    const result = stageVoiceModels({
      root,
      env: { [VOICE_MODELS_ENV_VAR]: join(root, "does-not-exist") },
    });
    assert.equal(result.staged, true);
    assert.equal(result.source, "resources");
    assert.equal(
      readFileSync(join(root, "build", "models", "voice", "silero_vad.onnx"), "utf8"),
      "default-vad",
    );
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
