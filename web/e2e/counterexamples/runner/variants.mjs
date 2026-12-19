#!/usr/bin/env node
// Reproducible helper for the Counterexamples browser runner's person-configured variant map.
// It does not launch the runner; it writes or checks the .counterexample-build.json build stamp
// and the four-variant map that `runner.mjs --variants <file>` reads.
//
//   node variants.mjs stamp --root <clean-checkout> --ui <built-ui-dir> [--builder <label>]
//   node variants.mjs map --orbynd <binary> --out <variants.json> \
//     --base-root <r> --base-ui <ui> --a-root <r> --a-ui <ui> \
//     --b-root <r> --b-ui <ui> --combined-root <r> --combined-ui <ui>
//   Pass --<slot>-orbynd <binary> for a backend-changing candidate so each slot runs its own
//   service binary (the shared --orbynd stays the default for slots without one).
//
// See README.md for the map schema and the build-stamp formula.
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import process from "node:process";

const SLOTS = ["base", "a", "b", "combined"];

function sha256(data) {
  return createHash("sha256").update(data).digest("hex");
}

function git(root, args) {
  const run = spawnSync("git", ["-C", root, ...args], { encoding: "utf8" });
  return run.status === 0 ? run.stdout.trim() : null;
}

function treeState(root) {
  if (!existsSync(root)) return null;
  const commit = git(root, ["rev-parse", "HEAD"]);
  const tree = git(root, ["rev-parse", "HEAD^{tree}"]);
  const status = git(root, ["status", "--porcelain"]);
  if (!commit || !tree || status === null) return null;
  return { commit, tree, treeDigest: sha256(`tree:${tree}\nstatus:${status}`), clean: status === "" };
}

const validBuilder = (builder) =>
  typeof builder === "string" && builder.trim().length > 0 && builder.length <= 200 &&
  ![...builder].some((char) => char.charCodeAt(0) < 0x20 || char.charCodeAt(0) === 0x7f);

function arg(flag) {
  const at = process.argv.indexOf(flag);
  return at > 1 && at + 1 < process.argv.length ? process.argv[at + 1] : null;
}

function fail(message) {
  process.stderr.write(`${message}\n`);
  process.exit(1);
}

const command = process.argv[2];
if (command === "stamp") {
  const root = arg("--root");
  const ui = arg("--ui");
  if (!root || !ui) fail("usage: variants.mjs stamp --root <clean-checkout> --ui <built-ui-dir> [--builder <label>]");
  const builderFlag = arg("--builder");
  const builder = builderFlag === null ? "variants.mjs" : builderFlag.trim();
  if (!validBuilder(builder)) fail("--builder must be a non-empty label of at most 200 characters without control characters");
  const state = treeState(resolve(root));
  if (!state) fail(`cannot read the checkout: ${root}`);
  if (!state.clean) fail(`the checkout is dirty: ${root}`);
  const resolvedUi = resolve(ui);
  if (!existsSync(join(resolvedUi, "index.html"))) fail(`the built UI is missing index.html: ${resolvedUi}`);
  const stamp = { builder, treeDigest: state.treeDigest, tree: state.tree, commit: state.commit };
  writeFileSync(join(resolvedUi, ".counterexample-build.json"), JSON.stringify(stamp) + "\n");
  process.stdout.write(JSON.stringify(stamp) + "\n");
} else if (command === "map") {
  const orbynd = arg("--orbynd");
  const out = arg("--out");
  if (!out) fail("usage: variants.mjs map --orbynd <binary> --out <variants.json> [--<slot>-orbynd <binary>] [--base-root ... --base-ui ...]");
  const map = {};
  const commits = new Set();
  const trees = new Set();
  const roots = new Set();
  for (const slot of SLOTS) {
    const rootFlag = `--${slot}-root`;
    const uiFlag = `--${slot}-ui`;
    const root = arg(rootFlag);
    const ui = arg(uiFlag);
    if (!root || !ui) fail(`missing ${rootFlag} or ${uiFlag}`);
    const binaryFlag = `--${slot}-orbynd`;
    const slotOrbynd = arg(binaryFlag) ?? orbynd;
    if (!slotOrbynd) fail(`missing --orbynd or ${binaryFlag} for ${slot}`);
    const binary = resolve(slotOrbynd);
    if (!existsSync(binary)) fail(`missing binary for ${slot}: ${binary}`);
    const resolvedRoot = resolve(root);
    const resolvedUi = resolve(ui);
    const state = treeState(resolvedRoot);
    if (!state) fail(`cannot read the checkout for ${slot}: ${resolvedRoot}`);
    if (!state.clean) fail(`the checkout for ${slot} is dirty: ${resolvedRoot}`);
    if (!existsSync(join(resolvedUi, "index.html"))) fail(`the built UI for ${slot} is missing index.html: ${resolvedUi}`);
    let stamp;
    try {
      stamp = JSON.parse(readFileSync(join(resolvedUi, ".counterexample-build.json"), "utf8"));
    } catch {
      fail(`missing or unreadable build stamp for ${slot}; run: node variants.mjs stamp --root ${resolvedRoot} --ui ${resolvedUi}`);
    }
    if (!validBuilder(stamp.builder)) {
      fail(`missing builder in the build stamp for ${slot}; restamp with variants.mjs stamp --root ${resolvedRoot} --ui ${resolvedUi}`);
    }
    if (stamp.treeDigest !== state.treeDigest || stamp.tree !== state.tree || stamp.commit !== state.commit) {
      fail(`the build for ${slot} does not match its tree; rebuild and restamp`);
    }
    if (roots.has(resolvedRoot)) fail("variant roots must be distinct");
    if (commits.has(state.commit)) fail("base, A, B and combined must be distinct commits");
    if (trees.has(state.treeDigest)) fail("base, A, B and combined must be distinct trees");
    roots.add(resolvedRoot);
    commits.add(state.commit);
    trees.add(state.treeDigest);
    map[slot] = { root: resolvedRoot, orbynd: binary, ui: resolvedUi, commit: state.commit };
  }
  writeFileSync(resolve(out), JSON.stringify(map, null, 2) + "\n");
  process.stdout.write(`wrote ${resolve(out)}\n`);
} else {
  fail("usage: variants.mjs <stamp|map> ... (see README.md)");
}
